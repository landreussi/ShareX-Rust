//! ShareX's native messaging host (`ShareX.NativeMessagingHost`). The browser starts it for each message the ShareX
//! extension sends (`chrome.runtime.sendNativeMessage`), with its standard input and output connected to the browser.
//! It reads the one message, echoes it back as the reply, saves it to a temp `.json` file and starts ShareX with
//! `-NativeMessagingInput <file>`, which uploads what the message names.
//!
//! Started without arguments (the browser always passes some), it only says what it is for.

// No console window: the browser starts it in the background.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod host;
mod sys;

fn main() {
    // First, before anything loads a DLL: on Windows only System32 and the executable's folder are searched.
    sys::restrict_dll_search_path();
    if std::env::args_os().len() <= 1 {
        sys::show_message(host::ABOUT_TEXT, host::ABOUT_TITLE, sys::Icon::Information);
        return;
    }
    let result = host::run(&mut std::io::stdin().lock(), &mut std::io::stdout().lock());
    if let Err(e) = result {
        // `Exception.ShowError`: the error in a box titled "ShareX - Error".
        sys::show_message(&e.to_string(), host::ERROR_TITLE, sys::Icon::Error);
    }
}
