fn main() {
    println!("cargo:rerun-if-changed=../../assets/windows/app.manifest");
    println!("cargo:rerun-if-changed=../../assets/icons/focuspocus.ico");
    winresource::WindowsResource::new()
        .set_icon("../../assets/icons/focuspocus.ico")
        .set_manifest_file("../../assets/windows/app.manifest")
        .set("ProductName", "FocusPocus")
        .set("FileDescription", "FocusPocus native overlay engine")
        .compile()
        .expect("Could not compile the Windows icon and manifest");
}
