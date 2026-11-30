use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/Tacklume.ico");
    println!("cargo:rerun-if-changed=assets/Tacklume.rc");
    if env::var_os("CARGO_FEATURE_DESKTOP_RELEASE").is_none() {
        return;
    }
    let resource =
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("Tacklume.res");
    let status = Command::new("rc.exe")
        .current_dir("assets")
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg("Tacklume.rc")
        .status()
        .expect("start rc.exe from the Visual Studio developer environment");
    assert!(status.success(), "Tacklume resource compilation failed");
    println!("cargo:rustc-link-arg-bin=Tacklume={}", resource.display());
}
