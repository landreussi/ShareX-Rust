//! Scrolling capture's input on macOS: what `InputHelpers` and `WindowInfo.Activate` do on Windows, through Quartz
//! events posted to the HID event tap and `NSRunningApplication`. Posting events needs the Accessibility permission
//! (System Settings, Privacy & Security); without it macOS drops them silently. There is no `WM_VSCROLL`, so the
//! scroll message method sends nothing.

use crate::input::Key;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
use objc2_core_graphics::{CGEvent, CGEventTapLocation, CGKeyCode, CGScrollEventUnit};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

/// Whether ShareX has the Accessibility permission, without which macOS drops the events it posts.
pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// The virtual key codes (`kVK_Home`, `kVK_DownArrow`, `kVK_PageDown`).
fn key_code(key: Key) -> CGKeyCode {
    match key {
        Key::Home => 0x73,
        Key::Down => 0x7D,
        Key::PageDown => 0x79,
    }
}

pub fn send_key_press(key: Key) -> bool {
    let code = key_code(key);
    let (Some(down), Some(up)) = (CGEvent::new_keyboard_event(None, code, true), CGEvent::new_keyboard_event(None, code, false)) else {
        return false;
    };
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up));
    true
}

/// The wheel under the pointer: Windows' notch of 120 scrolls three lines by default, so each notch is three lines
/// here (a negative delta scrolls down, as on Windows).
pub fn send_mouse_wheel(delta: i32) -> bool {
    let lines = (delta / 120).saturating_mul(3);
    let lines = if lines == 0 { delta.signum() * 3 } else { lines };
    let Some(event) = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, lines, 0, 0) else {
        return false;
    };
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    true
}

/// Brings the app that owns the window forward with all its windows; a window ID alone can't be raised by another
/// app. `pid` is the window's owner from the window list.
pub fn activate_app(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    if pid <= 0 {
        return false;
    }
    match NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        Some(app) => app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows),
        None => false,
    }
}

/// Return false when the caller should allow time for activation or a window raise to repaint.
pub fn activate_app_for_capture(window: &crate::WindowInfo) -> bool {
    let Ok(pid) = i32::try_from(window.pid) else { return true };
    if pid <= 0 {
        return true;
    }
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else { return true };
    let activating = !app.isActive() && app.activateWithOptions(NSApplicationActivationOptions::empty());
    // An already active app may have another document in front (#1907). Never request new permissions here.
    let raised = trusted() && raise_window(pid, window).unwrap_or(false);
    !activating && !raised
}

/// Match public Accessibility attributes in global points, including on Retina displays.
/// If the app omits them or two documents are indistinguishable, keep app-only activation.
fn raise_window(pid: i32, window: &crate::WindowInfo) -> Option<bool> {
    use objc2_core_foundation::{CFArray, CFGetTypeID, CFRetained, CFString, CFType, CGPoint, CGSize};
    use std::ptr::NonNull;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> *mut CFType;
        fn AXUIElementSetMessagingTimeout(element: &CFType, seconds: f32) -> i32;
        fn AXUIElementCopyAttributeValue(element: &CFType, key: &CFString, out: *mut *mut CFType) -> i32;
        fn AXUIElementPerformAction(element: &CFType, action: &CFString) -> i32;
        fn AXValueGetTypeID() -> usize;
        fn AXValueGetValue(value: &CFType, kind: u32, out: *mut std::ffi::c_void) -> bool;
    }

    fn attribute(element: &CFType, name: &str) -> Option<CFRetained<CFType>> {
        let mut out = std::ptr::null_mut();
        // SAFETY: the element and attribute are live and Copy returns an owned CF object on success.
        unsafe {
            if AXUIElementCopyAttributeValue(element, &CFString::from_str(name), &mut out) != 0 {
                return None;
            }
            Some(CFRetained::from_raw(NonNull::new(out)?))
        }
    }

    let target = crate::sys::macos_windows::list()?.into_iter().find(|row| row.pid == pid && u64::from(row.id) == window.handle)?;
    // SAFETY: Create returns an owned application element. AXWindows contains borrowed AX elements
    // kept alive through the raise by the retained array. AXValue checks the requested type before writing.
    unsafe {
        let app = CFRetained::from_raw(NonNull::new(AXUIElementCreateApplication(pid))?);
        AXUIElementSetMessagingTimeout(&app, 0.25);
        let windows = attribute(&app, "AXWindows")?;
        let windows = windows.downcast_ref::<CFArray>()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        let mut found = None;
        for i in 0..windows.count() {
            if std::time::Instant::now() >= deadline {
                return None;
            }
            let item = windows.value_at_index(i).cast::<CFType>().as_ref()?;
            AXUIElementSetMessagingTimeout(item, 0.25);
            let Some(title) = attribute(item, "AXTitle") else { continue };
            if title.downcast_ref::<CFString>()?.to_string() != window.title {
                continue;
            }
            let pos = attribute(item, "AXPosition")?;
            let size = attribute(item, "AXSize")?;
            let mut origin = CGPoint::default();
            let mut extent = CGSize::default();
            // AXValueType 1 = CGPoint, 2 = CGSize.
            if CFGetTypeID(Some(&pos)) != AXValueGetTypeID()
                || CFGetTypeID(Some(&size)) != AXValueGetTypeID()
                || !AXValueGetValue(&pos, 1, std::ptr::from_mut(&mut origin).cast())
                || !AXValueGetValue(&size, 2, std::ptr::from_mut(&mut extent).cast())
            {
                return None;
            }
            if (origin.x, origin.y, extent.width, extent.height) == (target.x, target.y, target.width, target.height) {
                if found.is_some() {
                    return None;
                }
                found = Some(item);
            }
        }
        Some(AXUIElementPerformAction(found?, &CFString::from_str("AXRaise")) == 0)
    }
}
