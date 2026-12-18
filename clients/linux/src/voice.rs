//! Voice and push-to-talk session loop for `freefall-linux`.
//!
//! Supports `--voice` (hold Ctrl+Space on X11 or bound GlobalShortcuts PTT on
//! Wayland) and `--voice-file <path.wav>` (one-shot WAV utterance, ideal for
//! offline tests and local Whisper/Parakeet verification), plus `--speak` for
//! PCM16 24 kHz `voice_out` playback.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freefall_client_core::backend::Backends;
use freefall_client_core::consent::Gate;
use freefall_client_core::disclosure;
use freefall_client_core::owner;
use freefall_client_core::privacy::{CaptureScope, TargetBinding};
use freefall_client_core::protocol::BrainEvent;
use freefall_client_core::runner::{self, Args, FAKE_TARGET};
use freefall_client_core::safety::{Decision, UserEventKind};
use freefall_client_core::transport::{Transport, WsTransport};
use freefall_client_core::{Client, ClientConfig};

use crate::audio::{self, AudioCapture, AudioPlayback, CHUNK_SAMPLES};
use crate::monitor::{ChannelMonitor, PttEvent};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceOpts {
    pub voice: bool,
    pub voice_file: Option<PathBuf>,
    pub speak: bool,
}

impl VoiceOpts {
    pub fn enabled(&self) -> bool {
        self.voice || self.voice_file.is_some()
    }
}

/// Run a voice (`--voice` or `--voice-file`) session against the brain.
#[allow(clippy::too_many_arguments)]
pub fn run_voice(
    client_name: &str,
    a: &Args,
    opts: &VoiceOpts,
    backends: Backends,
    target: Option<TargetBinding>,
    monitor: ChannelMonitor,
    consent: Option<Gate>,
    output: impl FnMut(String),
) -> Result<(), String> {
    let transport = WsTransport::connect(&a.brain, Duration::from_secs(5))?;
    run_voice_on_transport(
        client_name,
        a,
        opts,
        transport,
        backends,
        target,
        monitor,
        consent,
        output,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_voice_on_transport<T: Transport>(
    client_name: &str,
    a: &Args,
    opts: &VoiceOpts,
    transport: T,
    backends: Backends,
    target: Option<TargetBinding>,
    monitor: ChannelMonitor,
    consent: Option<Gate>,
    mut output: impl FnMut(String),
) -> Result<(), String> {
    let mut cfg = ClientConfig::new(client_name);
    cfg.owner_token = owner::from_env(&a.brain);
    let verified = cfg.owner_token.is_some();
    cfg.mode = a.mode;
    cfg.drive_consent = a.drive_consent;
    cfg.voice_out_capable = opts.speak;
    if let Some(name) = &a.private {
        cfg.scope = CaptureScope::Private {
            display: 1,
            binding: target.unwrap_or(FAKE_TARGET),
            name: name.clone(),
        };
    }

    let playback: Option<Rc<RefCell<AudioPlayback>>> = if opts.speak {
        Some(Rc::new(RefCell::new(AudioPlayback::new()?)))
    } else {
        None
    };

    let mut client = Client::new(cfg, transport, backends);
    let mon = Rc::new(RefCell::new(monitor));
    let mon_for_client = mon.clone();
    let pb_for_esc = playback.clone();
    client.set_user_monitor(Box::new(move || {
        let events = mon_for_client.borrow_mut().drain();
        if let Some(pb) = &pb_for_esc
            && events
                .iter()
                .any(|e| e.tag == 0 && e.kind == UserEventKind::KeyDown { escape: true })
        {
            pb.borrow_mut().stop();
        }
        events
    }));
    if let Some(handler) = runner::terminal_confirm_handler() {
        client.set_confirm_handler(handler);
    }

    if let Some(pb) = &playback {
        let pb_cb = pb.clone();
        client.set_voice_out(Box::new(move |samples| {
            let _ = pb_cb.borrow_mut().write_pcm16(samples);
        }));
    }

    let created = client.start(Duration::from_secs(5))?;
    output(format!("session {} with {}", created.session, created.brain));
    if verified {
        output("brain verified: it is the brain this launch started".into());
    } else {
        output(format!("{} at {}", runner::NOT_VERIFIED, a.brain));
    }
    output(disclosure::line(&created, &disclosure::env_base_url));
    if let Some(mut gate) = consent {
        let mut recipients = disclosure::recipients(&created, &disclosure::env_base_url);
        recipients.extend(disclosure::brain_recipient(&a.brain));
        gate.check(&recipients, &mut output)?;
    }

    // Wait for first usable frame before sending audio.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !client.capture_once()? {
        if Instant::now() >= deadline {
            return Err("no usable screen frame captured before voice session".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    if let Some(path) = &opts.voice_file {
        let samples = audio::read_wav_24k_mono(path)?;
        output(format!(
            "voice: streaming {} samples ({:.2}s) from {}",
            samples.len(),
            samples.len() as f64 / audio::SAMPLE_RATE as f64,
            path.display()
        ));
        for chunk in samples.chunks(CHUNK_SAMPLES) {
            client.send_audio_pcm16(chunk)?;
        }
        client.end_audio()?;
        return wait_for_voice_task(&mut client, a.seconds, playback.as_ref(), &mut output);
    }

    // Live push-to-talk loop: hold Ctrl+Space (X11) or bound GlobalShortcuts PTT (Wayland).
    output("voice: hold Ctrl+Space to talk (Esc twice stops everything)".into());
    let mut mic: Option<AudioCapture> = None;
    let mut last_frame = Instant::now();
    loop {
        if client.poll_user()? == Decision::KillAll || client.stopped() {
            if let Some(pb) = &playback {
                pb.borrow_mut().stop();
            }
            if let Some(mut cap) = mic.take() {
                cap.stop();
            }
            output("stopped: Esc pressed twice".into());
            return Ok(());
        }
        let ptt_events = mon.borrow_mut().drain_ptt();
        for ev in ptt_events {
            match ev {
                PttEvent::Pressed => {
                    if let Some(pb) = &playback {
                        pb.borrow_mut().stop();
                    }
                    if mic.is_none() {
                        let _ = client.capture_once();
                        mic = Some(AudioCapture::start()?);
                        output("voice: listening...".into());
                    }
                }
                PttEvent::Released => {
                    if let Some(mut cap) = mic.take() {
                        for chunk in cap.drain() {
                            client.send_audio_pcm16(&chunk)?;
                        }
                        cap.stop();
                        client.end_audio()?;
                        output("voice: sent utterance".into());
                    }
                }
            }
        }
        if let Some(cap) = &mic {
            for chunk in cap.drain() {
                client.send_audio_pcm16(&chunk)?;
            }
        }
        if last_frame.elapsed() >= Duration::from_millis(500) {
            let _ = client.capture_once();
            last_frame = Instant::now();
        }
        if let Some(ev) = client.pump(Duration::from_millis(25))? {
            print_event(&ev, &mut output);
        }
    }
}

fn wait_for_voice_task<T: Transport>(
    client: &mut Client<T>,
    seconds: u64,
    playback: Option<&Rc<RefCell<AudioPlayback>>>,
    output: &mut impl FnMut(String),
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(seconds.max(1));
    let mut last_frame = Instant::now();
    while Instant::now() < deadline {
        if client.poll_user()? == Decision::KillAll || client.stopped() {
            if let Some(pb) = playback {
                pb.borrow_mut().stop();
            }
            output("stopped: Esc pressed twice".into());
            return Ok(());
        }
        if let Some(ev) = client.pump(Duration::from_millis(50))? {
            print_event(&ev, output);
            match ev {
                BrainEvent::TaskUpdated(t) if t.state == "done" => return Ok(()),
                BrainEvent::TaskUpdated(t) if t.state == "stopped" => return Err("task stopped".into()),
                BrainEvent::Error(e) if e.code == "audio" => return Err(e.message),
                _ => {}
            }
        }
        if last_frame.elapsed() >= Duration::from_secs(1) {
            let _ = client.capture_once();
            last_frame = Instant::now();
        }
    }
    Err("timed out before the voice task ended".into())
}

fn print_event(ev: &BrainEvent, output: &mut impl FnMut(String)) {
    match ev {
        BrainEvent::Say(s) => output(format!("say: {}", s.text)),
        BrainEvent::Error(e) => output(format!("brain error {}: {}", e.code, e.message)),
        BrainEvent::LiveTranscript(lt) => output(format!("{}: {}", lt.role, lt.text)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_client_core::fakes;
    use freefall_client_core::media::{self, MediaKind};
    use freefall_client_core::protocol::{encode, ev};
    use freefall_client_core::transport::{Incoming, mem_pair};

    #[test]
    fn voice_file_streams_pcm16_audio_and_ends_utterance() {
        let tmp = std::env::temp_dir().join(format!("freefall-voice-test-{}.wav", std::process::id()));
        let samples = [100i16; 480];
        let pcm = audio::encode_pcm16_le(&samples);
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&((36 + pcm.len()) as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&24_000u32.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(&pcm);
        std::fs::write(&tmp, &wav).unwrap();

        let (client_end, mut brain) = mem_pair();
        let created = serde_json::json!({"session": "s_1", "brain": "freefall/0.3"});
        brain
            .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
            .unwrap();
        let say = serde_json::json!({"text": "Heard you"});
        brain.send_text(encode(ev::SAY, Some("s_1"), 1.0, 2, &say)).unwrap();
        let done = serde_json::json!({"task_id": 1, "state": "done", "title": "voice"});
        brain
            .send_text(encode(ev::TASK_UPDATED, Some("s_1"), 1.1, 3, &done))
            .unwrap();

        let a = Args {
            brain: freefall_client_core::protocol::DEFAULT_BRAIN_URL.into(),
            text: None,
            mode: freefall_client_core::protocol::Mode::DryRun,
            private: None,
            fake: true,
            seconds: 5,
            yes: true,
            drive_consent: false,
        };
        let opts = VoiceOpts {
            voice: false,
            voice_file: Some(tmp.clone()),
            speak: false,
        };
        let mut lines = Vec::new();
        run_voice_on_transport(
            crate::CLIENT_NAME,
            &a,
            &opts,
            client_end,
            fakes::backends(None).0,
            None,
            ChannelMonitor::idle(),
            None,
            |l| lines.push(l),
        )
        .unwrap();
        let _ = std::fs::remove_file(&tmp);

        let mut audio_chunks = 0usize;
        let mut saw_end = false;
        while let Ok(Some(msg)) = brain.recv(Duration::from_millis(10)) {
            match msg {
                Incoming::Binary(b) => {
                    if let Ok((MediaKind::AudioIn, _, _, _)) = media::decode(&b) {
                        audio_chunks += 1;
                    }
                }
                Incoming::Text(text) => {
                    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
                    if v["type"] == ev::INPUT_AUDIO_END {
                        saw_end = true;
                    }
                }
                Incoming::Closed => break,
            }
        }
        assert_eq!(audio_chunks, 1);
        assert!(saw_end);
        assert!(lines.iter().any(|l| l == "say: Heard you"), "{lines:?}");
    }
}
