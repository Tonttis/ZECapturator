//! Looks for a newer version on GitHub, downloads its installer, makes sure
//! it is the published file and starts it.

use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_API_URL: &str = "https://api.github.com/repos/Tonttis/ZECapturator/releases/latest";
pub const HOME_PAGE_URL: &str = "https://github.com/Tonttis/ZECapturator";
pub const RELEASES_PAGE_URL: &str = "https://github.com/Tonttis/ZECapturator/releases";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const INSTALLER_NAME: &str = "ZECapturator-Setup-x64.exe";

fn is_trusted_github_url(url: &str) -> bool {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return false;
    }
    let rest = &trimmed["https://".len()..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let (host_no_port, port_ok) = match authority.split_once(':') {
        Some((h, p)) => (h, !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
        None => (authority, true),
    };
    if !port_ok {
        return false;
    }
    matches!(
        host_no_port.to_ascii_lowercase().as_str(),
        "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub html_url: String,
    pub installer_url: Option<String>,
    pub installer_sha256: Option<String>,
    pub checksum_url: Option<String>,
    pub notes: String,
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let has_prerelease = without_build.contains('-');
    let core = without_build.split('-').next().unwrap_or(without_build);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let second = parts.next();
    let third = parts.next();
    let (minor, patch) = match (second, third) {
        (Some(s), None) if s.len() > 1 && s.starts_with('0') => (0, s.parse::<u64>().ok()?),
        (s, p) => (
            s.unwrap_or("0").parse::<u64>().ok()?,
            p.unwrap_or("0").parse::<u64>().ok()?,
        ),
    };
    Some((major, minor, patch, !has_prerelease))
}

pub fn is_newer_version(remote_tag: &str, current: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

/// Windows' own downloader, https only. Optionally with a GitHub token for
/// authenticated requests (5000/hour instead of 60/hour).
fn curl(max_secs: u32, more: &[&str], url: &str) -> Result<Vec<u8>, String> {
    curl_with_token(max_secs, more, url, None)
}

fn curl_with_token(max_secs: u32, more: &[&str], url: &str, token: Option<&str>) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new(crate::win_ffi::system_exe("curl.exe"));
    cmd.args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "-A", "ZECapturator-Updater"]);
    cmd.args(["--max-time", &max_secs.to_string()]);
    cmd.args(more);
    if let Some(token) = token.filter(|t| !t.trim().is_empty()) {
        cmd.args(["-H", &format!("Authorization: Bearer {}", token.trim())]);
    }
    cmd.args(["--", url]);
    let out = cmd
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

const RETRY: [&str; 4] = ["--retry", "3", "--retry-delay", "2"];

/// The newest release, when it is newer than this version. Optionally with a
/// GitHub token for authenticated requests.
pub fn check_latest_release(token: Option<&str>) -> Result<Option<ReleaseInfo>, String> {
    let body = curl_with_token(8, &["-H", "Accept: application/vnd.github+json"], RELEASES_API_URL, token)
        .map_err(|_| "Unable to reach GitHub Releases".to_owned())?;
    let json: Value = serde_json::from_slice(&body).map_err(|e| format!("Invalid release JSON: {e}"))?;
    Ok(parse_release(&json).filter(|r| is_newer_version(&r.tag_name, CURRENT_VERSION)))
}

fn parse_release(json: &Value) -> Option<ReleaseInfo> {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    let tag_name = json.get("tag_name")?.as_str()?.to_owned();

    // Every file of the release we would download: (name, address, checksum).
    let files: Vec<(String, String, Option<String>)> = json
        .get("assets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|a| (text(a, "name"), text(a, "browser_download_url"), normalize_sha256_hex(&text(a, "digest"))))
        .filter(|(_, url, _)| is_trusted_github_url(url))
        .collect();
    let named = |name: &str| files.iter().find(|f| f.0.eq_ignore_ascii_case(name));
    let installer = named(INSTALLER_NAME)
        .or_else(|| files.iter().rfind(|f| f.0.to_ascii_lowercase().ends_with(".exe")));
    let checksums = installer
        .and_then(|f| named(&format!("{}.sha256", f.0)))
        .or_else(|| named("checksums.txt"))
        .or_else(|| named("sha256sums.txt"));

    let html_url = Some(text(json, "html_url")).filter(|u| is_trusted_github_url(u));
    Some(ReleaseInfo {
        version: tag_name.trim_start_matches(['v', 'V']).to_owned(),
        tag_name,
        html_url: html_url.unwrap_or_else(|| RELEASES_PAGE_URL.to_owned()),
        installer_url: installer.map(|f| f.1.clone()),
        installer_sha256: installer.and_then(|f| f.2.clone()),
        checksum_url: checksums.map(|f| f.1.clone()),
        notes: text(json, "body"),
    })
}

fn normalize_sha256_hex(raw: &str) -> Option<String> {
    let hex = raw.trim().to_ascii_lowercase();
    let hex = hex.strip_prefix("sha256:").unwrap_or(&hex).trim();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_owned())
}

/// The checksum of `name` in a list of "checksum  file name" lines. A line
/// with only a checksum is about the one installer.
fn checksum_in_list(list: &str, name: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hex = normalize_sha256_hex(parts.next()?)?;
        match parts.next() {
            Some(file) if !file.trim_start_matches('*').eq_ignore_ascii_case(name) => None,
            _ => Some(hex),
        }
    })
}

fn sha256_hex(data: &[u8]) -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut hash = [0_u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }
        .ok()
        .map_err(|e| format!("SHA-256: {e}"))?;
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// Only the exact file that was published may start.
fn verify_installer(data: &[u8], info: &ReleaseInfo, url: &str) -> Result<(), String> {
    if data.len() < 100_000 {
        return Err("Downloaded installer is incomplete".to_owned());
    }
    if !data.starts_with(b"MZ") {
        return Err("Downloaded file is not a valid Windows executable".to_owned());
    }
    let expected = match (&info.installer_sha256, &info.checksum_url) {
        (Some(hex), _) => hex.clone(),
        (None, Some(list_url)) => {
            let list = curl(15, &RETRY, list_url)
                .map_err(|_| "Failed to download release checksum file".to_owned())?;
            let name = url.rsplit('/').next().unwrap_or("");
            checksum_in_list(&String::from_utf8_lossy(&list), name)
                .ok_or("No matching SHA-256 entry in release checksum file")?
        }
        (None, None) => {
            return Err("Release has no SHA-256 checksum; download it from the Releases page.".to_owned())
        }
    };
    if sha256_hex(data)? != expected {
        return Err("Installer SHA-256 verification failed (corrupted or tampered download)".to_owned());
    }
    Ok(())
}

/// An installer that was downloaded and is the published one. The file can't be
/// changed by anybody as long as this exists.
struct Installer {
    file: PathBuf,
    _locked: std::fs::File,
}

fn download_dir() -> PathBuf {
    let dir = crate::config::AppConfig::app_data_dir().join("updates");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Installers of earlier updates; one that is still running stays. Both the
/// older and the new name are cleaned.
pub fn remove_old_downloads() {
    for file in std::fs::read_dir(download_dir()).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("rewarp-setup-") || name.starts_with("zecapturator-setup-") {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

fn download(info: &ReleaseInfo) -> Result<Installer, String> {
    let Some(url) = &info.installer_url else {
        return Err("No installer .exe found on release".to_owned());
    };
    if !is_trusted_github_url(url) {
        return Err("Untrusted installer download URL".to_owned());
    }
    let safe_ver: String = info
        .version
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || ".-_".contains(c) { c } else { '_' })
        .collect();
    let file = download_dir().join(format!("ZECapturator-Setup-{safe_ver}-{}.exe", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let path = file.to_string_lossy();
    let fetched = curl(180, &[&RETRY[..], &["-o", &path]].concat(), url)
        .map_err(|e| format!("Installer download failed. {e}").trim_end().to_owned())
        .and_then(|_| lock_and_verify(&file, info, url));
    match fetched {
        Ok(locked) => Ok(Installer { file, _locked: locked }),
        Err(e) => {
            let _ = std::fs::remove_file(&file);
            crate::log::warn("updater", &e);
            Err(e)
        }
    }
}

fn lock_and_verify(file: &Path, info: &ReleaseInfo, url: &str) -> Result<std::fs::File, String> {
    const OTHERS_ONLY_READ: u32 = 1;
    let mut locked = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(OTHERS_ONLY_READ)
        .open(file)
        .map_err(|e| format!("Downloaded file missing: {e}"))?;
    let mut data = Vec::new();
    locked.read_to_end(&mut data).map_err(|e| format!("Downloaded file unreadable: {e}"))?;
    verify_installer(&data, info, url)?;
    Ok(locked)
}

/// For "Install update": the installer does the rest by itself and opens the
/// new Rewarp.
pub fn download_and_launch_installer(info: &ReleaseInfo) -> Result<(), String> {
    if info.installer_url.is_none() {
        open_url(&info.html_url);
        return Err("No installer .exe found on release; opened Releases page.".to_owned());
    }
    let new = download(info)?;
    let here = std::env::current_exe().ok().and_then(|me| me.parent().map(Path::to_path_buf)).unwrap_or_default();
    Command::new(&new.file).arg("--dir").arg(here).spawn().map_err(|e| format!("Failed to launch installer: {e}"))?;
    Ok(())
}

pub fn open_url(url: &str) {
    let url = url.trim();
    if !url.starts_with("https://") || url.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return;
    }
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = crate::win_ffi::to_wide_null(url);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(target.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_is_the_standard_one() {
        assert_eq!(
            sha256_hex(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer_version("v2.10.0", "2.9.1"));
        assert!(is_newer_version("v2.0.0", "2.0.0-beta"));
        assert!(!is_newer_version("v2.0.0", "2.0.0"));
        assert!(!is_newer_version("nonsense", "2.0.0"));
    }

    #[test]
    fn a_checksum_only_counts_for_its_own_file() {
        let (a, b) = ("a".repeat(64), "B".repeat(64));
        let list = format!("{a}  other.exe\n{b} *{INSTALLER_NAME}\n");
        assert_eq!(checksum_in_list(&list, INSTALLER_NAME), Some("b".repeat(64)));
        assert_eq!(checksum_in_list(&list, "missing.exe"), None);
        assert_eq!(checksum_in_list(&a, INSTALLER_NAME), Some(a.clone()));
    }

    #[test]
    fn a_release_gives_the_setup_file_from_github_only() {
        let at = |host: &str, name: &str| {
            serde_json::json!({"name": name, "browser_download_url": format!("https://{host}/x/{name}")})
        };
        let release = |assets: Vec<Value>| {
            parse_release(&serde_json::json!({"tag_name": "v3.0.0", "body": "New", "assets": assets})).unwrap()
        };
        let good = release(vec![
            at("github.com", "Portable.exe"),
            at("github.com", INSTALLER_NAME),
            at("github.com", &format!("{INSTALLER_NAME}.sha256")),
        ]);
        assert_eq!(good.version, "3.0.0");
        assert!(good.installer_url.unwrap().ends_with(INSTALLER_NAME));
        assert!(good.checksum_url.unwrap().ends_with(".sha256"));
        assert_eq!(good.html_url, RELEASES_PAGE_URL);
        assert!(release(vec![at("github.com.evil.example", INSTALLER_NAME)]).installer_url.is_none());
    }
}
