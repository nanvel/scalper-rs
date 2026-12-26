//! The macOS app menu's Quit item (Cmd + Q).

use std::ffi::{CStr, c_char, c_void};

type Id = *mut c_void;
type Sel = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
}

fn sel(name: &CStr) -> Sel {
    unsafe { sel_registerName(name.as_ptr()) }
}

/// Makes the Quit item close `window` like its close button does, so the main loop ends
/// and the app shuts down normally. minifb binds the item to `terminate:`, which kills the
/// process on the spot and skips the shutdown (cleanup, pending orders).
///
/// `window` must be the live `NSWindow` from `Window::get_window_handle`, and this must run
/// on the main thread.
pub unsafe fn quit_closes_window(window: *mut c_void) {
    // `objc_msgSend` has to be called with the exact signature of the method it sends.
    let send = objc_msgSend as *const ();
    unsafe {
        let get: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(send);
        let item_at: extern "C" fn(Id, Sel, isize) -> Id = std::mem::transmute(send);
        let index_of: extern "C" fn(Id, Sel, Id, Sel) -> isize = std::mem::transmute(send);
        let set: extern "C" fn(Id, Sel, *const c_void) = std::mem::transmute(send);

        // Messages to nil return nil, so a missing menu ends up at the null check below.
        let app = get(
            objc_getClass(c"NSApplication".as_ptr()),
            sel(c"sharedApplication"),
        );
        let bar = get(app, sel(c"mainMenu"));
        if bar.is_null() || get(bar, sel(c"numberOfItems")).is_null() {
            return;
        }
        let menu = get(item_at(bar, sel(c"itemAtIndex:"), 0), sel(c"submenu"));
        if menu.is_null() {
            return;
        }
        let index = index_of(
            menu,
            sel(c"indexOfItemWithTarget:andAction:"),
            std::ptr::null_mut(),
            sel(c"terminate:"),
        );
        if index < 0 {
            return;
        }
        let quit = item_at(menu, sel(c"itemAtIndex:"), index);
        set(quit, sel(c"setTarget:"), window);
        set(quit, sel(c"setAction:"), sel(c"performClose:"));
    }
}
