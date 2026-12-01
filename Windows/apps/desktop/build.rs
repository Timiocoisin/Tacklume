use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=TACKLUME_BUILD_DATE");
    if let Ok(date) = env::var("TACKLUME_BUILD_DATE") {
        println!("cargo:rustc-env=TACKLUME_BUILD_DATE={date}");
    }
    println!("cargo:rerun-if-changed=assets/Tacklume.ico");
    println!("cargo:rerun-if-changed=assets/Tacklume.rc");
    // Embed the app icon whenever rc.exe is available (preview + release builds).
    let resource =
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("Tacklume.res");
    let status = Command::new("rc.exe")
        .current_dir("assets")
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg("Tacklume.rc")
        .status();
    match status {
        Ok(status) if status.success() => {
            println!("cargo:rustc-link-arg-bin=Tacklume={}", resource.display());
        }
        Ok(status) => {
            println!("cargo:warning=Tacklume.rc compile failed ({status}); EXE icon skipped");
        }
        Err(err) => {
            println!("cargo:warning=rc.exe unavailable ({err}); EXE icon skipped");
        }
    }
}
