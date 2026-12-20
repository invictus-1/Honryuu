//! Alt or F10 pressed alone stops nothing. The same file is in every 生活 Suite setup that is built with Tauri.

use std::ffi::c_void;

type SubclassProc = unsafe extern "system" fn(*mut c_void, u32, usize, isize, usize, usize) -> isize;
#[link(name = "comctl32")]
extern "system" {
    fn SetWindowSubclass(hwnd: *mut c_void, proc: SubclassProc, id: usize, data: usize) -> i32;
    fn DefSubclassProc(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
}

/// Alt or F10 alone would open a menu nobody sees: the page then waits for it, and the next key is lost.
/// Alt+Space, which has the space with it, still opens the one to move the window with. Call on the main thread.
pub fn opens_no_menu(window: &tauri::WebviewWindow) {
    unsafe extern "system" fn heard(hwnd: *mut c_void, msg: u32, w: usize, l: isize, _: usize, _: usize) -> isize {
        const WM_SYSCOMMAND: u32 = 0x112;
        const SC_KEYMENU: usize = 0xF100;
        if msg == WM_SYSCOMMAND && w & 0xFFF0 == SC_KEYMENU && l == 0 {
            return 0;
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
    if let Ok(hwnd) = window.hwnd() {
        unsafe { SetWindowSubclass(hwnd.0 as _, heard, 1, 0) };
    }
}
