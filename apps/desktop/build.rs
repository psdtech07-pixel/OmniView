//! Build script embedding the Windows application icon and VersionInfo via `rc.exe`.
//! Complete no-op on non-Windows targets; adds zero extra dependencies to `Cargo.lock`.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let rc_path = manifest_dir.join("windows").join("omniview.rc");
    let ico_path = manifest_dir
        .join("..")
        .join("..")
        .join("assets")
        .join("branding")
        .join("omniview.ico");

    println!("cargo:rerun-if-changed={}", rc_path.display());
    println!("cargo:rerun-if-changed={}", ico_path.display());

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let res_path = out_dir.join("omniview.res");

    match Command::new("rc.exe")
        .arg("/nologo")
        .arg(format!("/fo{}", res_path.display()))
        .arg(&rc_path)
        .status()
    {
        Ok(status) if status.success() && res_path.is_file() => {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
        Ok(status) => {
            println!("cargo:warning=rc.exe exited with status {status}; Windows icon not embedded");
        }
        Err(err) => {
            println!(
                "cargo:warning=rc.exe not found ({err}); run inside MSVC dev environment to embed Windows icon"
            );
        }
    }
}
