//! A ShareX 22.5 user's settings reach the Rust app whole: `ApplicationConfig.json`, `HotkeysConfig.json` and
//! `UploadersConfig.json` written by 22.5's own `SettingsBase` (every member filled, see
//! `fixtures/csharp-22.5/README.md`) are loaded and saved with the app's own steps (`AppState::load` and
//! `AppState::save`), and every value comes back.
//!
//! The variants are the files a real 22.5 install writes, including the ones that used to reset a whole file:
//! - `main`: every member set to a value that is not its default.
//! - `nullstr`, `nullcoll`, `nullobj`: text, list or object members left `null`, as Json.NET writes them.
//! - `dpapifail`: `UploadersConfig.json` as 22.5 saves it after it could not decrypt the passwords and tokens (another
//!   computer or Windows user), with every `[JsonEncrypt]` member `null`.

use serde_json::Value;
use sharex_core::settings::{self, ApplicationConfig, HotkeysConfig, LoadReport};
use sharex_uploaders::UploadersConfig;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/csharp-22.5")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sharex-cs225-{name}-{}-{}", std::process::id(), fastrand::u64(..)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(std::fs::read_to_string(path).unwrap().trim_start_matches('\u{feff}')).unwrap()
}

/// Replaces each value this user's DPAPI encrypted (`UploadersConfig::save` on Windows) with its plain text.
fn decrypt(v: &mut Value) {
    match v {
        Value::String(s) if sharex_uploaders::legacy_secrets::is_protected(s) => {
            *s = sharex_uploaders::legacy_secrets::unprotect(s).expect("a value this test encrypted decrypts");
        }
        Value::Array(a) => a.iter_mut().for_each(decrypt),
        Value::Object(m) => m.values_mut().for_each(decrypt),
        _ => {}
    }
}

/// The differences between what 22.5 wrote and what Rust saved: a member that is gone or has another value. List
/// items are compared by position, so a removed item shows. Members Rust adds are checked by `legacy_fields`.
///
/// A `null` in the input may come back as `null`, missing or empty, or as the member's own default (`default`, the
/// same place in the Rust defaults), which the read gives a `null` the type refuses, as `SettingsBase` gives a member
/// it cannot convert. Anything else is a difference: a `null` in a member Rust keeps as raw JSON must come back as
/// `null`, and a `null` section that meant "follow the defaults" (a hotkey's `ImageSettings`) must not come back as a
/// section of its own. The one section whose default is an object is `WindowState` (no saved bounds, C#'s
/// initialiser too). A custom uploader's `Headers`, `Parameters` or `Arguments` whose values are all `null` (`nullstr`;
/// the 22.5 UI writes `""`) may come back empty: their values are plain `String`s here, which refuse a `null`.
fn differences(path: &str, input: &Value, output: Option<&Value>, default: Option<&Value>, out: &mut Vec<String>) {
    let Some(output) = output else {
        if !input.is_null() && !null_dictionary(path, input) {
            out.push(format!("{path}: dropped ({input})"));
        }
        return;
    };
    let empty = |v: &Value| match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => m.is_empty(),
        _ => false,
    };
    let section = |v: &Value| matches!(v, Value::Object(m) if !m.is_empty());
    match (input, output) {
        (Value::Null, w) if empty(w) => {}
        (Value::Null, w) if default == Some(w) && (!section(w) || path.ends_with(".WindowState")) => {}
        (Value::Object(_), Value::Object(b)) if b.is_empty() && null_dictionary(path, input) => {}
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in a {
                differences(&format!("{path}.{k}"), v, b.get(k), default.and_then(|d| d.get(k)), out);
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                out.push(format!("{path}: {} items -> {}", a.len(), b.len()));
                return;
            }
            // Items have no default of their own here, so the first default item stands for every item.
            let item = default.and_then(|d| d.get(0));
            for (i, (v, w)) in a.iter().zip(b).enumerate() {
                differences(&format!("{path}[{i}]"), v, Some(w), item, out);
            }
        }
        (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => {}
        _ if input != output => out.push(format!("{path}: {input} -> {output}")),
        _ => {}
    }
}

/// A custom uploader's string dictionary (`Headers`, `Parameters`, `Arguments`) whose values are all `null`.
fn null_dictionary(path: &str, v: &Value) -> bool {
    path.starts_with(".CustomUploadersList[")
        && [".Headers", ".Parameters", ".Arguments"].iter().any(|d| path.ends_with(d))
        && matches!(v, Value::Object(m) if !m.is_empty() && m.values().all(Value::is_null))
}

/// The Rust defaults laid out like `file`, for [`differences`]: a hotkey's task settings stand against the default
/// task settings, and the uploader sections that are `None` by default against their own type's default.
fn defaults_for(file: &str) -> Value {
    let app = serde_json::to_value(ApplicationConfig::default()).unwrap();
    match file {
        "ApplicationConfig.json" => app,
        "HotkeysConfig.json" => serde_json::json!({"Hotkeys": [{"TaskSettings": app["DefaultTaskSettings"]}]}),
        _ => {
            let mut up = serde_json::to_value(UploadersConfig::default()).unwrap();
            let oauth = serde_json::to_value(sharex_uploaders::oauth::OAuthInfo::default()).unwrap();
            up["FlickrOAuthInfo"] = oauth;
            let folder = serde_json::to_value(sharex_uploaders::config::BoxFileEntry::default()).unwrap();
            up["BoxSelectedFolder"]["parent"] = folder;
            up
        }
    }
}

/// Differences that are known and not a loss of the user's value.
fn expected(difference: &str) -> bool {
    // Rust stamps its own version, as C# does.
    difference.starts_with(".ApplicationVersion:")
        // `InputKey.Enter` and `InputKey.Return` are the same value (13); Json.NET reads both names.
        || (difference.contains(".HotkeyInfo.Hotkey:") && difference.contains("Enter") && difference.contains("Return"))
        // A `null` hotkey list (C#'s initialiser is the default list, and 22.5 never writes one) reads as the default
        // hotkeys, the member's own default.
        || difference == format!(".Hotkeys: null -> {}", serde_json::to_value(HotkeysConfig::default()).unwrap()["Hotkeys"])
        // A combination of PNG filter flags becomes `AllFilters` (#1762); the C# UI offers single values only.
        || (difference.contains(".ImagePNGFilter:") && difference.contains(", ") && difference.ends_with("-> \"AllFilters\""))
}

fn assert_round_trips(variant: &str, file: &str, input: &Value, output: &Value) {
    let mut found = Vec::new();
    differences("", input, Some(output), Some(&defaults_for(file)), &mut found);
    found.retain(|d| !expected(d));
    assert!(found.is_empty(), "{variant}/{file}: values 22.5 wrote did not survive a Rust load and save:\n{}", found.join("\n"));
}

/// `AppState::load` and `AppState::save` for the two files `sharex-core` reads, in a copy of the variant's folder.
fn app_and_hotkeys(variant: &str) -> Option<[(LoadReport, Value, Value); 2]> {
    let source = fixtures().join(variant);
    if !source.join("ApplicationConfig.json").exists() {
        return None;
    }
    let dir = temp_dir(variant);
    let backup = dir.join("Backup");
    for name in ["ApplicationConfig.json", "HotkeysConfig.json"] {
        std::fs::copy(source.join(name), dir.join(name)).unwrap();
    }
    let (mut config, app_report): (ApplicationConfig, _) = settings::load_reported(&dir.join("ApplicationConfig.json"), Some(&backup));
    settings::compat::application_config(&mut config, false);
    let (mut hotkeys, hk_report): (HotkeysConfig, _) = settings::load_reported(&dir.join("HotkeysConfig.json"), Some(&backup));
    settings::compat::hotkeys_config(&mut hotkeys, &config.application_version, false);

    config.application_version = settings::SHAREX_VERSION.into();
    settings::save_private(&config, &dir.join("ApplicationConfig.json"), Some(&backup)).unwrap();
    hotkeys.application_version = settings::SHAREX_VERSION.into();
    for h in &mut hotkeys.hotkeys {
        h.task_settings.cleanup();
    }
    settings::save_private(&hotkeys, &dir.join("HotkeysConfig.json"), Some(&backup)).unwrap();

    let result = [
        (app_report, read_json(&source.join("ApplicationConfig.json")), read_json(&dir.join("ApplicationConfig.json"))),
        (hk_report, read_json(&source.join("HotkeysConfig.json")), read_json(&dir.join("HotkeysConfig.json"))),
    ];
    let _ = std::fs::remove_dir_all(dir);
    Some(result)
}

/// `AppState::load` and `AppState::save_uploaders` for `UploadersConfig.json`.
fn uploaders(variant: &str) -> (LoadReport, Value, Value) {
    let source = fixtures().join(variant).join("UploadersConfig.json");
    let dir = temp_dir(&format!("{variant}-up"));
    let path = dir.join("UploadersConfig.json");
    std::fs::copy(&source, &path).unwrap();
    let backup = dir.join("Backup");
    let (mut config, report) = UploadersConfig::load_reported(&path, Some(&backup));
    config.backward_compatibility();
    config.save(&path, Some(&backup)).unwrap();
    let mut saved = read_json(&path);
    decrypt(&mut saved);
    let _ = std::fs::remove_dir_all(dir);
    (report, read_json(&source), saved)
}

const VARIANTS: [&str; 5] = ["main", "nullstr", "nullcoll", "nullobj", "dpapifail"];

#[test]
fn every_value_a_22_5_user_saved_survives_a_rust_load_and_save() {
    for variant in VARIANTS {
        if let Some(files) = app_and_hotkeys(variant) {
            for ((report, input, output), file) in files.iter().zip(["ApplicationConfig.json", "HotkeysConfig.json"]) {
                assert_eq!(report.unreadable, None, "{variant}/{file} was not read: the app would start without it");
                assert_round_trips(variant, file, input, output);
            }
        }
        let (report, input, output) = uploaders(variant);
        assert_eq!(report.unreadable, None, "{variant}/UploadersConfig.json was not read: every destination would reset");
        assert_round_trips(variant, "UploadersConfig.json", &input, &output);
    }
}

/// The file with every member filled parses as it is, without the `null`-free second read
/// (`settings::parse_value`), so a member whose type stops matching 22.5's shows up here even though the app would
/// still read the file.
#[test]
fn a_full_22_5_file_needs_no_lenient_read() {
    let dir = fixtures().join("main");
    serde_json::from_value::<ApplicationConfig>(read_json(&dir.join("ApplicationConfig.json"))).unwrap();
    serde_json::from_value::<HotkeysConfig>(read_json(&dir.join("HotkeysConfig.json"))).unwrap();
    UploadersConfig::from_legacy_value(read_json(&dir.join("UploadersConfig.json"))).unwrap();
}

/// The real cases behind the `null` reads: a GitHub token without a refresh token and a Flickr account without a
/// private key, as 22.5 saves them. Each used to reset every destination.
#[test]
fn the_nulls_22_5_writes_in_normal_use_keep_the_file() {
    let json = r#"{
        "ApplicationVersion": "22.5.0",
        "GistOAuth2Info": {"Client_ID": "id", "Client_Secret": "secret",
            "Token": {"access_token": "gho_x", "refresh_token": null, "expires_in": 0, "token_type": "bearer", "scope": "gist"}},
        "FlickrOAuthInfo": {"Description": "Flickr", "OAuthVersion": "1.0", "ConsumerKey": "k", "ConsumerSecret": "s",
            "ConsumerPrivateKey": null, "AuthToken": "t", "AuthSecret": "a", "AuthVerifier": null, "UserToken": null, "UserSecret": null},
        "TextDestination": "Gist"
    }"#;
    let dir = temp_dir("normal-nulls");
    let path = dir.join("UploadersConfig.json");
    std::fs::write(&path, json).unwrap();
    let (config, report) = UploadersConfig::load_reported(&path, None);
    assert_eq!(report.unreadable, None);
    let gist = config.gist_oauth2_info.as_ref().and_then(|i| i.token.as_ref()).expect("the GitHub token is kept");
    assert_eq!(gist.access_token, "gho_x");
    assert_eq!(config.flickr_oauth_info.as_ref().expect("the Flickr account is kept").consumer_key, "k");
    let _ = std::fs::remove_dir_all(dir);
}

/// A file that cannot be read even without its `null`s is kept as `<name>.unreadable-<date>` beside the backups, so
/// the saves that follow never lose the user's only copy, and the app is told (`LoadReport::unreadable`).
#[test]
fn an_unreadable_file_is_reported_and_kept() {
    let dir = temp_dir("unreadable");
    let path = dir.join("UploadersConfig.json");
    let backup = dir.join("Backup");
    let original = r#"{"ApplicationVersion":"22.5.0","FTPSelectedImage":"not a number"}"#;
    std::fs::write(&path, original).unwrap();
    let (_, report) = UploadersConfig::load_reported(&path, Some(&backup));
    assert!(report.unreadable.is_some());

    let kept = settings::preserve_unreadable(&path, &backup).unwrap();
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), original);
    let name = kept.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("UploadersConfig.json.unreadable-"), "{name}");
    // Kept once: a second start with the same file reuses the copy.
    assert_eq!(settings::preserve_unreadable(&path, &backup).unwrap(), kept);
    // Two saves later (the second rotates `Backup/UploadersConfig.json`), the copy is still there.
    let mut config = UploadersConfig::default();
    config.save(&path, Some(&backup)).unwrap();
    config.save(&path, Some(&backup)).unwrap();
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), original);
    // A later start does not take it for a weekly backup.
    let (_, report) = UploadersConfig::load_reported(&path, Some(&backup));
    assert_eq!(report.unreadable, None);
    let _ = std::fs::remove_dir_all(dir);
}

/// A `null` list item is never removed: the accounts after it would move up one, and `FTPSelectedImage` would point
/// at another account. The file is refused (and kept) instead.
#[test]
fn a_null_list_item_is_not_removed() {
    let dir = temp_dir("null-item");
    let path = dir.join("UploadersConfig.json");
    std::fs::write(
        &path,
        r#"{"ApplicationVersion":"22.5.0","FTPAccountList":[null,{"Name":"wanted","Host":"a"},{"Name":"other","Host":"b"}],"FTPSelectedImage":1}"#,
    )
    .unwrap();
    let (config, report) = UploadersConfig::load_reported(&path, None);
    if report.unreadable.is_none() {
        // A list type that takes a `null` item keeps it, so index 1 is still the wanted account.
        assert_eq!(config.ftp_account_list.len(), 3);
        assert_eq!(config.ftp_account_list[config.ftp_selected_image as usize].name.as_deref(), Some("wanted"));
    }
    let _ = std::fs::remove_dir_all(dir);
}
