//! Windows: put the console window back where it was, or centre it.
//!
//! A console program does not own its window: `conhost.exe` creates it, and
//! every launch starts wherever the console host decides. Saving the top-left
//! corner in the config file and moving the window there on the next run keeps
//! the player where the listener left it. With nothing saved, or with a saved
//! spot that no longer lands on a monitor (unplugged screen, resolution
//! change), the window is centred on its monitor instead.
//!
//! Only the corner is remembered, never the size: resizing the terminal is how
//! the listener chooses how much of the layout to see, and the console host
//! already remembers that itself.
//!
//! Both ends are a handful of Win32 calls on the main thread, once at startup
//! and once at exit, and the corner rides along in the config write that already
//! happens at exit, so nothing here touches the audio thread or the event loop.
//!
//! Windows Terminal owns the real window and only hands the process a hidden
//! console host window, so these calls do nothing there. They do nothing on the
//! other platforms either.

use serde::{Deserialize, Serialize};

/// Top-left corner of the console window, in screen coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowPosition {
    pub x: i32,
    pub y: i32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(windows)]
#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    flags: u32,
}

#[cfg(windows)]
const MONITOR_DEFAULTTONULL: u32 = 0;
#[cfg(windows)]
const MONITOR_DEFAULTTONEAREST: u32 = 2;
#[cfg(windows)]
const SWP_NOSIZE: u32 = 0x0001;
#[cfg(windows)]
const SWP_NOZORDER: u32 = 0x0004;
#[cfg(windows)]
const SWP_NOACTIVATE: u32 = 0x0010;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetConsoleWindow() -> isize;
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn IsWindowVisible(window: isize) -> i32;
    fn IsIconic(window: isize) -> i32;
    fn IsZoomed(window: isize) -> i32;
    fn GetWindowRect(window: isize, rect: *mut Rect) -> i32;
    fn SetWindowPos(
        window: isize,
        after: isize,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn MonitorFromRect(rect: *const Rect, flags: u32) -> isize;
    fn MonitorFromWindow(window: isize, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
}

/// Moves the console window to `position`, or centres it when there is none.
#[cfg(windows)]
pub fn place(position: Option<WindowPosition>) {
    // SAFETY: the calls only take integers or pointers to structs that outlive
    // them, and the console window belongs to this process.
    unsafe {
        let Some(window) = console_window() else {
            return;
        };
        // A maximised window already fills the work area; moving its corner
        // would only restore it to the size it had before being maximised.
        if IsZoomed(window) != 0 {
            return;
        }
        let Some(current) = window_rect(window) else {
            return;
        };
        let (x, y) = match position.filter(|saved| reachable(*saved, &current)) {
            Some(saved) => (saved.x, saved.y),
            None => match centred(window, &current) {
                Some(corner) => corner,
                None => return,
            },
        };
        SetWindowPos(
            window,
            0,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Where the console window sits now, or `None` when it cannot be asked.
#[cfg(windows)]
pub fn position() -> Option<WindowPosition> {
    // SAFETY: as in `place`; the rectangle is a plain struct written by the
    // call and read here.
    unsafe {
        let window = console_window()?;
        // A minimised window reports `-32000,-32000`, and a maximised one
        // reports the work area: neither is a corner worth saving, so keep the
        // last remembered one.
        if IsIconic(window) != 0 || IsZoomed(window) != 0 {
            return None;
        }
        let rect = window_rect(window)?;
        Some(WindowPosition {
            x: rect.left,
            y: rect.top,
        })
    }
}

/// Nothing to move off Windows, where terminals own their window.
#[cfg(not(windows))]
pub fn place(_position: Option<WindowPosition>) {}

/// Nothing to remember off Windows, where terminals own their window.
#[cfg(not(windows))]
pub fn position() -> Option<WindowPosition> {
    None
}

#[cfg(windows)]
unsafe fn console_window() -> Option<isize> {
    // SAFETY: the calls only ask the kernel about this process's console.
    unsafe {
        let window = GetConsoleWindow();
        // Windows Terminal draws the window itself and gives the process a
        // hidden console host window: moving that would change nothing on
        // screen.
        if window == 0 || IsWindowVisible(window) == 0 {
            return None;
        }
        Some(window)
    }
}

#[cfg(windows)]
unsafe fn window_rect(window: isize) -> Option<Rect> {
    let mut rect = Rect::default();
    // SAFETY: `window` is a live console window and `rect` is writable.
    unsafe { (GetWindowRect(window, &mut rect) != 0).then_some(rect) }
}

/// Whether a window of the current size at `saved` still lands on a monitor.
#[cfg(windows)]
unsafe fn reachable(saved: WindowPosition, current: &Rect) -> bool {
    let rect = Rect {
        left: saved.x,
        top: saved.y,
        right: saved.x + (current.right - current.left),
        bottom: saved.y + (current.bottom - current.top),
    };
    // SAFETY: the call only reads the rectangle it is given.
    unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) != 0 }
}

/// Centres the window, at its current size, on the monitor it is on.
#[cfg(windows)]
unsafe fn centred(window: isize, current: &Rect) -> Option<(i32, i32)> {
    // SAFETY: `window` is a live console window and `info` is sized as the
    // call expects (`cb_size`).
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if monitor == 0 {
            return None;
        }
        let mut info = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: Rect::default(),
            rc_work: Rect::default(),
            flags: 0,
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let work = info.rc_work;
        Some(centred_in(
            (work.left, work.top, work.right, work.bottom),
            current.right - current.left,
            current.bottom - current.top,
        ))
    }
}

/// Top-left corner that centres a `width` x `height` window in an area given as
/// `(left, top, right, bottom)`. A window larger than the area starts at its
/// top-left corner rather than above or beyond it.
///
/// Compiled off Windows for the tests only: `centred` is the sole caller, and it
/// is Win32 code, so the function would otherwise be dead there.
#[cfg(any(windows, test))]
fn centred_in(area: (i32, i32, i32, i32), width: i32, height: i32) -> (i32, i32) {
    let (left, top, right, bottom) = area;
    (
        (left + (right - left - width) / 2).max(left),
        (top + (bottom - top - height) / 2).max(top),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centring_uses_the_free_area() {
        // A 1920x1040 work area (taskbar excluded) and an 800x600 window.
        assert_eq!(centred_in((0, 0, 1920, 1040), 800, 600), (560, 220));
        // A second monitor to the right, and one to the left of the primary.
        assert_eq!(centred_in((1920, 0, 3840, 1040), 800, 600), (2480, 220));
        assert_eq!(centred_in((-1920, 0, 0, 1040), 800, 600), (-1360, 220));
    }

    #[test]
    fn a_window_larger_than_the_area_keeps_its_title_bar_visible() {
        assert_eq!(centred_in((0, 0, 1000, 800), 1200, 1200), (0, 0));
        assert_eq!(centred_in((1920, 0, 3840, 1040), 2000, 1200), (1920, 0));
    }
}
