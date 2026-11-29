//! Absolute positioning for child webviews on Linux.
//!
//! On Windows/macOS `Window::add_child` + `Webview::set_position/set_size`
//! place each child webview at exact coordinates. On Linux tauri-runtime-wry
//! instead packs every child into the window's vertical `GtkBox`
//! (`build_gtk(default_vbox)`), and wry's `set_bounds` is a no-op for a
//! webview inside a `GtkBox` — so all children ignore their bounds and get
//! stacked top to bottom (sidebar above toolbar above page).
//!
//! Fix: right after a child is created, move its WebKitWebView out of that
//! box into a `gtk::Layout` (packed into the same box, filling the window)
//! and from then on position it ourselves with `Layout::move_` +
//! `set_size_request`. `gtk::Layout` rather than `gtk::Fixed` because a
//! Fixed reports its children's extents as its minimum size, which would
//! stop the window from being shrunk; a Layout doesn't. Children stack in
//! insertion order (later on top), same as child HWNDs on Windows.

use gtk::glib::Cast;
use gtk::prelude::*;

const LAYOUT_NAME: &str = "silos-child-layout";

fn to_px(v: f64) -> i32 {
    v.round().max(0.0) as i32
}

/// Size of the area child webviews actually get, in logical px: the
/// window's content box, which excludes the client-side titlebar and
/// shadow margins GTK draws on Wayland (KDE included) — unlike
/// `Window::inner_size`, which counts them and made children overflow the
/// right/bottom edges. None until the window has been allocated (i.e.
/// while it's still hidden before its first show).
pub fn content_size(window: &tauri::Window) -> Option<(f64, f64)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let target = window.clone();
    // Runs inline when already on the main thread, so no deadlock there;
    // the timeout only guards against the event loop being gone.
    window
        .run_on_main_thread(move || {
            let size = target
                .gtk_window()
                .ok()
                .and_then(|w| w.child())
                .map(|content| (content.allocated_width(), content.allocated_height()));
            let _ = tx.send(size);
        })
        .ok()?;
    let (w, h) = rx.recv_timeout(std::time::Duration::from_secs(1)).ok()??;
    (w > 1 && h > 1).then_some((w as f64, h as f64))
}

fn find_or_create_layout(vbox: &gtk::Box, on_area_changed: impl Fn() + 'static) -> gtk::Layout {
    if let Some(existing) = vbox
        .children()
        .into_iter()
        .find(|c| c.widget_name() == LAYOUT_NAME)
        .and_then(|c| c.downcast::<gtk::Layout>().ok())
    {
        return existing;
    }
    let layout = gtk::Layout::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    layout.set_widget_name(LAYOUT_NAME);
    // Re-run the app's layout whenever the real content area changes size:
    // first show (children were laid out while the window was hidden and
    // unallocated), maximize, resize. Deferred to idle since moving
    // children from inside size-allocate would re-enter GTK's layout pass.
    let last = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
    let on_area_changed = std::rc::Rc::new(on_area_changed);
    layout.connect_size_allocate(move |_, alloc| {
        let size = (alloc.width(), alloc.height());
        if last.replace(size) != size {
            let cb = on_area_changed.clone();
            gtk::glib::idle_add_local_once(move || cb());
        }
    });
    vbox.pack_start(&layout, true, true, 0);
    layout.show();
    layout
}

/// Moves a freshly created child webview into the window's absolute-
/// positioning layout at the given logical bounds. Call once, right after
/// `Window::add_child`. `on_area_changed` is hooked up the first time a
/// window's layout is created and should re-apply every child's bounds.
pub fn adopt(webview: &tauri::Webview, x: f64, y: f64, width: f64, height: f64, on_area_changed: impl Fn() + Send + 'static) {
    let _ = webview.with_webview(move |platform| {
        let widget: gtk::Widget = platform.inner().upcast();
        let Some(parent) = widget.parent() else { return };
        if let Ok(layout) = parent.clone().downcast::<gtk::Layout>() {
            layout.move_(&widget, to_px(x), to_px(y));
            widget.set_size_request(to_px(width), to_px(height));
            return;
        }
        let Ok(vbox) = parent.downcast::<gtk::Box>() else { return };
        let layout = find_or_create_layout(&vbox, on_area_changed);
        // `widget` holds its own reference, so removing it from the box
        // doesn't destroy it.
        vbox.remove(&widget);
        widget.set_size_request(to_px(width), to_px(height));
        layout.put(&widget, to_px(x), to_px(y));
    });
}

/// Repositions/resizes a child webview previously passed to [`adopt`].
/// Falls back to tauri's own setters for a webview that isn't in the
/// layout (shouldn't happen, but keeps it from silently doing nothing).
pub fn set_bounds(webview: &tauri::Webview, x: f64, y: f64, width: f64, height: f64) -> tauri::Result<()> {
    let fallback = webview.clone();
    webview.with_webview(move |platform| {
        let widget: gtk::Widget = platform.inner().upcast();
        match widget.parent().and_then(|p| p.downcast::<gtk::Layout>().ok()) {
            Some(layout) => {
                layout.move_(&widget, to_px(x), to_px(y));
                widget.set_size_request(to_px(width), to_px(height));
            }
            None => {
                let _ = fallback.set_position(tauri::LogicalPosition::new(x, y));
                let _ = fallback.set_size(tauri::LogicalSize::new(width, height));
            }
        }
    })
}
