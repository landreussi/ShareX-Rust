//! Windows: ShareX is started with `CreateProcessW` outside the browser's job object, as
//! `NativeMethods.CreateProcess(path, arguments, CREATE_BREAKAWAY_FROM_JOB)` does, so closing the browser does not
//! close ShareX. No handles are inherited, so ShareX does not hold the browser's pipes open. Message boxes are the
//! system's (`MessageBoxW`).

use super::Icon;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{CreateProcessW, CREATE_BREAKAWAY_FROM_JOB, PROCESS_INFORMATION, STARTUPINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Narrows the folders a DLL may be loaded from to System32 and the host's own folder
/// (`SetDefaultDllDirectories`), so that a DLL is not taken from the folder the browser started the host in nor from
/// a folder of the PATH. It only fails on a Windows without the call, which ShareX does not run on.
pub fn restrict_dll_search_path() {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
    };

    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR);
    }
}

/// `$"\"{path}\" -NativeMessagingInput \"{tempFilePath}\""`. Neither path can hold a quote or end in a backslash
/// (the temp file ends in `.json`), so plain quotes are enough.
pub fn command_line(sharex: &Path, file: &Path) -> OsString {
    let mut line = OsString::from("\"");
    line.push(sharex.as_os_str());
    line.push("\" -NativeMessagingInput \"");
    line.push(file.as_os_str());
    line.push("\"");
    line
}

/// Starts ShareX with `-NativeMessagingInput <file>`. Returns whether it started.
pub fn start_sharex(sharex: &Path, file: &Path) -> bool {
    let application = wide(sharex.as_os_str());
    // `CreateProcessW` may write to the command line, so it is a buffer of its own.
    let mut command = wide(&command_line(sharex, file));
    // SAFETY: zeroed `STARTUPINFOW` and `PROCESS_INFORMATION` are valid "no options" values; the strings are
    // NUL-terminated buffers that outlive the call; the returned handles are closed once.
    unsafe {
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut info: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_BREAKAWAY_FROM_JOB,
            std::ptr::null(),
            std::ptr::null(),
            &startup,
            &mut info,
        );
        if ok == 0 {
            return false;
        }
        CloseHandle(info.hProcess);
        CloseHandle(info.hThread);
    }
    true
}

pub fn show_message(text: &str, title: &str, icon: Icon) {
    let style = MB_OK | if icon == Icon::Error { MB_ICONERROR } else { MB_ICONINFORMATION };
    let (text, title) = (wide(OsStr::new(text)), wide(OsStr::new(title)));
    // SAFETY: NUL-terminated strings that outlive the call; no owner window.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), style) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_quotes_both_paths() {
        let line = command_line(Path::new(r"C:\Program Files\ShareX\sharex.exe"), Path::new(r"C:\Users\Me Too\AppData\Local\Temp\x.json"));
        assert_eq!(line, OsString::from(r#""C:\Program Files\ShareX\sharex.exe" -NativeMessagingInput "C:\Users\Me Too\AppData\Local\Temp\x.json""#));
    }

    #[test]
    fn a_missing_executable_is_not_started() {
        assert!(!start_sharex(Path::new(r"C:\does-not-exist\sharex.exe"), Path::new(r"C:\x.json")));
    }
}
