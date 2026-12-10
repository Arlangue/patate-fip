//! Windows: give the console window the executable's own icon.
//!
//! Task Manager, the taskbar and Alt-Tab show the icon of the process's main
//! window. A console program has no window of its own: `conhost.exe` creates it
//! and starts it with the generic console icon, so the sweet potato that
//! `build.rs` embeds in the `.exe` never reaches them. Asking the console window
//! for the embedded icon (resource id `1`, the id `winresource::set_icon` uses)
//! fixes that.
//!
//! Windows Terminal is different: it owns the window and draws every tab with
//! its own profile icon, which a console program cannot change.

/// Give the current console window the icon embedded in the executable.
///
/// Does nothing where it does not apply: on other platforms, when no console is
/// attached (Windows Terminal, a service, redirected output), or when the
/// resource is missing because the build had no resource compiler.
pub fn apply() {
    #[cfg(windows)]
    apply_windows();
}

#[cfg(windows)]
fn apply_windows() {
    // Handles are declared as `isize` to keep the casts in one place.
    use std::ptr;

    /// Resource id `winresource::set_icon` gives the application icon.
    const APPLICATION_ICON: isize = 1;

    const IMAGE_ICON: u32 = 1;
    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SM_CXICON: i32 = 11;
    const SM_CYICON: i32 = 12;
    const SM_CXSMICON: i32 = 49;
    const SM_CYSMICON: i32 = 50;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleWindow() -> isize;
        fn GetModuleHandleW(module_name: *const u16) -> isize;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn LoadImageW(
            instance: isize,
            name: isize,
            kind: u32,
            width: i32,
            height: i32,
            flags: u32,
        ) -> isize;
        fn SendMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
        fn GetSystemMetrics(index: i32) -> i32;
    }

    unsafe {
        let window = GetConsoleWindow();
        if window == 0 {
            return;
        }
        let module = GetModuleHandleW(ptr::null());
        if module == 0 {
            return;
        }

        // The window owns the icons from now on, so the handles must stay valid
        // for the rest of the process: two icons are leaked on purpose.
        let big = LoadImageW(
            module,
            APPLICATION_ICON,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
            0,
        );
        let small = LoadImageW(
            module,
            APPLICATION_ICON,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            0,
        );

        for (handle, kind) in [(big, ICON_BIG), (small, ICON_SMALL)] {
            if handle != 0 {
                SendMessageW(window, WM_SETICON, kind, handle);
            }
        }
    }
}
