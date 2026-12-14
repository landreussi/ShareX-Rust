//! Direct typed field access for [`UploadersConfig`] by C# property path.
//!
//! Destination settings pages describe their editors with C# property paths (`&[Step]`). Reading and writing through
//! typed accessors keeps every field read and edit O(1) directly against `UploadersConfig`, without serialising the
//! whole configuration (or even an enclosing settings struct or account list) to JSON.
//!
//! Tests in `destination_fields_tests.rs` verify this mapping against every top-level property of `UploadersConfig`
//! and every editor path shown by `destination_pages`, so adding a field without wiring it here fails immediately.

use crate::destination_pages::Step;
use serde_json::{Map, Value};
use sharex_uploaders::UploadersConfig;
use sharex_uploaders::config::{
    AccountType, AmazonS3Settings, AmazonS3StorageClass, BoxShareAccessLevel, CheveretoUploader, FlickrSettings,
    GoogleDriveSharedDrive, ImageShackOptions, ImgFishSettings, ImgurThumbnailType, KuttSettings, LambdaSettings,
    LobFileSettings, LocalhostAccount, PastebinExpiration, PastebinPrivacy, PastebinSettings, PlikSettings,
    PomfUploader, PrivateBinExpiration, PrivateBinFormat, PrivateBinSettings, PushbulletSettings, YouTubeVideoPrivacy,
};
use sharex_uploaders::ftp::{BrowserProtocol, FtpAccount, FtpProtocol, FtpsEncryption};

trait FieldAccess {
    fn get_value(&self) -> Value;

    fn get_bool(&self) -> bool {
        false
    }

    fn get_text(&self) -> String {
        String::new()
    }

    fn get_number(&self) -> f64 {
        0.0
    }

    fn get_i64(&self) -> Option<i64> {
        None
    }

    fn set_value(&mut self, value: Value) -> Result<(), String>;
}

impl FieldAccess for bool {
    fn get_value(&self) -> Value {
        Value::Bool(*self)
    }

    fn get_bool(&self) -> bool {
        *self
    }

    fn set_value(&mut self, value: Value) -> Result<(), String> {
        match value {
            Value::Bool(b) => {
                *self = b;
                Ok(())
            }
            _ => Err("invalid type: expected a boolean".into()),
        }
    }
}

impl FieldAccess for String {
    fn get_value(&self) -> Value {
        Value::String(self.clone())
    }

    fn get_text(&self) -> String {
        self.clone()
    }

    fn set_value(&mut self, value: Value) -> Result<(), String> {
        match value {
            Value::String(s) => {
                *self = s;
                Ok(())
            }
            _ => Err("invalid type: expected a string".into()),
        }
    }
}

impl FieldAccess for Option<String> {
    fn get_value(&self) -> Value {
        match self {
            Some(s) => Value::String(s.clone()),
            None => Value::Null,
        }
    }

    fn get_text(&self) -> String {
        self.clone().unwrap_or_default()
    }

    fn set_value(&mut self, value: Value) -> Result<(), String> {
        match value {
            Value::String(s) => {
                *self = Some(s);
                Ok(())
            }
            Value::Null => {
                *self = None;
                Ok(())
            }
            _ => Err("invalid type: expected a string or null".into()),
        }
    }
}

impl FieldAccess for i32 {
    fn get_value(&self) -> Value {
        Value::from(*self)
    }

    fn get_number(&self) -> f64 {
        *self as f64
    }

    fn get_i64(&self) -> Option<i64> {
        Some(*self as i64)
    }

    fn set_value(&mut self, value: Value) -> Result<(), String> {
        let Some(n) = value.as_i64().and_then(|v| i32::try_from(v).ok()) else {
            return Err("invalid type: expected an integer".into());
        };
        *self = n;
        Ok(())
    }
}

impl FieldAccess for f64 {
    fn get_value(&self) -> Value {
        serde_json::Number::from_f64(*self).map(Value::Number).unwrap_or(Value::Null)
    }

    fn get_number(&self) -> f64 {
        *self
    }

    fn set_value(&mut self, value: Value) -> Result<(), String> {
        let Some(n) = value.as_f64() else {
            return Err("invalid type: expected a number".into());
        };
        *self = n;
        Ok(())
    }
}

fn set_null_default_string(slot: &mut String, value: Value) -> Result<(), String> {
    match value {
        Value::String(s) => {
            *slot = s;
            Ok(())
        }
        Value::Null => {
            slot.clear();
            Ok(())
        }
        _ => Err("invalid type: expected a string or null".into()),
    }
}

macro_rules! impl_named_enum_field {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl FieldAccess for $ty {
                fn get_value(&self) -> Value {
                    Value::String(self.name().into())
                }

                fn get_text(&self) -> String {
                    self.name().into()
                }

                fn set_value(&mut self, value: Value) -> Result<(), String> {
                    *self = match value {
                        Value::String(s) => Self::from_name(&s).unwrap_or_default(),
                        Value::Number(n) => n.as_u64().and_then(|i| Self::ALL.get(i as usize).copied()).unwrap_or_default(),
                        _ => Self::default(),
                    };
                    Ok(())
                }
            }
        )+
    };
}

impl_named_enum_field!(
    AccountType,
    ImgurThumbnailType,
    AmazonS3StorageClass,
    PastebinPrivacy,
    PastebinExpiration,
    PrivateBinExpiration,
    PrivateBinFormat,
    BoxShareAccessLevel,
    YouTubeVideoPrivacy,
    FtpProtocol,
    BrowserProtocol,
    FtpsEncryption,
);

/// Resolved reference to a leaf setting: either a typed Rust field or an entry in an `other` JSON map.
enum LeafRef<'a> {
    Typed(&'a dyn FieldAccess),
    Json(&'a Value),
}

impl LeafRef<'_> {
    fn get_value(&self) -> Value {
        match self {
            LeafRef::Typed(f) => f.get_value(),
            LeafRef::Json(v) => (*v).clone(),
        }
    }

    fn get_bool(&self) -> bool {
        match self {
            LeafRef::Typed(f) => f.get_bool(),
            LeafRef::Json(v) => v.as_bool().unwrap_or(false),
        }
    }

    fn get_text(&self) -> String {
        match self {
            LeafRef::Typed(f) => f.get_text(),
            LeafRef::Json(v) => v.as_str().unwrap_or("").to_string(),
        }
    }

    fn get_number(&self) -> f64 {
        match self {
            LeafRef::Typed(f) => f.get_number(),
            LeafRef::Json(v) => v.as_f64().unwrap_or(0.0),
        }
    }

    fn get_i64(&self) -> Option<i64> {
        match self {
            LeafRef::Typed(f) => f.get_i64(),
            LeafRef::Json(v) => v.as_i64(),
        }
    }
}

pub(crate) fn at_value<'a>(value: &'a Value, path: &[Step]) -> Option<&'a Value> {
    path.iter().try_fold(value, |v, step| match step {
        Step::Key(key) => v.get(*key),
        Step::Index(index) => v.get(*index),
    })
}

fn set_in_map(map: &mut Map<String, Value>, key: &str, rest: &[Step], value: Value, full_path: &[Step]) -> Result<(), String> {
    let Some((last, parents)) = rest.split_last() else {
        map.insert(key.to_string(), value);
        return Ok(());
    };
    let mut target = map.get_mut(key).ok_or_else(|| format!("no setting at {full_path:?}"))?;
    for step in parents {
        target = match step {
            Step::Key(k) => target.get_mut(*k),
            Step::Index(i) => target.get_mut(*i),
        }
        .ok_or_else(|| format!("no setting at {full_path:?}"))?;
    }
    match (last, target) {
        (Step::Key(k), Value::Object(obj)) => {
            obj.insert((*k).to_string(), value);
            Ok(())
        }
        (Step::Index(i), Value::Array(items)) if *i < items.len() => {
            items[*i] = value;
            Ok(())
        }
        _ => Err(format!("no setting at {full_path:?}")),
    }
}

trait ObjectAccess {
    fn get_typed(&self, key: &str) -> Option<&dyn FieldAccess>;
    fn set_typed(&mut self, key: &str, value: Value) -> Option<Result<(), String>>;

    fn is_opaque(&self, _key: &str) -> bool {
        false
    }

    fn other(&self) -> Option<&Map<String, Value>> {
        None
    }

    fn other_mut(&mut self) -> Option<&mut Map<String, Value>> {
        None
    }

    fn resolve(&self, rest: &[Step]) -> Option<LeafRef<'_>> {
        let (Step::Key(key), tail) = rest.split_first()? else {
            return None;
        };
        if let Some(field) = self.get_typed(key) {
            return tail.is_empty().then_some(LeafRef::Typed(field));
        }
        if self.is_opaque(key) {
            return None;
        }
        let val = self.other()?.get(*key)?;
        at_value(val, tail).map(LeafRef::Json)
    }

    fn write(&mut self, rest: &[Step], value: Value, full_path: &[Step]) -> Result<(), String> {
        let Some((Step::Key(key), tail)) = rest.split_first() else {
            return Err(format!("no setting at {full_path:?}"));
        };
        if self.get_typed(key).is_some() {
            if !tail.is_empty() {
                return Err(format!("no setting at {full_path:?}"));
            }
            return self.set_typed(key, value).unwrap_or_else(|| Err(format!("no setting at {full_path:?}")));
        }
        if self.is_opaque(key) {
            return Err(format!("no setting at {full_path:?}"));
        }
        let Some(other) = self.other_mut() else {
            return Err(format!("no setting at {full_path:?}"));
        };
        set_in_map(other, key, tail, value, full_path)
    }
}

macro_rules! set_field_expr {
    ($self:ident, $field:ident, $value:ident) => {
        FieldAccess::set_value(&mut $self.$field, $value)
    };
    ($self:ident, $field:ident, $value:ident, null_default) => {
        set_null_default_string(&mut $self.$field, $value)
    };
}

macro_rules! impl_object_access {
    (
        $ty:ty
        $(, other: $other:ident)?
        $(, opaque: [$($opaque:literal),* $(,)?])?
        {
            $($name:literal => $field:ident $(($mode:ident))?,)*
        }
    ) => {
        impl ObjectAccess for $ty {
            fn get_typed(&self, key: &str) -> Option<&dyn FieldAccess> {
                match key {
                    $($name => Some(&self.$field),)*
                    _ => None,
                }
            }

            fn set_typed(&mut self, key: &str, value: Value) -> Option<Result<(), String>> {
                match key {
                    $($name => Some(set_field_expr!(self, $field, value $(, $mode)?)),)*
                    _ => None,
                }
            }

            $(
                fn is_opaque(&self, key: &str) -> bool {
                    matches!(key, $($opaque)|*)
                }
            )?

            $(
                fn other(&self) -> Option<&Map<String, Value>> {
                    Some(&self.$other)
                }

                fn other_mut(&mut self) -> Option<&mut Map<String, Value>> {
                    Some(&mut self.$other)
                }
            )?
        }
    };
}

impl_object_access!(ImageShackOptions {
    "Username" => username,
    "Password" => password,
    "IsPublic" => is_public,
    "Auth_token" => auth_token,
    "ThumbnailWidth" => thumbnail_width,
    "ThumbnailHeight" => thumbnail_height,
});

impl_object_access!(FlickrSettings {
    "DirectLink" => direct_link,
    "Title" => title,
    "Description" => description,
    "Tags" => tags,
    "IsPublic" => is_public,
    "IsFriend" => is_friend,
    "IsFamily" => is_family,
    "SafetyLevel" => safety_level,
    "ContentType" => content_type,
    "Hidden" => hidden,
});

impl_object_access!(CheveretoUploader {
    "UploadURL" => upload_url,
    "APIKey" => api_key,
});

impl_object_access!(AmazonS3Settings {
    "AccessKeyID" => access_key_id,
    "SecretAccessKey" => secret_access_key,
    "Endpoint" => endpoint,
    "Region" => region,
    "UsePathStyle" => use_path_style,
    "Bucket" => bucket,
    "ObjectPrefix" => object_prefix,
    "UseCustomCNAME" => use_custom_cname,
    "CustomDomain" => custom_domain,
    "StorageClass" => storage_class,
    "SetPublicACL" => set_public_acl,
    "SignedPayload" => signed_payload,
    "UseMultipartUpload" => use_multipart_upload,
    "MultipartConcurrency" => multipart_concurrency,
    "RemoveExtensionImage" => remove_extension_image,
    "RemoveExtensionVideo" => remove_extension_video,
    "RemoveExtensionText" => remove_extension_text,
});

impl_object_access!(LambdaSettings {
    "UserAPIKey" => user_api_key,
    "UploadURL" => upload_url,
});

impl_object_access!(PomfUploader {
    "UploadURL" => upload_url,
    "ResultURL" => result_url,
});

impl_object_access!(LocalhostAccount, other: other {
    "Name" => name,
    "LocalhostRoot" => localhost_root,
    "Port" => port,
    "UserName" => user_name,
    "Password" => password,
    "SubFolderPath" => sub_folder_path,
    "HttpHomePath" => http_home_path,
    "HttpHomePathAutoAddSubFolderPath" => http_home_path_auto_add_sub_folder_path,
    "HttpHomePathNoExtension" => http_home_path_no_extension,
});

impl_object_access!(KuttSettings {
    "Host" => host,
    "APIKey" => api_key,
    "Password" => password,
    "Reuse" => reuse,
    "Domain" => domain,
});

impl_object_access!(GoogleDriveSharedDrive {
    "id" => id,
    "name" => name,
});

impl_object_access!(PastebinSettings {
    "Username" => username,
    "Password" => password,
    "Exposure" => exposure,
    "Expiration" => expiration,
    "Title" => title,
    "TextFormat" => text_format,
    "UserKey" => user_key,
    "RawURL" => raw_url,
});

impl_object_access!(PrivateBinSettings {
    "Username" => username,
    "Password" => password,
    "BurnAfterReading" => burn_after_reading,
    "Expiration" => expiration,
    "Format" => format,
    "CustomUrl" => custom_url,
    "PastePassword" => paste_password,
});

impl_object_access!(ImgFishSettings {
    "APIKey" => api_key (null_default),
    "FileIDLength" => file_id_length,
});

impl_object_access!(PlikSettings {
    "URL" => url (null_default),
    "APIKey" => api_key (null_default),
    "IsSecured" => is_secured,
    "Login" => login (null_default),
    "Password" => password (null_default),
    "Removable" => removable,
    "OneShot" => one_shot,
    "TTLUnit" => ttl_unit,
    "TTL" => ttl,
    "HasComment" => has_comment,
    "Comment" => comment (null_default),
});

impl_object_access!(LobFileSettings {
    "UserAPIKey" => user_api_key (null_default),
});

impl_object_access!(PushbulletSettings, opaque: ["DeviceList"] {
    "UserAPIKey" => user_api_key,
    "SelectedDevice" => selected_device,
});

impl_object_access!(FtpAccount, other: other {
    "Name" => name,
    "Protocol" => protocol,
    "Host" => host,
    "Port" => port,
    "Username" => username,
    "Password" => password,
    "IsActive" => is_active,
    "SubFolderPath" => sub_folder_path,
    "BrowserProtocol" => browser_protocol,
    "HttpHomePath" => http_home_path,
    "HttpHomePathAutoAddSubFolderPath" => http_home_path_auto_add_sub_folder_path,
    "HttpHomePathNoExtension" => http_home_path_no_extension,
    "FTPSEncryption" => ftps_encryption,
    "FTPSCertificateLocation" => ftps_certificate_location,
    "FTPSAcceptInvalidCertificate" => ftps_accept_invalid_certificate,
    "Keypath" => keypath,
    "Passphrase" => passphrase,
});

macro_rules! top_level_access {
    (
        scalars: { $($sname:literal => $sfield:ident $(($smode:ident))?,)* }
        objects: { $($oname:literal => $ofield:ident,)* }
        lists: { $($lname:literal => $lfield:ident,)* }
        opaque: [ $($qname:literal,)* ]
    ) => {
        /// Every top-level C# property name modeled on `UploadersConfig` (excluding unknown entries in `other`).
        #[cfg(test)]
        pub(crate) const TOP_LEVEL_NAMES: &[&str] = &[
            $($sname,)*
            $($oname,)*
            $($lname,)*
            $($qname,)*
        ];

        fn resolve<'a>(config: &'a UploadersConfig, path: &[Step]) -> Option<LeafRef<'a>> {
            let (Step::Key(key), rest) = path.split_first()? else {
                return None;
            };
            match *key {
                $($sname => rest.is_empty().then_some(LeafRef::Typed(&config.$sfield)),)*
                $($oname => config.$ofield.resolve(rest),)*
                $($lname => {
                    let (Step::Index(index), tail) = rest.split_first()? else {
                        return None;
                    };
                    config.$lfield.get(*index)?.resolve(tail)
                })*
                $($qname => None,)*
                _ => at_value(config.other.get(*key)?, rest).map(LeafRef::Json),
            }
        }

        /// Writes `value` directly into the typed field at `path` (or into `other` for unknown keys).
        /// Rejects wrong types or invalid paths without mutating `config`.
        pub(crate) fn set(config: &mut UploadersConfig, path: &[Step], value: Value) -> Result<(), String> {
            let Some((Step::Key(key), rest)) = path.split_first() else {
                return Err(if path.is_empty() { "empty path".into() } else { format!("no setting at {path:?}") });
            };
            match *key {
                $(
                    $sname => {
                        if !rest.is_empty() {
                            return Err(format!("no setting at {path:?}"));
                        }
                        set_field_expr!(config, $sfield, value $(, $smode)?)
                    }
                )*
                $($oname => config.$ofield.write(rest, value, path),)*
                $($lname => {
                    let Some((Step::Index(index), tail)) = rest.split_first() else {
                        return Err(format!("no setting at {path:?}"));
                    };
                    let item = config.$lfield.get_mut(*index).ok_or_else(|| format!("no setting at {path:?}"))?;
                    item.write(tail, value, path)
                })*
                $($qname => Err(format!("cannot edit non-scalar setting at {path:?}")),)*
                _ => set_in_map(&mut config.other, key, rest, value, path),
            }
        }
    };
}

top_level_access! {
    scalars: {
        "ImgurAccountType" => imgur_account_type,
        "ImgurDirectLink" => imgur_direct_link,
        "ImgurThumbnailType" => imgur_thumbnail_type,
        "ImgurUseGIFV" => imgur_use_gifv,
        "ImgurUploadSelectedAlbum" => imgur_upload_selected_album,
        "CheveretoDirectURL" => chevereto_direct_url,
        "VgymeUserKey" => vgyme_user_key (null_default),
        "GistPublishPublic" => gist_publish_public,
        "GistRawURL" => gist_raw_url,
        "GistCustomURL" => gist_custom_url,
        "DropboxUploadPath" => dropbox_upload_path,
        "DropboxAutoCreateShareableLink" => dropbox_auto_create_shareable_link,
        "DropboxUseDirectLink" => dropbox_use_direct_link,
        "FTPSelectedImage" => ftp_selected_image,
        "FTPSelectedText" => ftp_selected_text,
        "FTPSelectedFile" => ftp_selected_file,
        "OneDriveAutoCreateShareableLink" => onedrive_auto_create_shareable_link,
        "OneDriveUseDirectLink" => onedrive_use_direct_link,
        "GoogleDriveIsPublic" => google_drive_is_public,
        "GoogleDriveDirectLink" => google_drive_direct_link,
        "GoogleDriveUseFolder" => google_drive_use_folder,
        "GoogleDriveFolderID" => google_drive_folder_id,
        "BoxShare" => box_share,
        "BoxShareAccessLevel" => box_share_access_level,
        "YouTubePrivacyType" => youtube_privacy_type,
        "YouTubeUseShortenedLink" => youtube_use_shortened_link,
        "YouTubeShowDialog" => youtube_show_dialog,
        "GoogleCloudStorageBucket" => google_cloud_storage_bucket,
        "GoogleCloudStorageDomain" => google_cloud_storage_domain,
        "GoogleCloudStorageObjectPrefix" => google_cloud_storage_object_prefix,
        "GoogleCloudStorageRemoveExtensionImage" => google_cloud_storage_remove_extension_image,
        "GoogleCloudStorageRemoveExtensionVideo" => google_cloud_storage_remove_extension_video,
        "GoogleCloudStorageRemoveExtensionText" => google_cloud_storage_remove_extension_text,
        "GoogleCloudStorageSetPublicACL" => google_cloud_storage_set_public_acl,
        "BitlyDomain" => bitly_domain,
        "FirebaseWebAPIKey" => firebase_web_api_key,
        "FirebaseDynamicLinkDomain" => firebase_dynamic_link_domain,
        "FirebaseIsShort" => firebase_is_short,
        "HastebinCustomDomain" => hastebin_custom_domain,
        "HastebinSyntaxHighlighting" => hastebin_syntax_highlighting,
        "HastebinUseFileExtension" => hastebin_use_file_extension,
        "Paste_eeUserKey" => paste_ee_user_key,
        "Paste_eeEncryptPaste" => paste_ee_encrypt_paste,
        "UpasteUserKey" => upaste_user_key,
        "UpasteIsPublic" => upaste_is_public,
        "OneTimeSecretAPIUsername" => one_time_secret_api_username,
        "OneTimeSecretAPIKey" => one_time_secret_api_key,
        "PastieIsPublic" => pastie_is_public,
        "LocalhostSelectedImages" => localhost_selected_images,
        "LocalhostSelectedText" => localhost_selected_text,
        "LocalhostSelectedFiles" => localhost_selected_files,
        "EmailSmtpServer" => email_smtp_server (null_default),
        "EmailSmtpPort" => email_smtp_port,
        "EmailFrom" => email_from (null_default),
        "EmailPassword" => email_password (null_default),
        "EmailRememberLastTo" => email_remember_last_to,
        "EmailLastTo" => email_last_to (null_default),
        "EmailDefaultSubject" => email_default_subject (null_default),
        "EmailDefaultBody" => email_default_body (null_default),
        "EmailAutomaticSend" => email_automatic_send,
        "EmailAutomaticSendTo" => email_automatic_send_to (null_default),
        "PuushAPIKey" => puush_api_key (null_default),
        "SendSpaceAccountType" => send_space_account_type,
        "SendSpaceUsername" => send_space_username (null_default),
        "SendSpacePassword" => send_space_password (null_default),
        "MegaEmail" => mega_email (null_default),
        "MegaPassword" => mega_password (null_default),
        "MegaSessionID" => mega_session_id (null_default),
        "MegaMasterKey" => mega_master_key (null_default),
        "LocalhostrEmail" => localhostr_email (null_default),
        "LocalhostrPassword" => localhostr_password (null_default),
        "LocalhostrDirectURL" => localhostr_direct_url,
        "MediaFireUsername" => media_fire_username (null_default),
        "MediaFirePassword" => media_fire_password (null_default),
        "MediaFirePath" => media_fire_path (null_default),
        "MediaFireUseLongLink" => media_fire_use_long_link,
        "SulAPIKey" => sul_api_key (null_default),
        "StreamableUsername" => streamable_username (null_default),
        "StreamablePassword" => streamable_password (null_default),
        "StreamableUseDirectURL" => streamable_use_direct_url,
        "AzureStorageAccountName" => azure_storage_account_name,
        "AzureStorageAccountAccessKey" => azure_storage_account_access_key,
        "AzureStorageContainer" => azure_storage_container,
        "AzureStorageEnvironment" => azure_storage_environment,
        "AzureStorageCustomDomain" => azure_storage_custom_domain,
        "AzureStorageUploadPath" => azure_storage_upload_path,
        "AzureStorageCacheControl" => azure_storage_cache_control,
        "OwnCloudHost" => own_cloud_host,
        "OwnCloudUsername" => own_cloud_username,
        "OwnCloudPassword" => own_cloud_password,
        "OwnCloudPath" => own_cloud_path,
        "OwnCloudExpiryTime" => own_cloud_expiry_time,
        "OwnCloudCreateShare" => own_cloud_create_share,
        "OwnCloudDirectLink" => own_cloud_direct_link,
        "OwnCloud81Compatibility" => own_cloud_81_compatibility,
        "OwnCloudUsePreviewLinks" => own_cloud_use_preview_links,
        "OwnCloudAppendFileNameToURL" => own_cloud_append_file_name_to_url,
        "OwnCloudAutoExpire" => own_cloud_auto_expire,
        "SeafileAPIURL" => seafile_api_url,
        "SeafileAuthToken" => seafile_auth_token,
        "SeafileRepoID" => seafile_repo_id,
        "SeafilePath" => seafile_path,
        "SeafileIsLibraryEncrypted" => seafile_is_library_encrypted,
        "SeafileEncryptedLibraryPassword" => seafile_encrypted_library_password,
        "SeafileCreateShareableURL" => seafile_create_shareable_url,
        "SeafileCreateShareableURLRaw" => seafile_create_shareable_url_raw,
        "SeafileShareDaysToExpire" => seafile_share_days_to_expire,
        "SeafileSharePassword" => seafile_share_password,
        "SeafileAccInfoEmail" => seafile_acc_info_email,
        "SeafileAccInfoUsage" => seafile_acc_info_usage,
        "ImmichURL" => immich_url,
        "ImmichAPIKey" => immich_api_key,
        "ImmichAutoCreateShareableLink" => immich_auto_create_shareable_link,
        "ImmichShowMetadata" => immich_show_metadata,
        "B2ApplicationKeyId" => b2_application_key_id,
        "B2ApplicationKey" => b2_application_key,
        "B2BucketName" => b2_bucket_name,
        "B2UploadPath" => b2_upload_path,
        "B2UseCustomUrl" => b2_use_custom_url,
        "B2CustomUrl" => b2_custom_url,
        "YourlsAPIURL" => yourls_api_url,
        "YourlsSignature" => yourls_signature,
        "YourlsUsername" => yourls_username,
        "YourlsPassword" => yourls_password,
        "PolrAPIHostname" => polr_api_hostname,
        "PolrAPIKey" => polr_api_key,
        "PolrIsSecret" => polr_is_secret,
        "PolrUseAPIv1" => polr_use_api_v1,
        "ZeroWidthShortenerURL" => zero_width_shortener_url,
        "ZeroWidthShortenerToken" => zero_width_shortener_token,
        "CustomImageUploaderSelected" => custom_image_uploader_selected,
        "CustomTextUploaderSelected" => custom_text_uploader_selected,
        "CustomFileUploaderSelected" => custom_file_uploader_selected,
        "CustomURLShortenerSelected" => custom_url_shortener_selected,
        "CustomURLSharingServiceSelected" => custom_url_sharing_service_selected,
        "ApplicationVersion" => application_version,
    }
    objects: {
        "ImageShackSettings" => image_shack_settings,
        "FlickrSettings" => flickr_settings,
        "CheveretoUploader" => chevereto_uploader,
        "GoogleDriveSelectedDrive" => google_drive_selected_drive,
        "PastebinSettings" => pastebin_settings,
        "PrivateBinSettings" => private_bin_settings,
        "PomfUploader" => pomf_uploader,
        "PushbulletSettings" => pushbullet_settings,
        "ImgFishSettings" => img_fish_settings,
        "LithiioSettings" => lithiio_settings,
        "PlikSettings" => plik_settings,
        "AmazonS3Settings" => amazon_s3_settings,
        "LambdaSettings" => lambda_settings,
        "KuttSettings" => kutt_settings,
    }
    lists: {
        "FTPAccountList" => ftp_account_list,
        "LocalhostAccountList" => localhost_account_list,
    }
    opaque: [
        "ImgurOAuth2Info",
        "ImgurSelectedAlbum",
        "ImgurAlbumList",
        "FlickrOAuthInfo",
        "GistOAuth2Info",
        "DropboxOAuth2Info",
        "OneDriveV2OAuth2Info",
        "OneDriveV2SelectedFolder",
        "GoogleDriveOAuth2Info",
        "GoogleDriveUserInfo",
        "BoxOAuth2Info",
        "BoxSelectedFolder",
        "YouTubeOAuth2Info",
        "YouTubeUserInfo",
        "GoogleCloudStorageOAuth2Info",
        "GoogleCloudStorageUserInfo",
        "BitlyOAuth2Info",
        "MegaSelectedFolder",
        "CustomUploadersList",
    ]
}

pub(crate) fn get(config: &UploadersConfig, path: &[Step]) -> Value {
    resolve(config, path).map(|leaf| leaf.get_value()).unwrap_or(Value::Null)
}

pub(crate) fn get_bool(config: &UploadersConfig, path: &[Step]) -> bool {
    resolve(config, path).is_some_and(|leaf| leaf.get_bool())
}

pub(crate) fn get_text(config: &UploadersConfig, path: &[Step]) -> String {
    resolve(config, path).map(|leaf| leaf.get_text()).unwrap_or_default()
}

pub(crate) fn get_number(config: &UploadersConfig, path: &[Step]) -> f64 {
    resolve(config, path).map(|leaf| leaf.get_number()).unwrap_or(0.0)
}

pub(crate) fn get_i64(config: &UploadersConfig, path: &[Step]) -> Option<i64> {
    resolve(config, path).and_then(|leaf| leaf.get_i64())
}

#[cfg(test)]
#[path = "destination_fields_tests.rs"]
mod tests;
