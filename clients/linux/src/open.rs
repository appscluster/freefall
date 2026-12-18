//! Linux `open "..."` resolution and launching: allowlisted URLs (`http`,
//! `https`, `mailto`), user folders, and Freedesktop `.desktop` applications.
//!
//! Pure parsing and safety rules run on every OS and are unit-tested without
//! touching the desktop. Launching never invokes a shell (`sh -c`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use freefall_client_core::backend::{OpenOutcome, Opener};
use freefall_client_core::protocol::Mode;

const REFUSED_SCHEME: &str = "open_scheme_refused: use an HTTP or HTTPS link or a mailto draft";
const INVALID_URL: &str = "open_invalid_url: check the address and encode spaces as %20";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenTarget {
    Url(String),
    Mailto(String),
    Folder(PathBuf),
    App {
        id: String,
        name: String,
        argv: Vec<String>,
    },
}

impl OpenTarget {
    pub fn kind(&self) -> &'static str {
        match self {
            OpenTarget::Url(_) => "url",
            OpenTarget::Mailto(_) => "draft",
            OpenTarget::Folder(_) => "folder",
            OpenTarget::App { .. } => "app",
        }
    }
}

/// A parsed `[Desktop Entry]` from a `.desktop` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopEntry {
    /// File stem without `.desktop`, e.g. `firefox` or `org.gnome.Files`.
    pub id: String,
    pub name: String,
    pub exec: String,
    pub hidden: bool,
    pub no_display: bool,
    pub is_application: bool,
}

fn has_scheme(s: &str) -> Option<&str> {
    let colon = s.find(':')?;
    let scheme = &s[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
        Some(scheme)
    } else {
        None
    }
}

fn valid_percent_encoding(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() || !bytes[i + 1].is_ascii_hexdigit() || !bytes[i + 2].is_ascii_hexdigit() {
                return false;
            }
            let hi = (bytes[i + 1] as char).to_digit(16).unwrap_or(0);
            let lo = (bytes[i + 2] as char).to_digit(16).unwrap_or(0);
            let val = ((hi << 4) | lo) as u8;
            if val < 0x20 || val == 0x7f {
                return false;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    true
}

/// Validate a URL with an explicit scheme. Returns `Ok(None)` when `raw` has
/// no scheme (plain app or folder name).
pub fn classify_link(raw: &str) -> Result<Option<OpenTarget>, String> {
    let s = raw.trim();
    let Some(scheme) = has_scheme(s) else {
        return Ok(None);
    };
    let lower = scheme.to_ascii_lowercase();
    if !matches!(lower.as_str(), "http" | "https" | "mailto") {
        return Err(REFUSED_SCHEME.into());
    }
    if s.chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\' | '<' | '>'))
        || !valid_percent_encoding(s)
    {
        return Err(INVALID_URL.into());
    }
    if lower == "mailto" {
        let rest = &s[scheme.len() + 1..];
        if rest.starts_with("//") || rest.contains('#') {
            return Err(INVALID_URL.into());
        }
        let (addr, query) = match rest.split_once('?') {
            Some((a, q)) => (a, Some(q)),
            None => (rest, None),
        };
        let Some((local, domain)) = addr.split_once('@') else {
            return Err(INVALID_URL.into());
        };
        if local.is_empty()
            || domain.is_empty()
            || local.contains(['@', '/', ':', ',', ';', '?', '&', '%'])
            || !domain
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(INVALID_URL.into());
        }
        if let Some(q) = query {
            for field in q.split('&') {
                let Some((k, _)) = field.split_once('=') else {
                    return Err(INVALID_URL.into());
                };
                if !matches!(k.to_ascii_lowercase().as_str(), "subject" | "body") {
                    return Err(INVALID_URL.into());
                }
            }
        }
        return Ok(Some(OpenTarget::Mailto(s.to_string())));
    }

    // http / https
    let after_scheme = &s[scheme.len() + 1..];
    let Some(rest) = after_scheme.strip_prefix("//") else {
        return Err(INVALID_URL.into());
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains(['@', '%']) || authority.ends_with(':') {
        return Err(INVALID_URL.into());
    }
    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = after_bracket.split_once(']') else {
            return Err(INVALID_URL.into());
        };
        let port = match tail {
            "" => None,
            t => Some(t.strip_prefix(':').ok_or_else(|| INVALID_URL.to_string())?),
        };
        (ipv6, port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    };
    if host.is_empty() {
        return Err(INVALID_URL.into());
    }
    if let Some(p) = port {
        let n: u16 = p.parse().map_err(|_| INVALID_URL.to_string())?;
        if n == 0 {
            return Err(INVALID_URL.into());
        }
    }
    Ok(Some(OpenTarget::Url(s.to_string())))
}

/// Parse a Freedesktop `.desktop` file's `[Desktop Entry]` section.
pub fn parse_desktop_entry(id: &str, content: &str) -> Option<DesktopEntry> {
    let mut in_entry = false;
    let mut name = String::new();
    let mut exec = String::new();
    let mut hidden = false;
    let mut no_display = false;
    let mut is_application = false;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => is_application = val == "Application",
            "Name" if name.is_empty() => name = val.to_string(),
            "Exec" => exec = val.to_string(),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }
    if !is_application || hidden || no_display || exec.is_empty() {
        return None;
    }
    Some(DesktopEntry {
        id: id.to_string(),
        name: if name.is_empty() { id.to_string() } else { name },
        exec,
        hidden,
        no_display,
        is_application,
    })
}

/// Tokenize a Freedesktop `Exec=` line into argv without invoking a shell,
/// stripping field codes (`%u`, `%U`, `%f`, `%F`, `%i`, `%c`, `%k`, etc.).
pub fn parse_exec_argv(exec: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = exec.chars().peekable();

    while let Some(ch) = chars.next() {
        match quote {
            Some('"') => match ch {
                '"' => quote = None,
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                _ => current.push(ch),
            },
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            Some(_) => unreachable!(),
            None => match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    in_token = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                        in_token = true;
                    }
                }
                c if c.is_whitespace() => {
                    if in_token {
                        args.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                }
                _ => {
                    current.push(ch);
                    in_token = true;
                }
            },
        }
    }
    if quote.is_some() {
        return None;
    }
    if in_token {
        args.push(current);
    }

    // Strip Freedesktop Exec field codes (`%u`, `%U`, `%f`, `%F`, `%i`, `%c`, `%k`, etc.).
    let cleaned: Vec<String> = args
        .into_iter()
        .filter_map(|tok| {
            if tok == "%%" {
                Some("%".to_string())
            } else if tok.len() == 2 && tok.starts_with('%') && tok.as_bytes()[1].is_ascii_alphabetic() {
                None
            } else {
                Some(tok.replace("%%", "%"))
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned[0].is_empty() {
        return None;
    }
    Some(cleaned)
}

fn exe_basename(argv: &[String]) -> Option<String> {
    let first = argv.first()?;
    Path::new(first)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
}

/// Match `query` against parsed desktop entries in priority order:
/// 1. exact desktop file id (`firefox` or `firefox.desktop`)
/// 2. exact executable basename (`firefox`)
/// 3. exact `Name=` (`Firefox Web Browser`)
///
/// Refuses ambiguous ties at the same level.
pub fn resolve_desktop_entry(query: &str, entries: &[DesktopEntry]) -> Result<Option<OpenTarget>, String> {
    let q = query.trim().to_ascii_lowercase();
    let q_stem = q.strip_suffix(".desktop").unwrap_or(&q);
    if q_stem.is_empty() {
        return Ok(None);
    }

    let mut parsed: Vec<(&DesktopEntry, Vec<String>)> = entries
        .iter()
        .filter_map(|e| parse_exec_argv(&e.exec).map(|argv| (e, argv)))
        .collect();
    // Deduplicate identical desktop IDs (earlier XDG dir wins).
    let mut seen = std::collections::HashSet::new();
    parsed.retain(|(e, _)| seen.insert(e.id.to_ascii_lowercase()));

    let tiers: [Vec<(&DesktopEntry, &Vec<String>)>; 3] = [
        parsed
            .iter()
            .filter(|(e, _)| e.id.to_ascii_lowercase() == q_stem)
            .map(|(e, a)| (*e, a))
            .collect(),
        parsed
            .iter()
            .filter(|(_, a)| exe_basename(a).as_deref() == Some(q_stem))
            .map(|(e, a)| (*e, a))
            .collect(),
        parsed
            .iter()
            .filter(|(e, _)| e.name.to_ascii_lowercase() == q)
            .map(|(e, a)| (*e, a))
            .collect(),
    ];

    for matches in tiers {
        if matches.len() == 1 {
            let (entry, argv) = matches[0];
            return Ok(Some(OpenTarget::App {
                id: entry.id.clone(),
                name: entry.name.clone(),
                argv: argv.clone(),
            }));
        }
        if matches.len() > 1 {
            return Err("open_ambiguous: multiple applications match; use the exact .desktop id".into());
        }
    }
    Ok(None)
}

/// Resolve a well-known user folder or explicit directory path under `home`.
pub fn resolve_folder(query: &str, home: &Path, is_dir: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let raw = query.trim();
    if raw.is_empty() {
        return None;
    }
    if raw == "~" || raw.eq_ignore_ascii_case("home") {
        return is_dir(home).then(|| home.to_path_buf());
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        let p = home.join(rest);
        return is_dir(&p).then_some(p);
    }
    if raw.starts_with('/') {
        let p = PathBuf::from(raw);
        return is_dir(&p).then_some(p);
    }
    const WELL_KNOWN: [&str; 6] = ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"];
    let stripped = raw
        .strip_prefix("the ")
        .or_else(|| raw.strip_prefix("The "))
        .unwrap_or(raw);
    let stripped = stripped
        .strip_suffix(" folder")
        .or_else(|| stripped.strip_suffix(" Folder"))
        .unwrap_or(stripped)
        .trim();
    for folder in WELL_KNOWN {
        if stripped.eq_ignore_ascii_case(folder) {
            let p = home.join(folder);
            if is_dir(&p) {
                return Some(p);
            }
        }
    }
    None
}

fn app_matches_private(target: &OpenTarget, bound: &str) -> bool {
    let b = bound.trim().to_ascii_lowercase();
    let b_stem = b.strip_suffix(".desktop").unwrap_or(&b);
    match target {
        OpenTarget::App { id, name, argv } => {
            id.to_ascii_lowercase() == b_stem
                || name.to_ascii_lowercase() == b
                || exe_basename(argv).as_deref() == Some(b_stem)
        }
        OpenTarget::Url(_) | OpenTarget::Mailto(_) | OpenTarget::Folder(_) => false,
    }
}

/// Resolve an `open "..."` target and enforce Private-mode confinement.
pub fn resolve_target(
    raw: &str,
    private_target: Option<&str>,
    home: Option<&Path>,
    is_dir: &dyn Fn(&Path) -> bool,
    entries: &[DesktopEntry],
) -> Result<OpenTarget, String> {
    if let Some(link) = classify_link(raw)? {
        if private_target.is_some() {
            return Err("off_target_app".into());
        }
        return Ok(link);
    }
    if let Some(h) = home
        && let Some(dir) = resolve_folder(raw, h, is_dir)
    {
        if private_target.is_some() {
            return Err("off_target_app".into());
        }
        return Ok(OpenTarget::Folder(dir));
    }
    if let Some(app) = resolve_desktop_entry(raw, entries)? {
        if let Some(bound) = private_target
            && !app_matches_private(&app, bound)
        {
            return Err("off_target_app".into());
        }
        return Ok(app);
    }
    if private_target.is_some() {
        return Err("off_target_app".into());
    }
    Err("open_not_found".into())
}

fn xdg_application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(xdg_home) = std::env::var("XDG_DATA_HOME")
        && !xdg_home.is_empty()
    {
        dirs.push(PathBuf::from(xdg_home).join("applications"));
    } else if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for entry in data_dirs.split(':').filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(entry).join("applications"));
    }
    dirs
}

fn load_desktop_entries() -> Vec<DesktopEntry> {
    let mut entries = Vec::new();
    for dir in xdg_application_dirs() {
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in read_dir.flatten() {
            let path = item.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Some(parsed) = parse_desktop_entry(stem, &text)
            {
                entries.push(parsed);
            }
        }
    }
    entries
}

fn spawn_target(target: &OpenTarget) -> Result<(), String> {
    let mut cmd = match target {
        OpenTarget::Url(u) | OpenTarget::Mailto(u) => {
            let mut c = Command::new("xdg-open");
            c.arg(u);
            c
        }
        OpenTarget::Folder(path) => {
            let mut c = Command::new("xdg-open");
            c.arg(path);
            c
        }
        OpenTarget::App { argv, .. } => {
            let mut c = Command::new(&argv[0]);
            c.args(&argv[1..]);
            c
        }
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("open_failed: {err}"))?;
    Ok(())
}

/// Real Linux opener using Freedesktop `.desktop` entries and `xdg-open`.
pub struct LinuxOpener;

impl Opener for LinuxOpener {
    fn open(&mut self, target: &str, mode: Mode, private_target: Option<&str>) -> Result<OpenOutcome, String> {
        if mode == Mode::Guide {
            return Err("bad_command: guide mode never opens apps".into());
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let entries = load_desktop_entries();
        let resolved = resolve_target(target, private_target, home.as_deref(), &|p| p.is_dir(), &entries)?;
        let kind = resolved.kind();
        if mode == Mode::DryRun {
            return Ok(OpenOutcome {
                via: "dry-run",
                kind: Some(kind),
                planned: true,
            });
        }
        spawn_target(&resolved)?;
        Ok(OpenOutcome {
            via: "xdg",
            kind: Some(kind),
            planned: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries() -> Vec<DesktopEntry> {
        vec![
            parse_desktop_entry(
                "firefox",
                "[Desktop Entry]\nType=Application\nName=Firefox Web Browser\nExec=/usr/bin/firefox %u\n",
            )
            .unwrap(),
            parse_desktop_entry(
                "org.gnome.TextEditor",
                "[Desktop Entry]\nType=Application\nName=Text Editor\nExec=gnome-text-editor %U\n",
            )
            .unwrap(),
            parse_desktop_entry(
                "hidden-app",
                "[Desktop Entry]\nType=Application\nName=Hidden\nExec=/bin/true\nNoDisplay=true\n",
            )
            .unwrap_or(DesktopEntry {
                id: "dummy".into(),
                name: "Dummy".into(),
                exec: "true".into(),
                hidden: true,
                no_display: true,
                is_application: true,
            }),
        ]
    }

    #[test]
    fn validates_allowed_and_refused_url_schemes() {
        assert_eq!(
            classify_link("https://example.com/path?q=1").unwrap(),
            Some(OpenTarget::Url("https://example.com/path?q=1".into()))
        );
        assert_eq!(
            classify_link("http://127.0.0.1:8080/").unwrap(),
            Some(OpenTarget::Url("http://127.0.0.1:8080/".into()))
        );
        assert_eq!(
            classify_link("mailto:hello@example.com?subject=Hi&body=There").unwrap(),
            Some(OpenTarget::Mailto(
                "mailto:hello@example.com?subject=Hi&body=There".into()
            ))
        );
        assert_eq!(classify_link("Firefox").unwrap(), None);

        for bad_scheme in ["file:///etc/passwd", "javascript:alert(1)", "ssh://host", "ftp://a/b"] {
            assert!(
                classify_link(bad_scheme)
                    .unwrap_err()
                    .starts_with("open_scheme_refused"),
                "{bad_scheme}"
            );
        }
        for invalid in [
            "https://user:pass@example.com",
            "https://example.com:0",
            "https://example.com/has space",
            "mailto://hello@example.com",
            "mailto:hello@example.com?attach=/etc/passwd",
        ] {
            assert!(
                classify_link(invalid).unwrap_err().starts_with("open_invalid_url"),
                "{invalid}"
            );
        }
    }

    #[test]
    fn parses_desktop_entries_and_exec_argv_without_shell() {
        assert!(
            parse_desktop_entry(
                "hidden",
                "[Desktop Entry]\nType=Application\nName=X\nExec=x\nNoDisplay=true\n"
            )
            .is_none()
        );
        assert_eq!(
            parse_exec_argv(r#""/opt/My App/bin/app" --flag="a b" %U %%literal"#),
            Some(vec![
                "/opt/My App/bin/app".into(),
                "--flag=a b".into(),
                "%literal".into()
            ])
        );
        assert_eq!(parse_exec_argv(r#""unterminated"#), None);
    }

    #[test]
    fn resolves_apps_folders_and_enforces_private_mode() {
        let entries = sample_entries();
        let home = Path::new("/home/tester");
        let is_dir = |p: &Path| p == Path::new("/home/tester/Downloads") || p == home;

        // App lookup by id, exe basename, and display name.
        assert_eq!(
            resolve_target("firefox", None, Some(home), &is_dir, &entries)
                .unwrap()
                .kind(),
            "app"
        );
        assert_eq!(
            resolve_target("gnome-text-editor", None, Some(home), &is_dir, &entries)
                .unwrap()
                .kind(),
            "app"
        );
        assert_eq!(
            resolve_target("Text Editor", None, Some(home), &is_dir, &entries)
                .unwrap()
                .kind(),
            "app"
        );

        // Folder lookup.
        assert_eq!(
            resolve_target("Downloads", None, Some(home), &is_dir, &entries).unwrap(),
            OpenTarget::Folder(PathBuf::from("/home/tester/Downloads"))
        );

        // Private mode allows only the bound app, refuses other apps, folders, and links.
        assert!(resolve_target("firefox", Some("firefox"), Some(home), &is_dir, &entries).is_ok());
        assert_eq!(
            resolve_target("Text Editor", Some("firefox"), Some(home), &is_dir, &entries).unwrap_err(),
            "off_target_app"
        );
        assert_eq!(
            resolve_target("Downloads", Some("firefox"), Some(home), &is_dir, &entries).unwrap_err(),
            "off_target_app"
        );
        assert_eq!(
            resolve_target(
                "mailto:hello@example.com",
                Some("firefox"),
                Some(home),
                &is_dir,
                &entries
            )
            .unwrap_err(),
            "off_target_app"
        );
    }

    #[test]
    fn refuses_ambiguous_desktop_matches() {
        let dup = vec![
            parse_desktop_entry("a", "[Desktop Entry]\nType=Application\nName=Notes\nExec=/usr/bin/a\n").unwrap(),
            parse_desktop_entry("b", "[Desktop Entry]\nType=Application\nName=Notes\nExec=/usr/bin/b\n").unwrap(),
        ];
        assert!(
            resolve_desktop_entry("Notes", &dup)
                .unwrap_err()
                .starts_with("open_ambiguous")
        );
    }
}
