//! Works around GTK's client-side titlebar buttons (minimize / maximize /
//! close) not reacting to clicks in webapp windows.
//!
//! Inside the titlebar's GdkWindow, the buttons' input windows are siblings
//! of a full-width input-only window belonging to a GtkEventBox (the one
//! handling titlebar drag / double-click). GDK stacks a window on top when
//! it's shown, and webapp windows are built hidden and shown later
//! (`visible(false)` in `commands::open_app`, then tao's `show_all()`): in
//! that order the event box's window ends up above the buttons, swallowing
//! their clicks, while double-click-to-maximize still works. Maximizing
//! "fixed" it because GTK rebuilds the buttons on a maximize-state change
//! (icon swap), putting the new ones on top. Windows built visible (the
//! dashboard) don't hit this.
//!
//! Fix: after every map (first show, and each restore from the tray, which
//! goes through `show_all()` again), raise the GdkWindows owned by GtkButtons
//! in the titlebar above their siblings.

use gtk::glib::translate::{from_glib_none, ToGlibPtr};
use gtk::prelude::*;

/// Widget owning `window`, if any (`gdk_window_get_user_data`).
fn owner(window: &gtk::gdk::Window) -> Option<gtk::Widget> {
    let mut ptr: gtk::glib::ffi::gpointer = std::ptr::null_mut();
    unsafe { gtk::gdk::ffi::gdk_window_get_user_data(window.to_glib_none().0, &mut ptr) };
    if ptr.is_null() {
        return None;
    }
    let obj: gtk::glib::Object = unsafe { from_glib_none(ptr as *mut gtk::glib::gobject_ffi::GObject) };
    obj.downcast::<gtk::Widget>().ok()
}

/// Raises button input windows among the toplevel's children/grandchildren
/// (where the titlebar lives). Doesn't descend further: the page content
/// below is WebKit, with no GtkButtons of its own.
fn raise_titlebar_buttons(toplevel: &gtk::gdk::Window) {
    for child in toplevel.children() {
        for grandchild in child.children() {
            if owner(&grandchild).is_some_and(|w| w.is::<gtk::Button>()) {
                grandchild.raise();
            }
        }
    }
}

pub fn keep_buttons_clickable(window: &tauri::Window) {
    let window = window.clone();
    let _ = window.clone().run_on_main_thread(move || {
        let Ok(gtk_window) = window.gtk_window() else { return };
        gtk_window.connect_map_event(|widget, _| {
            // Deferred: the titlebar's children finish mapping (and
            // restacking) after the toplevel's own map-event.
            let widget = widget.clone();
            gtk::glib::idle_add_local_once(move || {
                if let Some(toplevel) = widget.window() {
                    raise_titlebar_buttons(&toplevel);
                }
            });
            gtk::glib::Propagation::Proceed
        });
    });
}
