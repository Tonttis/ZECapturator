use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist_dir = manifest_dir.join("dist");

    // The installer carries both programs as they are, so that virus scanners
    // can look into them. Without them it still compiles.
    for name in ["ZECapturator.exe", "ZECapturator-Recorder.exe"] {
        let program = fs::read(dist_dir.join(name)).unwrap_or_default();
        fs::write(out_dir.join(name), program).expect("OUT_DIR can be written to");
        println!("cargo:rerun-if-changed=dist/{name}");
    }

    embed_windows_metadata(&out_dir);
}

fn embed_windows_metadata(out_dir: &Path) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(rc_exe) = find_rc_exe() else {
        return;
    };

    let ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.0".to_owned());
    let mut parts = ver.split('.').map(|s| s.parse::<u32>().unwrap_or(0));
    let (maj, min, pat) = (
        parts.next().unwrap_or(1),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );

    let manifest_path = out_dir.join("rewarp.manifest");
    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="ZECapturator" type="win32"/>
  <description>ZECapturator — clip your games</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;
    let _ = fs::write(&manifest_path, manifest);

    let manifest_escaped = manifest_path.to_string_lossy().replace('\\', "\\\\");

    let mut icon_line = String::new();
    let png_path = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("assets")
        .join("icon.png");
    println!("cargo:rerun-if-changed=assets/icon.png");
    if let Ok(png_bytes) = fs::read(&png_path) {
        if png_bytes.len() > 24 && &png_bytes[..8] == b"\x89PNG\r\n\x1a\n" {
            let ico_path = out_dir.join("rewarp_app.ico");
            let mut ico = Vec::with_capacity(22 + png_bytes.len());
            ico.extend_from_slice(&0_u16.to_le_bytes());
            ico.extend_from_slice(&1_u16.to_le_bytes());
            ico.extend_from_slice(&1_u16.to_le_bytes());
            ico.push(0);

            ico.push(0);

            ico.push(0);
            ico.push(0);
            ico.extend_from_slice(&1_u16.to_le_bytes());
            ico.extend_from_slice(&32_u16.to_le_bytes());
            ico.extend_from_slice(&(png_bytes.len() as u32).to_le_bytes());
            ico.extend_from_slice(&22_u32.to_le_bytes());
            ico.extend_from_slice(&png_bytes);
            if fs::write(&ico_path, ico).is_ok() {
                let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
                icon_line = format!("1 ICON \"{ico_escaped}\"\n");
            }
        }
    }

    // The task manager shows these names; both programs are one app to everybody.
    for (bin, shown_as) in [("ZECapturator", "ZECapturator"), ("ZECapturator-Recorder", "ZECapturator"), ("ZECapturator-Setup", "ZECapturator Setup")] {
        let rc_path = out_dir.join(format!("{bin}.rc"));
        let res_path = out_dir.join(format!("{bin}.res"));
        let rc_src = format!(
            r#"{icon_line}1 24 "{manifest_escaped}"

1 VERSIONINFO
FILEVERSION {maj},{min},{pat},0
PRODUCTVERSION {maj},{min},{pat},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "Comments", "Open-source local game replay clipper (GPL-3.0)\0"
      VALUE "CompanyName", "Tonttis\0"
      VALUE "FileDescription", "{shown_as}\0"
      VALUE "FileVersion", "{ver}.0\0"
      VALUE "InternalName", "{bin}\0"
      VALUE "LegalCopyright", "Copyright 2026 ZECapturator contributors. Based on reqonn/Rewarp. GPL-3.0-only\0"
      VALUE "OriginalFilename", "{bin}.exe\0"
      VALUE "ProductName", "ZECapturator\0"
      VALUE "ProductVersion", "{ver}.0\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
        );
        let _ = fs::write(&rc_path, rc_src);

        let ok = std::process::Command::new(&rc_exe)
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg(&rc_path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && res_path.exists() {
            println!("cargo:rustc-link-arg-bin={bin}={}", res_path.display());
        }
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(&kits) {
        let mut versions: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        versions.sort();
        for dir in versions.into_iter().rev() {
            let cand = dir.join("x64").join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}
