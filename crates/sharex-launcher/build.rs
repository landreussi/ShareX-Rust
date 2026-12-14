//! Has the Windows loader take the launcher's imported DLLs from System32 only.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // The loader takes the DLLs the executable imports from System32 only (`/DEPENDENTLOADFLAG`,
    // `LOAD_LIBRARY_SEARCH_SYSTEM32`), not from its own folder or the PATH. Every DLL it imports is in System32, the
    // Visual C++ runtime included (ShareX does not ship it). MSVC's `link.exe` and `lld-link` (LLVM 18 and later) take
    // the flag; the GNU targets have no such flag.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
