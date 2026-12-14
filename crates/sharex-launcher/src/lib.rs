//! ShareX's launcher: the small, stable program that starts the right version of ShareX.
//!
//! The launcher is the program the user starts, and it never changes: the versions of ShareX live in two slots
//! next to it, and the launcher picks the one to run, checks it and starts it. When a new version fails twice,
//! the launcher goes back to the one that worked and never offers the new one again.
//!
//! Three things make this safe, and all three are here:
//!
//! - The program of the slot is hashed again right before it is started, so that a file that was changed after
//!   it was unpacked is not run.
//! - The child is started with an absolute path and in the folder of its slot, so that it finds its own
//!   libraries and not another program's.
//! - On Windows the folders a DLL may be loaded from are narrowed before anything else happens, so that the
//!   only programs that may be loaded are the ones of the system and the ones next to the program itself.
//!
//! The launcher has no window, no setting and no library of its own: it is the state machine of the updater
//! and nothing else.

pub mod sys;

use sharex_updater::error::Result;
use sharex_updater::slots::{digest_of_file, Slot, SlotStore};
use std::path::{Path, PathBuf};

/// The name of the environment variable that holds the path of the launcher.
///
/// The launcher sets it for the program it starts, so that everything in ShareX that has to point at a stable
/// path points at the launcher and not at the copy in the slot.
pub const LAUNCHER_PATH_ENV: &str = sharex_updater::sys::LAUNCHER_PATH_ENV;

/// The name of the environment variable that holds the root of the slots.
pub const SLOT_ROOT_ENV: &str = sharex_updater::sys::SLOT_ROOT_ENV;

/// The name of the environment variable that holds the slot that is running.
pub const ACTIVE_SLOT_ENV: &str = sharex_updater::sys::ACTIVE_SLOT_ENV;

/// What the launcher started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// The slot that was started.
    pub slot: Slot,
    /// The version in it.
    pub version: String,
    /// The program of the slot.
    pub exe_path: PathBuf,
    /// Whether the program ended well, so that the slot may become the active one.
    pub healthy: bool,
    /// The code the program ended with.
    pub code: i32,
}

/// The root of the slots.
///
/// In a debug build the environment wins, so that the tests may point it at a folder of their own. A release build
/// does not read it: the slots of a release are where the launcher puts them, and a variable that something else
/// set must not send the launcher to a folder of programs it never wrote. On Linux an install under ~.local~ keeps
/// the slots in the data folder of the user, so that the launcher may be replaced without the slots. Everywhere
/// else the slots are next to the launcher.
pub fn slot_root(launcher: &Path) -> PathBuf {
    if cfg!(debug_assertions)
        && let Some(root) = std::env::var_os(SLOT_ROOT_ENV).filter(|value| !value.is_empty())
    {
        return PathBuf::from(root);
    }
    if let Some(root) = sys::default_slot_root(launcher) {
        return root;
    }
    launcher
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Starts ShareX from the slots.
///
/// The slot that is tried is the one that waits, unless it has failed twice: then it goes on the skiplist and
/// the slot that is known to work runs instead. The program of the slot is hashed again right before it is
/// started, and the program is started in the folder of its slot, with the launcher as its anchor.
pub fn launch(root: &Path, launcher: &Path, arguments: &[String]) -> Result<Launch> {
    // The root of the slots is made when it is not there: a first start has nothing to run yet, and the root
    // has to be there before the state file can be written.
    sharex_updater::sys::create_dir_all_with_mode(root, sharex_updater::sys::PRIVATE_DIR)?;

    let store = SlotStore::new(root.to_path_buf());
    let mut state = store.load()?;

    // The slot that is left over from the last promotion is taken away now: the program that may still have
    // been running from it is gone by now. A failure here is not a reason to fail the start: on Windows a
    // program that is still running cannot be deleted.
    if state.pending.is_none() {
        let leftover = state.active.other();
        let _ = store.collect_slot(leftover);
    }

    // The payload that waits is tried. When it has failed twice, it goes on the skiplist and the old slot runs.
    let plan = store.begin_boot(&mut state)?;
    let (slot, version, expected, exe_rel_path) = match plan {
        Some(plan) => (plan.slot, plan.version, Some(plan.exe_sha256), plan.exe_rel_path),
        None => (
            state.active,
            state.active_version.clone(),
            state.active_sha256,
            state.active_exe_rel_path.clone(),
        ),
    };

    // The digest of the program is checked right before it is started: between the moment the payload was
    // unpacked and this moment, the file on the disk may have been changed.
    let expected = match expected {
        Some(digest) => digest,
        None => {
            // A root that the updater never wrote has no digest for its slot. The digest of the program that is
            // there is remembered, and every start after this one is checked against it.
            let resolved = store.resolve_executable(slot, exe_rel_path.as_deref())?;
            let digest = digest_of_file(&resolved)?;
            store.remember_active_digest(&mut state, digest)?;
            digest
        }
    };
    let executable = store.verify_executable_at(slot, exe_rel_path.as_deref(), &expected)?;
    // A digest only says that the program did not change since it was recorded, and the first start of a root
    // records whatever is there. On Windows a launcher that carries a signature therefore also asks that the
    // program be signed by the same publisher as itself.
    sys::check_signed_like_launcher(launcher, &executable)?;

    // The program is started in the folder of its executable (the slot root or nested app folder), with the
    // launcher as its anchor.
    let environment = child_environment(launcher, root, slot);
    let slot_dir = store.slot_dir(slot);
    let working_dir = executable.parent().unwrap_or(&slot_dir);
    let code = sys::run(&executable, arguments, working_dir, &environment)?;

    // A program that ended well proved that its slot is good: reload the state first so a newer update staged
    // while this process ran is never overwritten with stale boot-time state.
    let healthy = code == 0;
    if healthy {
        let mut current = store.load()?;
        if current
            .pending
            .as_ref()
            .is_some_and(|pending| pending.slot == slot && pending.version == version)
        {
            let _ = store.mark_healthy(&mut current);
        }
    }

    Ok(Launch {
        slot,
        version,
        exe_path: executable,
        healthy,
        code,
    })
}

/// The environment of the program of the slot.
///
/// The launcher tells the program where it came from, so that everything in ShareX that has to point at a
/// stable path points at the launcher and not at the copy in the slot. The PATH of the program does not hold
/// the folder of the slots: a program in the PATH of the updater folder is a program nobody checked.
fn child_environment(launcher: &Path, root: &Path, slot: Slot) -> Vec<(String, String)> {
    let mut environment = vec![
        (LAUNCHER_PATH_ENV.to_string(), launcher.to_string_lossy().into_owned()),
        (SLOT_ROOT_ENV.to_string(), root.to_string_lossy().into_owned()),
        (ACTIVE_SLOT_ENV.to_string(), slot.directory().to_string()),
    ];
    if let Some(path) = std::env::var_os("PATH")
        && let Some(path) = path_without_the_slots(root, &path)
    {
        environment.push(("PATH".to_string(), path));
    }
    environment
}

/// The PATH of the program, without the folders of the slots.
fn path_without_the_slots(root: &Path, path: &std::ffi::OsStr) -> Option<String> {
    let entries: Vec<PathBuf> = std::env::split_paths(path).collect();
    let kept: Vec<PathBuf> = entries
        .iter()
        .filter(|entry| !entry.starts_with(root))
        .cloned()
        .collect();
    if kept.len() == entries.len() {
        return None;
    }
    Some(std::env::join_paths(kept).ok()?.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The environment of the process is changed by one test only, and the tests of the crate run in threads.
    /// The lock keeps the other tests from reading the environment at the same time.
    static ENVIRONMENT: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn the_environment_names_the_root_of_the_slots() {
        let _guard = ENVIRONMENT.lock().unwrap_or_else(|error| error.into_inner());
        let launcher = Path::new("/opt/sharex/sharex-launcher");

        unsafe {
            std::env::set_var(SLOT_ROOT_ENV, "/tmp/sharex-slots");
        }
        // Only a debug build reads the environment; a release build keeps the slots where it puts them.
        if cfg!(debug_assertions) {
            assert_eq!(slot_root(launcher), PathBuf::from("/tmp/sharex-slots"));
        } else {
            assert_eq!(slot_root(launcher), PathBuf::from("/opt/sharex"));
        }

        unsafe {
            std::env::remove_var(SLOT_ROOT_ENV);
        }
        // Without the environment the slots are next to the launcher.
        assert_eq!(slot_root(launcher), PathBuf::from("/opt/sharex"));
    }

    #[test]
    fn the_folders_of_the_slots_are_not_in_the_path_of_the_child() {
        let root = Path::new("/home/user/.local/share/sharex/updater");
        let path = std::env::join_paths([
            "/usr/bin",
            "/home/user/.local/share/sharex/updater/slot_a",
            "/bin",
        ])
        .expect("the PATH is made");

        let kept = path_without_the_slots(root, path.as_os_str()).expect("the PATH is changed");
        assert!(!kept.contains("slot_a"), "{kept}");
        assert!(kept.contains("/usr/bin"), "{kept}");
        assert!(kept.contains("/bin"), "{kept}");

        // A PATH without the folders of the slots is left as it is.
        let path = std::env::join_paths(["/usr/bin", "/bin"]).expect("the PATH is made");
        assert_eq!(path_without_the_slots(root, path.as_os_str()), None);
    }
}
