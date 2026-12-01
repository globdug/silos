//! Gives each webapp window its own taskbar identity on Linux/Wayland — the
//! counterpart of `platform::windows::winid` (AppUserModelID).
//!
//! Wayland compositors (KWin, Mutter, …) group windows and pick their
//! taskbar icon by the `xdg_toplevel` app_id, matched against the basename
//! of an installed `.desktop` file. GTK sets that app_id once per process
//! (from the program name), so without this every Silos window would share
//! the dashboard's "silos" identity: one grouped taskbar entry, Silos' icon.
//! GTK ≥ 3.24 exposes `gdk_wayland_window_set_application_id` to override it
//! per window; we point it at the `silos-<app_id>.desktop` launcher written
//! by `platform::linux::shortcuts`, whose `Icon=` is the webapp's own icon.
//!
//! GTK re-creates the `xdg_toplevel` every time a window is shown, with the
//! process default app_id (`g_get_prgname()`), and the override can only be
//! applied once it exists. That's too late for Plasma's task manager: a
//! window that appears as "silos" while the dashboard is open is put in the
//! dashboard's group, and a later app_id change doesn't move it out. So
//! `show_window` swaps the program name for the window's id while GTK
//! creates the toplevel, giving it the right app_id from its first commit.
//! The `map-event` override stays as a safety net for shows that don't go
//! through `show_window`.
//!
//! X11 sessions are not handled (WM_CLASS can't be changed on an already
//! realized GTK window through public API); the window keeps the process
//! identity there.

use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;

#[link(name = "gdk-3")]
extern "C" {
    fn gdk_wayland_window_set_application_id(window: *mut gtk::gdk::ffi::GdkWindow, application_id: *const std::os::raw::c_char);
}

fn apply(gdk_window: &gtk::gdk::Window, app_id: &std::ffi::CStr) {
    // The symbol casts its argument to GdkWaylandWindow unchecked, so make
    // sure this really is a Wayland window before handing it over.
    if gdk_window.type_().name() != "GdkWaylandWindow" {
        return;
    }
    unsafe { gdk_wayland_window_set_application_id(gdk_window.to_glib_none().0, app_id.as_ptr()) };
}

/// Sets `desktop_id` (a `.desktop` basename without extension) as the
/// window's Wayland app_id, now and every time the window is shown again.
pub fn set_window_app_id(window: &tauri::Window, desktop_id: &str) {
    let Ok(app_id) = std::ffi::CString::new(desktop_id) else { return };
    let window = window.clone();
    let _ = window.clone().run_on_main_thread(move || {
        let Ok(gtk_window) = window.gtk_window() else { return };
        let for_map = app_id.clone();
        gtk_window.connect_map_event(move |widget, _| {
            if let Some(gdk_window) = widget.window() {
                apply(&gdk_window, &for_map);
            }
            gtk::glib::Propagation::Proceed
        });
        if gtk_window.is_mapped() {
            if let Some(gdk_window) = gtk_window.window() {
                apply(&gdk_window, &app_id);
            }
        }
    });
}

/// Shows and focuses the window with `desktop_id` as its Wayland app_id from
/// the start (see the module docs). Done in one main-thread closure, with
/// GTK calls rather than Tauri's `show()`/`set_focus()`, which tao queues
/// and runs later: the program name has to be swapped exactly around the
/// moment GTK maps the window. Once mapped, tao sees it as visible like any
/// other shown window.
pub fn show_window(window: &tauri::Window, desktop_id: &str) -> tauri::Result<()> {
    let desktop_id = desktop_id.to_string();
    let target = window.clone();
    window.run_on_main_thread(move || {
        let Ok(gtk_window) = target.gtk_window() else { return };
        if !gtk_window.is_visible() {
            let original = gtk::glib::prgname();
            gtk::glib::set_prgname(Some(&desktop_id));
            gtk_window.show_all();
            gtk::glib::set_prgname(original.as_deref());
        }
        gtk_window.present();
    })
}
