//! Sends saved clips to a Fireshare server with an upload token, so the
//! library lives on the user's own Fireshare instance. The token goes through
//! a temporary curl config file and never through the process command line.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::config::AppConfig;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How long one upload may take, in seconds: large clips on slow lines.
const UPLOAD_MAX_TIME_SECS: u32 = 1800;
/// How long the token check may take, in seconds.
const CHECK_MAX_TIME_SECS: u32 = 20;
const CONNECT_TIMEOUT_SECS: u32 = 10;

/// Where clips go: the server, the token and the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// `http://host` or `https://host`, no trailing slash.
    pub url: String,
    pub token: String,
    /// Empty: the server's default folder.
    pub folder: String,
}

impl Target {
    /// The configured target, when uploading is on and the settings are
    /// complete enough to work.
    pub fn from_config(cfg: &AppConfig) -> Option<Target> {
        if !cfg.fireshare_enabled {
            return None;
        }
        let url = normalize_url(&cfg.fireshare_url)?;
        let token = cfg.fireshare_token.trim();
        if token.is_empty() {
            return None;
        }
        Some(Target { url, token: token.to_owned(), folder: sanitize_field(cfg.fireshare_folder.trim()) })
    }
}

/// What came back from the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadOutcome {
    /// Stored; the server started scanning it.
    Uploaded,
    /// The same clip is already in the library.
    AlreadyThere,
}

/// The server address, put right: `http://` or `https://`, a host with an
/// optional port, no trailing slash. `None` when it is not an address.
pub fn normalize_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("http", r)
    } else {
        return None;
    };
    if rest.is_empty() || rest.contains('@') || rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return None;
    }
    // No control characters or spaces; curl would take them for something else.
    if rest.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return None;
    }
    Some(format!("{scheme}://{rest}"))
}

/// Made safe for a curl `-F` value: no control characters, no `;` (curl reads
/// it as the start of a parameter).
pub fn sanitize_field(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_control() && *c != ';').collect()
}

/// Uploads one clip file. `created_unix` dates the item when the file carries
/// no date of its own.
pub fn upload_clip(path: &Path, title: &str, created_unix: i64, target: &Target) -> Result<UploadOutcome, String> {
    let body = temp_path("fireshare-body");
    let title = sanitize_field(title.trim());
    let mut form: Vec<String> = vec![format!("file=@{}", path.display())];
    if !title.is_empty() {
        form.push(format!("title={title}"));
    }
    if !target.folder.is_empty() {
        form.push(format!("folder={}", target.folder));
    }
    form.push(format!("lastModified={}", created_unix.saturating_mul(1000)));

    let mut extra: Vec<String> = vec!["-X".to_owned(), "POST".to_owned()];
    for field in &form {
        extra.push("-F".to_owned());
        extra.push(field.clone());
    }
    extra.push("-o".to_owned());
    extra.push(body.to_string_lossy().into_owned());
    extra.push("-w".to_owned());
    extra.push("%{http_code}".to_owned());

    let (code, text) = tokenized_curl(target, &extra, UPLOAD_MAX_TIME_SECS, Some(&body))?;
    match code {
        201 => Ok(UploadOutcome::Uploaded),
        409 => Ok(UploadOutcome::AlreadyThere),
        401 => Err("Fireshare turned the token away".to_owned()),
        400 => Err(refused_note(&text)),
        413 => Err("Fireshare refused the file: it is too large for the server".to_owned()),
        429 => Err("Fireshare asked to be left alone for now; try again later".to_owned()),
        500..=599 => Err(format!("Fireshare server problem ({code})")),
        other => Err(format!("Fireshare answered {other}")),
    }
}

/// Checks that the token works without uploading anything. Returns the
/// account name behind it.
pub fn check_token(target: &Target) -> Result<String, String> {
    let body = temp_path("fireshare-check");
    let extra: Vec<String> =
        vec!["-o".to_owned(), body.to_string_lossy().into_owned(), "-w".to_owned(), "%{http_code}".to_owned()];
    let (code, text) = tokenized_curl(target, &extra, CHECK_MAX_TIME_SECS, Some(&body))?;
    match code {
        200 => {
            let json: Value = serde_json::from_str(&text).map_err(|_| "Fireshare answered something unexpected")?;
            match json.get("ok").and_then(Value::as_bool) {
                Some(true) => Ok(json.get("username").and_then(Value::as_str).unwrap_or("Fireshare").to_owned()),
                _ => Err("Fireshare turned the token away".to_owned()),
            }
        }
        401 => Err("Fireshare turned the token away".to_owned()),
        404 => Err("Fireshare has no upload token API — check the address".to_owned()),
        other => Err(format!("Fireshare answered {other}")),
    }
}

/// The refusal, with the server's own explanation when it gave one.
fn refused_note(body: &str) -> String {
    let json: Value = serde_json::from_str(body).unwrap_or_default();
    for key in ["error", "message", "detail"] {
        if let Some(note) = json.get(key).and_then(Value::as_str).map(sanitize_field) {
            let note: String = note.chars().take(140).collect();
            if !note.trim().is_empty() {
                return format!("Fireshare refused the file: {note}");
            }
        }
    }
    "Fireshare refused the file".to_owned()
}

/// One call to curl with the token in a temporary config file, so it stays
/// out of the process command line. Returns the HTTP code and the body.
fn tokenized_curl(target: &Target, extra: &[String], max_time_secs: u32, body: Option<&Path>) -> Result<(u16, String), String> {
    let dir = AppConfig::app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Fireshare: {e}"))?;
    let header = temp_path("fireshare-header");
    std::fs::write(&header, format!("header = \"Authorization: Bearer {}\"\n", target.token))
        .map_err(|e| format!("Fireshare: {e}"))?;

    let mut cmd = Command::new(crate::win_ffi::system_exe("curl.exe"));
    cmd.args(["-sS"]);
    cmd.args(["--connect-timeout", &CONNECT_TIMEOUT_SECS.to_string()]);
    cmd.args(["--max-time", &max_time_secs.to_string()]);
    cmd.args(["--retry", "2", "--retry-delay", "3"]);
    // Only web addresses, also after a redirect.
    cmd.args(["--proto", "=http,https", "--proto-redir", "=http,https"]);
    cmd.arg("-K").arg(&header);
    for arg in extra {
        cmd.arg(arg);
    }
    cmd.arg(&format!("{}/api/upload/token", target.url));

    let out = cmd.creation_flags(CREATE_NO_WINDOW).output().map_err(|e| format!("Fireshare: {e}"))?;
    let _ = std::fs::remove_file(&header);
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let _ = body.map(|p| std::fs::remove_file(p));
        return Err(if why.is_empty() {
            "Fireshare could not be reached".to_owned()
        } else {
            format!("Fireshare could not be reached: {why}")
        });
    }
    let code = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
    let text = body.map(|p| std::fs::read_to_string(p).unwrap_or_default()).unwrap_or_default();
    if let Some(p) = body {
        let _ = std::fs::remove_file(p);
    }
    Ok((code, text))
}

/// A unique file name in the settings folder, for the token and the answer.
fn temp_path(stem: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    AppConfig::app_data_dir().join(format!("{stem}-{}-{stamp}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_only_web_hosts() {
        assert_eq!(normalize_url("https://clips.example.com").as_deref(), Some("https://clips.example.com"));
        assert_eq!(normalize_url("http://192.168.1.5:8080/").as_deref(), Some("http://192.168.1.5:8080"));
        assert_eq!(normalize_url("  https://Fireshare.LAN  ").as_deref(), Some("https://Fireshare.LAN"));
        assert_eq!(normalize_url("clips.example.com"), None);
        assert_eq!(normalize_url("ftp://clips.example.com"), None);
        assert_eq!(normalize_url("https://user@clips.example.com"), None);
        assert_eq!(normalize_url("https://clips.example.com/ui"), None);
        assert_eq!(normalize_url("https://"), None);
        assert_eq!(normalize_url("https://clips example.com"), None);
        assert_eq!(normalize_url(""), None);
    }

    #[test]
    fn fields_lose_what_curl_would_misread() {
        // Everything curl could misread goes: `;` starts a parameter, control
        // characters (newlines, tabs, NULs) do not belong in a field value.
        assert_eq!(sanitize_field("My clip; it is \"great\"\n"), "My clip it is \"great\"");
        assert_eq!(sanitize_field("a\u{0}b\tc"), "abc");
    }

    #[test]
    fn the_target_needs_to_be_complete() {
        let mut cfg = AppConfig {
            fireshare_enabled: true,
            fireshare_url: "https://clips.example.com/".to_owned(),
            fireshare_token: " fsk_abc ".to_owned(),
            fireshare_folder: " clips ".to_owned(),
            ..AppConfig::default()
        };
        let target = Target::from_config(&cfg).expect("complete settings");
        assert_eq!(target.url, "https://clips.example.com");
        assert_eq!(target.token, "fsk_abc");
        assert_eq!(target.folder, "clips");

        cfg.fireshare_enabled = false;
        assert!(Target::from_config(&cfg).is_none());
        cfg.fireshare_enabled = true;
        cfg.fireshare_url = "not an address".to_owned();
        assert!(Target::from_config(&cfg).is_none());
        cfg.fireshare_url = "https://clips.example.com".to_owned();
        cfg.fireshare_token = "  ".to_owned();
        assert!(Target::from_config(&cfg).is_none());
    }

    /// Against a real server. Set `FIRESHARE_URL` and `FIRESHARE_TOKEN`, then:
    /// `cargo test --lib fireshare -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_upload_and_check() {
        let url = std::env::var("FIRESHARE_URL").expect("set FIRESHARE_URL");
        let token = std::env::var("FIRESHARE_TOKEN").expect("set FIRESHARE_TOKEN");
        let target = Target { url: normalize_url(&url).expect("a usable address"), token, folder: String::new() };

        let user = check_token(&target).expect("the token works");
        println!("token works for {user}");

        // A file the server can scan: it decides video or image by extension.
        // Unique bytes per run, so a second run is not a duplicate (409).
        let dir = crate::test_dir::TestDir::new("fireshare-live");
        let file = dir.join("rewarp-live-test.mp4");
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        std::fs::write(&file, format!("rewarp live test {stamp}, not a real video")).unwrap();
        let outcome = upload_clip(&file, "Rewarp live test", crate::win_ffi::unix_now_secs(), &target).expect("upload");
        println!("{outcome:?}");
    }
}