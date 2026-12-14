//! Dragging files out of a window on X11 and Wayland, through ShareX's copy of GPUI's Linux platform
//! (`gpui_linux::file_drag`, #422). The files go as `text/uri-list` only, as Avalonia's `X11DragSource` offers them,
//! with the copy action (copy or move for the toast). There is no drag image: the C# app sets none.
//!
//! - X11: an XDND source on GPUI's connection. It rides the press that started the drag, so the window sees no pointer
//!   events until the drop; Control, Shift and Alt ask for copy, move and link within the allowed actions, and Escape
//!   does not cancel (Avalonia's doesn't either).
//! - Wayland: a `wl_data_source` with the allowed actions; the compositor picks the action.
//!
//! The platform reports the end inside its event dispatch, where the app may be in use, so `on_end` runs from a task.

use super::linux_drop::drop_window;
use crate::file_drag::Effects;
use gpui::{App, Window, WindowId};
use gpui_platform_linux::file_drag::{self, DragActions};
use std::cell::Cell;
use std::path::PathBuf;

thread_local! {
    /// The window a drag is coming from, until it is over.
    static SOURCE: Cell<Option<WindowId>> = const { Cell::new(None) };
}

pub fn file_drag_source() -> Option<WindowId> {
    SOURCE.get()
}

fn drag_actions(effects: Effects) -> DragActions {
    match effects {
        Effects::Copy => DragActions::Copy,
        Effects::CopyOrMove => DragActions::CopyOrMove,
    }
}

/// Starts dragging `files` out of `window`. Must run from the pointer move that passed the threshold, with the left
/// button down. One drag runs at a time: returns false when one is still running or the system refused it, and then
/// `on_end` is not called.
pub fn start_file_drag(window: &Window, cx: &mut App, files: Vec<PathBuf>, effects: Effects, on_end: Box<dyn FnOnce(&mut App)>) -> bool {
    let Some(target) = drop_window(window) else { return false };
    if SOURCE.get().is_some() {
        return false;
    }
    let count = files.len();
    let (done, ended) = futures_channel::oneshot::channel::<bool>();
    if !file_drag::start(target, files, drag_actions(effects), move |taken| {
        let _ = done.send(taken);
    }) {
        log::debug!("cannot drag {count} file(s) out: the system refused the drag");
        return false;
    }
    SOURCE.set(Some(window.window_handle().window_id()));
    cx.spawn(async move |cx| {
        // A platform that went away without an answer ends the drag too.
        let taken = ended.await.unwrap_or(false);
        log::debug!("file drag over: {}", if taken { "dropped" } else { "not taken" });
        SOURCE.set(None);
        cx.update(on_end);
    })
    .detach();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_map_to_the_same_actions() {
        assert_eq!(drag_actions(Effects::Copy), DragActions::Copy);
        assert_eq!(drag_actions(Effects::CopyOrMove), DragActions::CopyOrMove);
    }
}
