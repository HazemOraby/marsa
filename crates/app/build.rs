//! Puts the icon and the version into the program.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/logo/marsa.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("../../assets/logo/marsa.ico");
    resource.set("ProductName", "Marsa");
    resource.set("FileDescription", "Marsa");
    resource.set("LegalCopyright", "Copyright (C) 2026 Hazem Oraby, GPL-3.0");
    // Without the tools for this, the program still works, only without its icon.
    if let Err(e) = resource.compile() {
        println!("cargo:warning=no icon: {e}");
    }
}
