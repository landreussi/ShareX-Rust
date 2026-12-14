//! macOS and Linux: the Integration page registers the host with manifest files (#500, D074). ShareX is started as
//! a plain process with no standard input or output, and a message goes to standard error.

use super::Icon;
use std::path::Path;
use std::process::{Command, Stdio};

/// The other systems have no DLL search path to narrow.
pub fn restrict_dll_search_path() {}

/// Starts ShareX with `-NativeMessagingInput <file>`. Returns whether it started.
pub fn start_sharex(sharex: &Path, file: &Path) -> bool {
    Command::new(sharex).arg("-NativeMessagingInput").arg(file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

pub fn show_message(text: &str, title: &str, _icon: Icon) {
    eprintln!("{title}: {text}");
}
