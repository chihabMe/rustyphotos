//! Puts the icon and version into rustyphotos.exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("FileDescription", "RustyPhotos")
        .set("ProductName", "RustyPhotos")
        .compile()
        .expect("icon");
}
