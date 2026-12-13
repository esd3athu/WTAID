//! Embed the application icon into `wtaid.exe`.
//!
//! Build scripts run on the host, so this only does anything when the host is
//! Windows; Linux cross-checks compile the script without the resource step.

fn main() {
    println!("cargo:rerun-if-changed=wtaid.ico");
    println!("cargo:rerun-if-changed=icon_64.rgba");

    if cfg!(windows) && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winres::WindowsResource::new();
        resource.set_icon("wtaid.ico");
        resource.set("ProductName", "WTAID");
        resource.set("FileDescription", "WTAID settings");
        resource
            .compile()
            .expect("failed to compile the Windows icon resource");
    }
}
