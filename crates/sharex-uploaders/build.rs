//! Builds in the API keys of `api-keys/APIKeysLocal.env` (not tracked), as C# builds in `APIKeysLocal.cs`, so a local
//! build can have ShareX's API keys without setting the `SHAREX_*` variables `src/api_keys.rs` reads. The file has the
//! format of the `API_KEYS` secret: one `NAME=value` line per key, with blank lines and lines starting with `#` skipped.
//! A variable set in the environment wins over the file, so the release workflow's keys are the ones it builds in.

use std::path::Path;

fn main() {
    // The folder rather than the file, so creating or deleting the file reruns this script too.
    println!("cargo:rerun-if-changed=api-keys");
    println!("cargo:rerun-if-changed=build.rs");

    let Ok(text) = std::fs::read_to_string(Path::new("api-keys").join("APIKeysLocal.env")) else {
        return;
    };
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            println!("cargo:warning=APIKeysLocal.env has a line without '=' and it is skipped.");
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        if !name.starts_with("SHAREX_") || !name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
            println!("cargo:warning=APIKeysLocal.env has an unknown key '{name}' and it is skipped.");
            continue;
        }
        println!("cargo:rerun-if-env-changed={name}");
        if value.is_empty() || std::env::var_os(name).is_some_and(|v| !v.is_empty()) {
            continue;
        }
        println!("cargo:rustc-env={name}={value}");
    }
}
