//! Tray icons for backgrounded apps ("esegui in background").
//!
//! Every app hidden into the tray gets its own icon: its own image, its name
//! as tooltip, a left click that restores it (or shows the menu, per the
//! app's `tray_click_action`) and a Show/Close menu.
//!
//! How that icon is actually put on screen depends on the platform and, on
//! Linux, on the desktop environment, so the work is split in two:
//!
//! - this facade, the only thing the rest of the crate calls (`show`, `hide`,
//!   `refresh`). It reads the app's current settings from the store into a
//!   [`TraySpec`] and routes user actions back through [`dispatch`];
//! - a [`TrayBackend`] that draws the icon. [`select_backend`] picks one once
//!   at startup:
//!   - [`tauri_backend::TauriTray`]: Tauri's own tray (Win32 on Windows,
//!     NSStatusItem on macOS, libappindicator on Linux). Used everywhere
//!     except Linux, and as the Linux fallback.
//!   - `platform::linux::tray_sni::SniTray`: talks the StatusNotifierItem
//!     D-Bus protocol directly (KDE Plasma, GNOME with the AppIndicator
//!     extension, XFCE, Cinnamon, MATE, LXQt, Budgie, waybar…). Needed
//!     because libappindicator never reports clicks to the app, so a left
//!     click there can only open the menu. Falls back to `TauriTray`, per
//!     icon, when no StatusNotifierItem host is running.
//!
//! Adding support for another environment means writing another
//! `TrayBackend` and choosing it in [`select_backend`]; nothing outside this
//! module needs to change.

pub mod tauri_backend;

use crate::models::TrayClickAction;
use crate::store::Store;
use tauri::image::Image;
use tauri::{AppHandle, Manager};

/// Labels of the tray icon's menu entries, shared by every backend.
pub const MENU_SHOW_LABEL: &str = "Mostra";
pub const MENU_CLOSE_LABEL: &str = "Chiudi";

/// Everything a backend needs to draw one app's tray icon, already resolved
/// from the app's settings.
#[derive(Clone)]
pub struct TraySpec {
    pub app_id: String,
    pub name: String,
    pub icon: Option<Image<'static>>,
    pub click_action: TrayClickAction,
}

/// What the user asked for through a tray icon.
#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    /// Left click on the icon, when the app's click action is "open".
    Activate,
    /// "Mostra" in the menu.
    Show,
    /// "Chiudi" in the menu.
    Close,
}

/// One way of putting tray icons on screen. Implementations are called from
/// any thread and must not block for long: `show`/`hide` run inside window
/// event handlers and Tauri commands.
pub trait TrayBackend: Send + Sync {
    /// Shows the app's icon, creating it if needed.
    fn show(&self, app: &AppHandle, spec: TraySpec);
    /// Takes the app's icon away. No-op if it has none.
    fn hide(&self, app: &AppHandle, app_id: &str);
    /// Updates an icon that's currently shown (image, tooltip, click action)
    /// after the app's settings changed. No-op if it has none.
    fn refresh(&self, app: &AppHandle, spec: TraySpec);
}

/// Managed state holding the backend chosen at startup.
pub struct TrayService(Box<dyn TrayBackend>);

impl TrayService {
    pub fn new(app: &AppHandle) -> Self {
        TrayService(select_backend(app))
    }
}

/// Picks the tray backend for this platform/session.
///
/// On Linux `SILOS_TRAY_BACKEND=appindicator` forces Tauri's
/// libappindicator tray, as an escape hatch for environments where the
/// StatusNotifierItem one misbehaves.
fn select_backend(app: &AppHandle) -> Box<dyn TrayBackend> {
    #[cfg(target_os = "linux")]
    {
        let forced = std::env::var("SILOS_TRAY_BACKEND").unwrap_or_default();
        if forced.eq_ignore_ascii_case("appindicator") {
            return Box::new(tauri_backend::TauriTray);
        }
        Box::new(crate::platform::linux::tray_sni::SniTray::new(
            app.clone(),
            Box::new(tauri_backend::TauriTray),
        ))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        Box::new(tauri_backend::TauriTray)
    }
}

/// Builds the app's tray description from its current settings, or `None`
/// if the app doesn't exist (anymore).
fn spec_for(app: &AppHandle, app_id: &str) -> Option<TraySpec> {
    let (name, icon_path, rounded, padding, background, click_action) = {
        let store = app.state::<Store>();
        let config = store.config.lock().unwrap();
        let a = config.apps.iter().find(|a| a.id == app_id)?;
        (
            a.name.clone(),
            a.icon.clone(),
            a.icon_style.rounded,
            a.icon_style.padding_percent,
            a.icon_background_color.clone(),
            a.tray_click_action,
        )
    };
    Some(TraySpec {
        app_id: app_id.to_string(),
        name,
        icon: crate::commands::resolve_window_icon(icon_path.as_deref(), rounded, background.as_deref(), padding),
        click_action,
    })
}

/// Gives a backgrounded app its tray icon.
pub fn show(app: &AppHandle, app_id: &str) {
    if let Some(spec) = spec_for(app, app_id) {
        app.state::<TrayService>().0.show(app, spec);
    }
}

/// Takes an app's tray icon away once it's no longer in the tray.
pub fn hide(app: &AppHandle, app_id: &str) {
    app.state::<TrayService>().0.hide(app, app_id);
}

/// Brings an app's tray icon (if it has one) in line with its settings
/// after its name, icon or click action changed.
pub fn refresh(app: &AppHandle, app_id: &str) {
    if let Some(spec) = spec_for(app, app_id) {
        app.state::<TrayService>().0.refresh(app, spec);
    }
}

/// The app's current click action, read live so a change applies to icons
/// already on screen.
pub fn click_action(app: &AppHandle, app_id: &str) -> TrayClickAction {
    let store = app.state::<Store>();
    let config = store.config.lock().unwrap();
    config
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .map(|a| a.tray_click_action)
        .unwrap_or_default()
}

/// Carries out a tray action. Backends call this from whatever thread their
/// events arrive on; it hops to the main thread, where Tauri's own tray
/// events are delivered, so every backend behaves the same.
pub fn dispatch(app: &AppHandle, app_id: &str, action: TrayAction) {
    let handle = app.clone();
    let app_id = app_id.to_string();
    let _ = app.run_on_main_thread(move || match action {
        TrayAction::Activate | TrayAction::Show => {
            let _ = crate::commands::show_background_app(handle, app_id);
        }
        TrayAction::Close => crate::commands::close_background_app(&handle, &app_id),
    });
}
