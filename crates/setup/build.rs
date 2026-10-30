use std::{env, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-env-changed=FOCUSPOCUS_PAYLOAD");
    println!("cargo:rerun-if-changed=../../assets/windows/app.manifest");
    println!("cargo:rerun-if-changed=../../assets/icons/focuspocus.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let payload = out.join("payload.zip");
    if let Some(path) = env::var_os("FOCUSPOCUS_PAYLOAD") {
        println!("cargo:rerun-if-changed={}", PathBuf::from(&path).display());
        fs::copy(path, payload).expect("Could not embed the FocusPocus payload");
        println!("cargo:rustc-env=FOCUSPOCUS_HAS_PAYLOAD=1");
    } else {
        fs::write(payload, []).unwrap();
        println!("cargo:rustc-env=FOCUSPOCUS_HAS_PAYLOAD=0");
    }
    winresource::WindowsResource::new()
        .set_icon("../../assets/icons/focuspocus.ico")
        .set_manifest_file("../../assets/windows/app.manifest")
        .set("ProductName", "FocusPocus")
        .set("FileDescription", "FocusPocus Setup / Uninstall")
        .compile()
        .expect("Could not compile installer resources");
}
