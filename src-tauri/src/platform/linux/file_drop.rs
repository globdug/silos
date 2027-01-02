//! Files dropped from the desktop onto a page. WebKitGTK delivers that drop
//! empty (webkit bug 323277), so `file_drop.js` asks for the files through a
//! file field and this side, which does see the paths, picks them.

use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use webkit2gtk::{FileChooserRequestExt, UserContentManagerExt, WebViewExt};

/// The page half, to be added as an initialization script.
pub const SCRIPT: &str = include_str!("file_drop.js");

const HANDLER: &str = "silosFileDrop";

#[derive(Default)]
struct Drag {
    /// Local files being dragged over the page.
    paths: Vec<PathBuf>,
    /// They were let go on the page, not just carried across it.
    released: bool,
    /// What a file chooser opening right now gets, without showing up.
    picking: Option<(Instant, Vec<PathBuf>)>,
}

pub fn setup(webview: &tauri::webview::Webview) {
    let _ = webview.with_webview(|platform| attach(&platform.inner()));
}

fn attach(view: &webkit2gtk::WebView) {
    let Some(content) = view.user_content_manager() else { return };
    let drag = Rc::new(RefCell::new(Drag::default()));

    // All three return without claiming the event: WebKit still handles it.
    let state = drag.clone();
    view.connect_drag_data_received(move |_, _, _, _, data, _, _| {
        let uris = data.uris();
        if !uris.is_empty() {
            state.borrow_mut().paths = local_files(uris.iter().map(|uri| uri.as_str()));
        }
    });
    let state = drag.clone();
    view.connect_drag_motion(move |_, _, _, _, _| {
        state.borrow_mut().released = false;
        false
    });
    let state = drag.clone();
    view.connect_drag_drop(move |_, _, _, _, _| {
        state.borrow_mut().released = true;
        false
    });

    content.register_script_message_handler(HANDLER);
    let state = drag.clone();
    let weak_view = view.downgrade();
    content.connect_script_message_received(Some(HANDLER), move |_, _| {
        {
            // The page can post this whenever it likes: only a real drop,
            // and only once, hands anything over.
            let mut drag = state.borrow_mut();
            if !std::mem::take(&mut drag.released) || drag.paths.is_empty() {
                return;
            }
            drag.picking = Some((Instant::now(), std::mem::take(&mut drag.paths)));
        }
        if let Some(view) = weak_view.upgrade() {
            // Runs as a user gesture, which opening a file chooser requires.
            view.evaluate_javascript(
                "window.__silosPickDroppedFiles && window.__silosPickDroppedFiles()",
                None,
                None,
                None::<&gio::Cancellable>,
                |_| {},
            );
        }
    });

    view.connect_run_file_chooser(move |_, request| {
        let Some((since, files)) = drag.borrow_mut().picking.take() else { return false };
        if since.elapsed() > Duration::from_secs(2) {
            return false;
        }
        let files: Vec<&str> = files.iter().filter_map(|path| path.to_str()).collect();
        request.select_files(&files);
        true
    });
}

/// The files among dragged URIs. Links aren't any, and a folder can't be
/// handed to a page this way.
fn local_files<'a>(uris: impl Iterator<Item = &'a str>) -> Vec<PathBuf> {
    uris.filter_map(|uri| glib::filename_from_uri(uri).ok())
        .filter(|(_, host)| host.is_none())
        .map(|(path, _)| path)
        .filter(|path| path.is_file())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_existing_local_files() {
        let dir = std::env::temp_dir().join(format!("silos-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("foto è qui.txt");
        std::fs::write(&file, "x").unwrap();
        let uri = |path: &std::path::Path| url::Url::from_file_path(path).unwrap().to_string();

        let uris = [uri(&file), uri(&dir), uri(&dir.join("missing")), "https://example.com/a".to_string()];
        assert_eq!(local_files(uris.iter().map(String::as_str)), vec![file]);

        std::fs::remove_dir_all(dir).unwrap();
    }
}
