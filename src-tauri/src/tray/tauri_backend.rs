//! Tray backend built on Tauri's own tray API: Win32 notification icons on
//! Windows, NSStatusItem on macOS, libappindicator on Linux (where it's only
//! the fallback, see `platform::linux::tray_sni`).
//!
//! Menu entries carry ids `tray-show|<app_id>` / `tray-close|<app_id>`;
//! Tauri delivers their clicks to the app-wide menu handler in `lib.rs`,
//! which forwards them to `tray::dispatch`.
//!
//! Limits on Linux: libappindicator never reports clicks, so any click opens
//! the menu whatever the app's click action, and `set_visible(false)` is
//! used instead of removing the icon (see `hide`).

use super::{TrayAction, TrayBackend, TraySpec, MENU_CLOSE_LABEL, MENU_SHOW_LABEL};
use crate::models::TrayClickAction;
use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::AppHandle;

pub struct TauriTray;

fn tray_id(app_id: &str) -> String {
    crate::layout::tray_id_for_app(app_id)
}

impl TrayBackend for TauriTray {
    fn show(&self, app: &AppHandle, spec: TraySpec) {
        if app.tray_by_id(&tray_id(&spec.app_id)).is_some() {
            // On Linux the icon is kept (hidden) rather than removed, see
            // `hide`: bring it back up to date and visible.
            self.refresh(app, spec.clone());
            #[cfg(target_os = "linux")]
            if let Some(tray) = app.tray_by_id(&tray_id(&spec.app_id)) {
                let _ = tray.set_visible(true);
            }
            return;
        }

        let app_id = spec.app_id.clone();
        let Ok(menu) = MenuBuilder::new(app)
            .text(format!("tray-show|{app_id}"), MENU_SHOW_LABEL)
            .text(format!("tray-close|{app_id}"), MENU_CLOSE_LABEL)
            .build()
        else {
            return;
        };

        let mut builder = TrayIconBuilder::with_id(tray_id(&app_id))
            .tooltip(&spec.name)
            .menu(&menu)
            .show_menu_on_left_click(spec.click_action == TrayClickAction::Menu);
        if let Some(icon) = spec.icon {
            builder = builder.icon(icon);
        }

        let click_handle = app.clone();
        builder = builder.on_tray_icon_event(move |_tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                // Read live: with "menu" Tauri already pops the menu up on
                // this same click, so it mustn't also restore the window.
                if super::click_action(&click_handle, &app_id) == TrayClickAction::Open {
                    super::dispatch(&click_handle, &app_id, TrayAction::Activate);
                }
            }
        });

        let _ = builder.build(app);
    }

    /// On Linux the icon is only hidden, not removed: tray-icon's Linux
    /// backend never unregisters a removed icon's D-Bus object (its Drop just
    /// sets the indicator Passive), so a later icon with the same id in this
    /// process fails to register ("An object is already exported…") and the
    /// next backgrounding hides the window with no tray icon to bring it
    /// back. `show` makes the kept icon visible again instead.
    fn hide(&self, app: &AppHandle, app_id: &str) {
        #[cfg(target_os = "linux")]
        if let Some(tray) = app.tray_by_id(&tray_id(app_id)) {
            let _ = tray.set_visible(false);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = app.remove_tray_by_id(&tray_id(app_id));
    }

    fn refresh(&self, app: &AppHandle, spec: TraySpec) {
        let Some(tray) = app.tray_by_id(&tray_id(&spec.app_id)) else { return };
        if let Some(icon) = spec.icon {
            let _ = tray.set_icon(Some(icon));
        }
        let _ = tray.set_tooltip(Some(&spec.name));
        let _ = tray.set_show_menu_on_left_click(spec.click_action == TrayClickAction::Menu);
    }
}
