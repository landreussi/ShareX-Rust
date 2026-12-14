//! ShareX's own API keys (C# `APIKeys`) and the clients built from them (C# `UploaderOAuthClientFactory`).
//!
//! The keys are built in at compile time from the `SHAREX_*` environment variables, as C# builds them in from
//! `APIKeysLocal.cs`. The release workflow sets the variables from the `API_KEYS` secret
//! (`scripts/api-keys-env.ps1`); a local build takes them from `api-keys/APIKeysLocal.env`, which git ignores, as it
//! does `APIKeysLocal.cs` (`build.rs`). A build without them has empty keys, as a C# build without `APIKeysLocal.cs`
//! does: the services that need one then fail to sign in or upload.

use crate::oauth::{OAuth2Info, OAuthInfo};

/// The value of the build's environment variable `$name`, else empty.
macro_rules! key {
    ($name:literal) => {
        match option_env!($name) {
            Some(value) => value,
            None => "",
        }
    };
}

// Image uploaders
pub const IMGUR_CLIENT_ID: &str = key!("SHAREX_IMGUR_CLIENT_ID");
pub const IMGUR_CLIENT_SECRET: &str = key!("SHAREX_IMGUR_CLIENT_SECRET");
pub const IMAGESHACK_KEY: &str = key!("SHAREX_IMAGESHACK_KEY");
pub const FLICKR_KEY: &str = key!("SHAREX_FLICKR_KEY");
pub const FLICKR_SECRET: &str = key!("SHAREX_FLICKR_SECRET");

// Text uploaders
pub const PASTEBIN_KEY: &str = key!("SHAREX_PASTEBIN_KEY");
pub const GITHUB_CLIENT_ID: &str = key!("SHAREX_GITHUB_CLIENT_ID");
pub const GITHUB_CLIENT_SECRET: &str = key!("SHAREX_GITHUB_CLIENT_SECRET");
pub const PASTE_EE_KEY: &str = key!("SHAREX_PASTE_EE_KEY");

// File uploaders
pub const DROPBOX_CLIENT_ID: &str = key!("SHAREX_DROPBOX_CLIENT_ID");
pub const DROPBOX_CLIENT_SECRET: &str = key!("SHAREX_DROPBOX_CLIENT_SECRET");
pub const BOX_CLIENT_ID: &str = key!("SHAREX_BOX_CLIENT_ID");
pub const BOX_CLIENT_SECRET: &str = key!("SHAREX_BOX_CLIENT_SECRET");
pub const SENDSPACE_KEY: &str = key!("SHAREX_SENDSPACE_KEY");
pub const MEDIAFIRE_APP_ID: &str = key!("SHAREX_MEDIAFIRE_APP_ID");
pub const MEDIAFIRE_API_KEY: &str = key!("SHAREX_MEDIAFIRE_API_KEY");
pub const ONEDRIVE_CLIENT_ID: &str = key!("SHAREX_ONEDRIVE_CLIENT_ID");
pub const ONEDRIVE_CLIENT_SECRET: &str = key!("SHAREX_ONEDRIVE_CLIENT_SECRET");

// URL shorteners
pub const BITLY_CLIENT_ID: &str = key!("SHAREX_BITLY_CLIENT_ID");
pub const BITLY_CLIENT_SECRET: &str = key!("SHAREX_BITLY_CLIENT_SECRET");

// Other services
pub const GOOGLE_CLIENT_ID: &str = key!("SHAREX_GOOGLE_CLIENT_ID");
pub const GOOGLE_CLIENT_SECRET: &str = key!("SHAREX_GOOGLE_CLIENT_SECRET");

/// The built-in OAuth 2.0 client ID and secret an uploader signs in with (`UploaderOAuthClientFactory.Create*`), by the
/// uploader ids [`crate::instance_oauth`] uses. `None` for an uploader with no OAuth 2.0 client, or when this build has
/// no client ID for it.
pub fn oauth2_client(uploader: &str) -> Option<(&'static str, &'static str)> {
    let client = match uploader {
        "Imgur" => (IMGUR_CLIENT_ID, IMGUR_CLIENT_SECRET),
        "Gist" => (GITHUB_CLIENT_ID, GITHUB_CLIENT_SECRET),
        "Dropbox" => (DROPBOX_CLIENT_ID, DROPBOX_CLIENT_SECRET),
        "OneDrive" => (ONEDRIVE_CLIENT_ID, ONEDRIVE_CLIENT_SECRET),
        "Box" => (BOX_CLIENT_ID, BOX_CLIENT_SECRET),
        "Bitly" => (BITLY_CLIENT_ID, BITLY_CLIENT_SECRET),
        // C# signs all three Google services in with one client.
        "GoogleDrive" | "YouTube" | "GoogleCloudStorage" => (GOOGLE_CLIENT_ID, GOOGLE_CLIENT_SECRET),
        _ => return None,
    };
    (!client.0.is_empty()).then_some(client)
}

/// [`oauth2_client`] as a fresh, signed-out account.
pub fn oauth2_info(uploader: &str) -> Option<OAuth2Info> {
    oauth2_client(uploader).map(|(id, secret)| OAuth2Info::new(id, secret))
}

/// The built-in OAuth 1.0a consumer key and secret of Flickr (`UploaderOAuthClientFactory.CreateFlickr`). `None` for
/// any other uploader, or when this build has no key for it.
pub fn oauth1_consumer(uploader: &str) -> Option<(&'static str, &'static str)> {
    let consumer = match uploader {
        "Flickr" => (FLICKR_KEY, FLICKR_SECRET),
        _ => return None,
    };
    (!consumer.0.is_empty() && !consumer.1.is_empty()).then_some(consumer)
}

/// [`oauth1_consumer`] as a fresh, signed-out account.
pub fn oauth1_info(uploader: &str) -> Option<OAuthInfo> {
    oauth1_consumer(uploader).map(|(key, secret)| OAuthInfo::new(key, secret))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    /// The quoted `SHAREX_*` names in `source`.
    fn names(source: &str) -> BTreeSet<&str> {
        source
            .split('"')
            .chain(source.split('\''))
            .filter(|s| s.len() > "SHAREX_".len() && s.starts_with("SHAREX_") && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
            .collect()
    }

    /// The release workflow exports exactly the keys this module reads, so none is left out of a release build.
    #[test]
    fn the_workflow_sets_every_key() {
        let rust = names(include_str!("api_keys.rs"));
        let script = names(include_str!("../../../scripts/api-keys-env.ps1"));
        assert_eq!(rust.len(), 22, "{rust:?}");
        assert_eq!(script, rust);
    }

    /// The example of `APIKeysLocal.env` lists exactly the keys this module reads, so a copy of it leaves none out.
    #[test]
    fn the_local_example_lists_every_key() {
        let rust = names(include_str!("api_keys.rs"));
        let example: BTreeSet<&str> = include_str!("../api-keys/APIKeysExample.env")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('=').map(|(name, _)| name.trim()))
            .collect();
        assert_eq!(example, rust);
    }
}
