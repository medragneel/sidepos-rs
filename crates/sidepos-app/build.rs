// Windows only: embed the sidePos icon and version details in sidepos.exe, so Explorer, the taskbar
// and "Programs and Features" show the logo. Does nothing on other systems.
fn main() {
    println!("cargo:rerun-if-changed=../../installer/sidepos.ico");
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("../../installer/sidepos.ico");
            res.set("ProductName", "sidePos");
            res.set("FileDescription", "sidePos point of sale");
            res.set("CompanyName", "sidePos");
            res.compile().expect("could not embed the Windows icon");
        }
    }
}
