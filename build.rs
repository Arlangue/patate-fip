//! Embeds the Windows icon and version metadata in the executable.
//!
//! Only runs when the target is Windows and the build host is Windows, since
//! the resource compiler comes from the MSVC/Windows SDK installation. Other
//! builds keep the default icon. Regenerate `assets/patate-fip.ico` with
//! `powershell -ExecutionPolicy Bypass -File assets/make-icon.ps1`.

fn main() {
    println!("cargo:rerun-if-changed=assets/patate-fip.ico");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    embed_icon();
}

#[cfg(windows)]
fn embed_icon() {
    // `winresource` is a host-side build dependency, so it is present even when
    // cross-compiling to another target; a Windows .res must not be linked then.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();

    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/patate-fip.ico");
    res.set("ProductName", "patate-fip");
    res.set(
        "FileDescription",
        "patate-fip, a terminal radio player for La Patate Douce and FIP",
    );
    res.set("OriginalFilename", "patate-fip.exe");
    res.set("ProductVersion", &version);
    res.set("FileVersion", &version);
    res.set("LegalCopyright", "MIT licensed");

    if let Err(err) = res.compile() {
        // A contributor without a Windows resource compiler in their MSVC
        // installation should still get a working binary, just without the icon.
        println!("cargo:warning=could not embed the Windows icon: {err}");
    }
}
