//! Local Python brain subprocess supervisor for `freefall-linux-app`.
//!
//! Automatically chooses port 8765 (or 8766..=8775 when another program holds
//! 8765), generates a fresh 32-byte `FREEFALL_OWNER_TOKEN`, launches
//! `freefall.cli serve --only-named-hosted`, passes API keys only through child
//! process environment variables (never on disk), and terminates the child
//! cleanly on `stop()` or `Drop`.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use freefall_client_core::owner::{self, BRAIN_ENV, Listener, Place, TOKEN_ENV};

pub const DEFAULT_BRAIN_PORT: u16 = 8765;

/// Launch configuration for the managed Python brain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrainLaunchSpec {
    pub python: Option<PathBuf>,
    pub provider: Option<String>,
    pub decider: Option<String>,
    pub stt: Option<String>,
    pub stt_language: Option<String>,
    pub port: Option<u16>,
    /// Secret env vars (e.g. `ANTHROPIC_API_KEY`) passed directly to the child
    /// brain process without ever being written to disk.
    pub secret_env: BTreeMap<String, String>,
}

/// Find the Python interpreter that can run `python -m freefall.cli serve`.
pub fn resolve_python(
    explicit: Option<&Path>,
    env_python: Option<&str>,
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    if let Some(env_p) = env_python.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(env_p);
    }
    // AppImage sibling bundled Python: <AppDir>/usr/bin/freefall-linux-app -> <AppDir>/python/bin/python3
    if let Some(dir) = exe_dir {
        let bundled = dir.join("../../python/bin/python3");
        if bundled.is_file() {
            return bundled;
        }
        let local_venv = dir.join("../../../.venv/bin/python");
        if local_venv.is_file() {
            return local_venv;
        }
    }
    if let Some(dir) = cwd {
        let venv = dir.join(".venv/bin/python");
        if venv.is_file() {
            return venv;
        }
    }
    PathBuf::from("python3")
}

/// Build argv for `python -m freefall.cli serve`.
pub fn build_serve_args(addr: SocketAddr, spec: &BrainLaunchSpec) -> Vec<String> {
    let mut args = vec![
        "-m".into(),
        "freefall.cli".into(),
        "serve".into(),
        "--host".into(),
        addr.ip().to_string(),
        "--port".into(),
        addr.port().to_string(),
        "--only-named-hosted".into(),
    ];
    if let Some(p) = spec.provider.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--provider".into());
        args.push(p.into());
    }
    if let Some(d) = spec.decider.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--decider".into());
        args.push(d.into());
    }
    if let Some(s) = spec.stt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--stt".into());
        args.push(s.into());
    }
    if let Some(lang) = spec
        .stt_language
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "auto")
    {
        args.push("--stt-language".into());
        args.push(lang.into());
    }
    args
}

/// Managed local brain subprocess (or connection to an already-running Freefall brain).
pub struct BrainSupervisor {
    child: Option<Child>,
    url: String,
    owner_token: Option<String>,
    moved_note: Option<String>,
    spec: BrainLaunchSpec,
}

impl BrainSupervisor {
    /// Start (or attach to) a local Freefall brain according to `spec`.
    pub fn start(spec: BrainLaunchSpec) -> Result<Self, String> {
        let asked = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), spec.port.unwrap_or(DEFAULT_BRAIN_PORT));
        let placed = owner::place(asked, &|addr| owner::listener(addr, Duration::from_millis(250)))?;
        match placed {
            Place::Use(addr) => Ok(Self {
                child: None,
                url: owner::url(addr),
                owner_token: None,
                moved_note: None,
                spec,
            }),
            Place::Start { addr, moved } => Self::spawn_at(addr, moved, spec),
        }
    }

    fn spawn_at(addr: SocketAddr, moved_note: Option<String>, spec: BrainLaunchSpec) -> Result<Self, String> {
        let token = owner::random_hex()?;
        let url = owner::url(addr);
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let cwd = std::env::current_dir().ok();
        let env_py = std::env::var("FREEFALL_PYTHON").ok();
        let python = resolve_python(
            spec.python.as_deref(),
            env_py.as_deref(),
            exe_dir.as_deref(),
            cwd.as_deref(),
        );
        let args = build_serve_args(addr, &spec);

        let mut cmd = Command::new(&python);
        cmd.args(&args)
            .env(TOKEN_ENV, &token)
            .env(BRAIN_ENV, &url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        for (k, v) in &spec.secret_env {
            cmd.env(k, v);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to launch Freefall brain with {}: {e}", python.display()))?;

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if owner::listener(addr, Duration::from_millis(200)) == Listener::Freefall {
                // Drain child stderr on a background thread so a long-running
                // brain can never block on a full OS pipe buffer.
                if let Some(mut stderr) = child.stderr.take() {
                    let _ = std::thread::Builder::new()
                        .name("freefall-brain-stderr".into())
                        .spawn(move || {
                            let mut sink = std::io::sink();
                            let _ = std::io::copy(&mut stderr, &mut sink);
                        });
                }
                return Ok(Self {
                    child: Some(child),
                    url,
                    owner_token: Some(token),
                    moved_note,
                    spec,
                });
            }
            if let Ok(Some(status)) = child.try_wait() {
                let mut err_text = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut err_text);
                }
                let detail = err_text.trim();
                return Err(if detail.is_empty() {
                    format!("Freefall brain exited early with {status}")
                } else {
                    format!("Freefall brain exited early ({status}): {detail}")
                });
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out waiting for Freefall brain on {addr}"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn brain_url(&self) -> &str {
        &self.url
    }

    pub fn owner_token(&self) -> Option<&str> {
        self.owner_token.as_deref()
    }

    pub fn moved_note(&self) -> Option<&str> {
        self.moved_note.as_deref()
    }

    pub fn owns_process(&self) -> bool {
        self.child.is_some()
    }

    pub fn is_running(&mut self) -> bool {
        match &mut self.child {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => true,
        }
    }

    /// Stop the managed brain and start a fresh one with updated spec (e.g.
    /// after changing model or updating an API key in Settings). Skips restart
    /// when the spec is unchanged and the managed brain is still alive.
    pub fn restart(&mut self, next: BrainLaunchSpec) -> Result<(), String> {
        if self.spec == next && self.owns_process() && self.is_running() {
            return Ok(());
        }
        self.stop();
        std::thread::sleep(Duration::from_millis(100));
        let restarted = Self::start(next)?;
        *self = restarted;
        Ok(())
    }

    pub fn spec(&self) -> &BrainLaunchSpec {
        &self.spec
    }

    /// Terminate and reap the managed brain child process cleanly.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for BrainSupervisor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_python_prefers_explicit_then_env_then_venv() {
        let tmp = std::env::temp_dir().join(format!("freefall-py-resolve-{}", std::process::id()));
        let venv_py = tmp.join(".venv/bin/python");
        std::fs::create_dir_all(venv_py.parent().unwrap()).unwrap();
        std::fs::write(&venv_py, b"").unwrap();

        assert_eq!(
            resolve_python(Some(Path::new("/custom/py")), Some("/env/py"), None, Some(&tmp),),
            PathBuf::from("/custom/py")
        );
        assert_eq!(
            resolve_python(None, Some("/env/py"), None, Some(&tmp)),
            PathBuf::from("/env/py")
        );
        assert_eq!(resolve_python(None, None, None, Some(&tmp)), venv_py);
        assert_eq!(resolve_python(None, None, None, None), PathBuf::from("python3"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn build_serve_args_sets_loopback_and_only_named_hosted() {
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8766);
        let spec = BrainLaunchSpec {
            provider: Some("fake:demo".into()),
            decider: Some("local".into()),
            stt: Some("parakeet:v3".into()),
            ..Default::default()
        };
        let args = build_serve_args(addr, &spec);
        assert_eq!(
            args,
            vec![
                "-m",
                "freefall.cli",
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "8766",
                "--only-named-hosted",
                "--provider",
                "fake:demo",
                "--decider",
                "local",
                "--stt",
                "parakeet:v3",
            ]
        );
    }
}
