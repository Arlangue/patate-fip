//! Windows: make the console decode the UTF-8 the player writes.
//!
//! Rust writes UTF-8 bytes with `WriteFile`, and a Windows console decodes them
//! with its output code page. On the OEM default (`437`, `850`, `874`, …)
//! accented French and non-Latin titles arrive as mojibake — neither what the
//! providers send nor what Last.fm receives. Switching the console to UTF-8
//! (`65001`) for the run makes it decode the bytes as written; the previous
//! page is restored when the guard drops, so the parent shell keeps its own.
//!
//! The code page only fixes decoding. The window's font still has to carry the
//! glyphs: the legacy console draws "?" for scripts its font lacks (Thai, CJK,
//! …) and no API can conjure one, while Windows Terminal falls back to the
//! installed system fonts and displays them.

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetStdHandle(which: u32) -> isize;
    fn GetConsoleMode(handle: isize, mode: *mut u32) -> i32;
    fn GetConsoleOutputCP() -> u32;
    fn SetConsoleOutputCP(page: u32) -> i32;
}

#[cfg(windows)]
const CP_UTF8: u32 = 65001;

/// Keeps the console on UTF-8 while it lives and restores the earlier page on
/// drop. Holding it from `main` covers every command, `--now` included.
#[cfg(windows)]
#[must_use = "the console stays UTF-8 only while the guard lives"]
pub struct Utf8Console(Option<u32>);

/// Switches the console to UTF-8 for as long as the returned guard lives.
#[cfg(windows)]
pub fn utf8() -> Utf8Console {
    // The standard output handle is `(DWORD) -11`.
    const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;

    // SAFETY: the calls only ask the kernel about the handle and the console
    // attached to this process; no pointers outlive the call.
    unsafe {
        let mut mode = 0;
        // Redirected output (a pipe, a file) has no console page to change.
        if GetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), &mut mode) == 0 {
            return Utf8Console(None);
        }
        let previous = GetConsoleOutputCP();
        if previous == CP_UTF8 || SetConsoleOutputCP(CP_UTF8) == 0 {
            return Utf8Console(None);
        }
        Utf8Console(Some(previous))
    }
}

#[cfg(windows)]
impl Drop for Utf8Console {
    fn drop(&mut self) {
        if let Some(previous) = self.0 {
            // SAFETY: the console is still attached at this point; the call
            // simply sets the page it had before `utf8`.
            unsafe {
                SetConsoleOutputCP(previous);
            }
        }
    }
}

/// No-op off Windows, where terminals already decode UTF-8.
#[cfg(not(windows))]
pub struct Utf8Console;

/// Nothing to do off Windows, where terminals already decode UTF-8.
#[cfg(not(windows))]
pub fn utf8() -> Utf8Console {
    Utf8Console
}
