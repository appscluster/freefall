//! Linux microphone capture and speaker playback (PCM16, 24 kHz, mono).
//!
//! Uses PipeWire (`pw-cat`), PulseAudio (`parec`/`paplay`), or ALSA
//! (`arecord`/`aplay`) directly via `Command::new` (no shell, no extra C build
//! dependencies). Dropping or calling `stop()` kills and reaps the child
//! process immediately so the microphone closes on key release and agent voice
//! stops within milliseconds on Esc or push-to-talk.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

/// Wire sample rate (matches `protocol/freefall-protocol.v1.json` `x-media`).
pub const SAMPLE_RATE: u32 = 24_000;
/// 100 ms per chunk at 24 kHz mono.
pub const CHUNK_SAMPLES: usize = 2_400;
pub const CHUNK_BYTES: usize = CHUNK_SAMPLES * 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCmd {
    pub program: &'static str,
    pub args: &'static [&'static str],
}

const CAPTURE_CANDIDATES: [AudioCmd; 3] = [
    AudioCmd {
        program: "pw-cat",
        args: &[
            "--record",
            "--rate",
            "24000",
            "--channels",
            "1",
            "--format",
            "s16",
            "--raw",
            "-",
        ],
    },
    AudioCmd {
        program: "parec",
        args: &["--rate=24000", "--channels=1", "--format=s16le", "--raw"],
    },
    AudioCmd {
        program: "arecord",
        args: &["-q", "-t", "raw", "-f", "S16_LE", "-c", "1", "-r", "24000", "-"],
    },
];

const PLAYBACK_CANDIDATES: [AudioCmd; 3] = [
    AudioCmd {
        program: "pw-cat",
        args: &[
            "--playback",
            "--rate",
            "24000",
            "--channels",
            "1",
            "--format",
            "s16",
            "--raw",
            "-",
        ],
    },
    AudioCmd {
        program: "paplay",
        args: &["--rate=24000", "--channels=1", "--format=s16le", "--raw"],
    },
    AudioCmd {
        program: "aplay",
        args: &["-q", "-t", "raw", "-f", "S16_LE", "-c", "1", "-r", "24000", "-"],
    },
];

fn on_path(program: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        let p = dir.join(program);
        p.is_file()
    })
}

/// Choose the first available Linux audio capture command.
pub fn select_capture_cmd(has_bin: &dyn Fn(&str) -> bool) -> Result<AudioCmd, String> {
    CAPTURE_CANDIDATES
        .iter()
        .find(|c| has_bin(c.program))
        .cloned()
        .ok_or_else(|| {
            "no Linux audio capture tool found (install pipewire-bin, pulseaudio-utils, or alsa-utils)".into()
        })
}

/// Choose the first available Linux audio playback command.
pub fn select_playback_cmd(has_bin: &dyn Fn(&str) -> bool) -> Result<AudioCmd, String> {
    PLAYBACK_CANDIDATES
        .iter()
        .find(|c| has_bin(c.program))
        .cloned()
        .ok_or_else(|| {
            "no Linux audio playback tool found (install pipewire-bin, pulseaudio-utils, or alsa-utils)".into()
        })
}

/// Convert raw little-endian PCM16 bytes into `i16` samples, preserving a
/// single trailing odd byte in `carry` across reads.
pub fn decode_pcm16_le(bytes: &[u8], carry: &mut Option<u8>) -> Vec<i16> {
    let mut out = Vec::with_capacity((bytes.len() + usize::from(carry.is_some())) / 2);
    let mut i = 0;
    if let Some(prev) = carry.take() {
        if let Some(&first) = bytes.first() {
            out.push(i16::from_le_bytes([prev, first]));
            i = 1;
        } else {
            *carry = Some(prev);
            return out;
        }
    }
    while i + 1 < bytes.len() {
        out.push(i16::from_le_bytes([bytes[i], bytes[i + 1]]));
        i += 2;
    }
    if i < bytes.len() {
        *carry = Some(bytes[i]);
    }
    out
}

/// Encode `i16` samples to little-endian PCM16 bytes.
pub fn encode_pcm16_le(samples: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Resample mono PCM16 with linear interpolation (for WAV files not already at 24 kHz).
pub fn resample_linear(samples: &[i16], from_rate: u32, to_rate: u32) -> Vec<i16> {
    if samples.is_empty() || from_rate == 0 || to_rate == 0 || from_rate == to_rate {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as u64 * to_rate as u64) / from_rate as u64).max(1) as usize;
    let ratio = from_rate as f64 / to_rate as f64;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(samples.len() - 1);
        let next = (idx + 1).min(samples.len() - 1);
        let frac = pos - idx as f64;
        let v = samples[idx] as f64 * (1.0 - frac) + samples[next] as f64 * frac;
        out.push(v.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16);
    }
    out
}

/// Read an uncompressed PCM16 WAV file and return mono 24 kHz `i16` samples.
pub fn read_wav_24k_mono(path: &Path) -> Result<Vec<i16>, String> {
    let data = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_wav_24k_mono(&data)
}

/// Parse an uncompressed PCM16 WAV buffer into mono 24 kHz `i16` samples.
pub fn parse_wav_24k_mono(data: &[u8]) -> Result<Vec<i16>, String> {
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut pcm_bytes: Option<&[u8]> = None;

    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let start = pos + 8;
        let end = start.saturating_add(size).min(data.len());
        if id == b"fmt " && end - start >= 16 {
            let format_tag = u16::from_le_bytes(data[start..start + 2].try_into().unwrap());
            if format_tag != 1 {
                return Err(format!("unsupported WAV format tag {format_tag} (PCM16 required)"));
            }
            channels = u16::from_le_bytes(data[start + 2..start + 4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(data[start + 4..start + 8].try_into().unwrap());
            bits_per_sample = u16::from_le_bytes(data[start + 14..start + 16].try_into().unwrap());
        } else if id == b"data" {
            pcm_bytes = Some(&data[start..end]);
            break;
        }
        // Chunks are word-aligned.
        pos = start.saturating_add(size + (size & 1));
    }

    if channels == 0 || sample_rate == 0 || bits_per_sample != 16 {
        return Err("WAV must be 16-bit PCM with valid sample rate and channels".into());
    }
    let raw = pcm_bytes.ok_or("WAV missing data chunk")?;
    let mut carry = None;
    let interleaved = decode_pcm16_le(raw, &mut carry);
    let mono: Vec<i16> = if channels == 1 {
        interleaved
    } else {
        interleaved
            .chunks_exact(channels as usize)
            .map(|frame| {
                let sum: i32 = frame.iter().map(|&s| s as i32).sum();
                (sum / channels as i32) as i16
            })
            .collect()
    };
    Ok(resample_linear(&mono, sample_rate, SAMPLE_RATE))
}

/// Live microphone capture session on Linux (24 kHz mono PCM16).
pub struct AudioCapture {
    child: Option<Child>,
    rx: Receiver<Vec<i16>>,
    reader: Option<JoinHandle<()>>,
}

impl AudioCapture {
    pub fn start() -> Result<Self, String> {
        let cmd = select_capture_cmd(&on_path)?;
        Self::start_cmd(&cmd)
    }

    pub fn start_cmd(cmd: &AudioCmd) -> Result<Self, String> {
        let mut child = Command::new(cmd.program)
            .args(cmd.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to start {}: {e}", cmd.program))?;
        let mut stdout = child.stdout.take().ok_or("audio capture has no stdout")?;
        let (tx, rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; CHUNK_BYTES];
            let mut carry = None;
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let samples = decode_pcm16_le(&buf[..n], &mut carry);
                        if !samples.is_empty() && tx.send(samples).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Ok(AudioCapture {
            child: Some(child),
            rx,
            reader: Some(reader),
        })
    }

    /// Drain all PCM16 chunks captured so far without blocking.
    pub fn drain(&self) -> Vec<Vec<i16>> {
        let mut out = Vec::new();
        while let Ok(chunk) = self.rx.try_recv() {
            out.push(chunk);
        }
        out
    }

    /// Stop microphone capture immediately and reap the child process.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Low-latency PCM16 24 kHz mono speaker playback on Linux.
pub struct AudioPlayback {
    cmd: AudioCmd,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
}

impl AudioPlayback {
    pub fn new() -> Result<Self, String> {
        Ok(AudioPlayback {
            cmd: select_playback_cmd(&on_path)?,
            child: None,
            stdin: None,
        })
    }

    pub fn with_cmd(cmd: AudioCmd) -> Self {
        AudioPlayback {
            cmd,
            child: None,
            stdin: None,
        }
    }

    fn ensure_started(&mut self) -> Result<(), String> {
        if self.stdin.is_some() {
            return Ok(());
        }
        let mut child = Command::new(self.cmd.program)
            .args(self.cmd.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to start {}: {e}", self.cmd.program))?;
        let stdin = child.stdin.take().ok_or("audio playback has no stdin")?;
        self.child = Some(child);
        self.stdin = Some(stdin);
        Ok(())
    }

    /// Write PCM16 24 kHz mono samples to the playback stream.
    pub fn write_pcm16(&mut self, samples: &[i16]) -> Result<(), String> {
        if samples.is_empty() {
            return Ok(());
        }
        self.ensure_started()?;
        let bytes = encode_pcm16_le(samples);
        if let Some(stdin) = self.stdin.as_mut()
            && let Err(e) = stdin.write_all(&bytes)
        {
            self.stop();
            return Err(format!("audio playback write failed: {e}"));
        }
        Ok(())
    }

    /// Abort playback immediately (used on Esc or new push-to-talk press).
    pub fn stop(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for AudioPlayback {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_wav(sample_rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data = encode_pcm16_le(samples);
        let byte_rate = sample_rate * channels as u32 * 2;
        let block_align = channels * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn selects_pipewire_then_pulse_then_alsa() {
        assert_eq!(select_capture_cmd(&|p| p == "pw-cat").unwrap().program, "pw-cat");
        assert_eq!(select_capture_cmd(&|p| p == "parec").unwrap().program, "parec");
        assert_eq!(select_capture_cmd(&|p| p == "arecord").unwrap().program, "arecord");
        assert!(select_capture_cmd(&|_| false).is_err());

        assert_eq!(select_playback_cmd(&|p| p == "pw-cat").unwrap().program, "pw-cat");
        assert_eq!(select_playback_cmd(&|p| p == "paplay").unwrap().program, "paplay");
        assert_eq!(select_playback_cmd(&|p| p == "aplay").unwrap().program, "aplay");
        assert!(select_playback_cmd(&|_| false).is_err());
    }

    #[test]
    fn pcm16_decode_preserves_carry_byte_across_reads() {
        let orig = [1000i16, -2000, 32000];
        let raw = encode_pcm16_le(&orig);
        let mut carry = None;
        let a = decode_pcm16_le(&raw[..3], &mut carry);
        assert_eq!(a, vec![1000]);
        assert!(carry.is_some());
        let b = decode_pcm16_le(&raw[3..], &mut carry);
        assert_eq!(b, vec![-2000, 32000]);
        assert!(carry.is_none());
    }

    #[test]
    fn wav_parser_downmixes_stereo_and_resamples_to_24khz() {
        // 16 kHz stereo -> 24 kHz mono (1.5x length).
        let stereo = [100i16, 300, 500, 700, 900, 1100, 1300, 1500];
        let wav = make_wav(16_000, 2, &stereo);
        let mono_24k = parse_wav_24k_mono(&wav).unwrap();
        assert_eq!(mono_24k.len(), 6);
        assert_eq!(mono_24k[0], 200);
        assert!(parse_wav_24k_mono(b"not a wav").is_err());
    }
}
