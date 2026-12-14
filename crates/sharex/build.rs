//! Embeds the ShareX icon (resource 1, which GPUI uses for its windows) and the version information in the Windows
//! executable, and has the Windows loader take its imported DLLs from System32 only.

fn main() {
    copy_file_icon();
    // The loader takes the DLLs the executable imports from System32 only (`/DEPENDENTLOADFLAG`,
    // `LOAD_LIBRARY_SEARCH_SYSTEM32`), not from its own folder or the PATH. Every DLL it imports is in System32, the
    // Visual C++ runtime included (ShareX does not ship it); the ONNX Runtime DLLs next to it are loaded later, by
    // path. MSVC's `link.exe` and `lld-link` (LLVM 18 and later) take the flag; the GNU targets have no such flag.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    #[cfg(windows)]
    {
        let icon = "../sharex-app/assets/ShareX.ico";
        println!("cargo:rerun-if-changed={icon}");
        // GPUI Fast (`gpui-fast-windows`, enabled by GPUI Kit 1.0) embeds the application manifest (Common Controls 6,
        // per-monitor v2 DPI awareness, Windows 10 compatibility and the segment heap), so do not embed a second one here.
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon).set("FileDescription", "ShareX").set("ProductName", "ShareX");
        if let Err(e) = res.compile() {
            println!("cargo:warning=the Windows resources could not be compiled: {e}");
        }
    }
}

/// Puts `ShareX_File_Icon.ico` next to the Windows executable, where the `.sxcu` and `.sxie` file types point their
/// `DefaultIcon` (`IntegrationHelpers.FileIconPath`). Packaging (zip, installer) takes it from there with the exe.
fn copy_file_icon() {
    let icon = "assets/ShareX_File_Icon.ico";
    println!("cargo:rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // OUT_DIR is `<target>/<profile>/build/<pkg>-<hash>/out`; the executable is in `<target>/<profile>`.
    let Some(profile_dir) = std::env::var_os("OUT_DIR").and_then(|d| std::path::Path::new(&d).ancestors().nth(3).map(std::path::Path::to_path_buf)) else {
        return;
    };
    if let Err(e) = std::fs::copy(icon, profile_dir.join("ShareX_File_Icon.ico")) {
        println!("cargo:warning=ShareX_File_Icon.ico could not be copied next to the executable: {e}");
    }
}
