//! Linux tray backend speaking the StatusNotifierItem D-Bus protocol
//! directly, via `ksni`.
//!
//! Why not Tauri's tray: on Linux it goes through libappindicator, which
//! hands clicks to the panel and never reports them back, so a left click
//! can only ever open the menu. StatusNotifierItem has an `Activate` method
//! the panel calls on a left click (and an `ItemIsMenu` property to ask it
//! to open the menu instead), which is what the per-app "click opens the
//! app" setting needs.
//!
//! Hosts known to implement it: KDE Plasma, GNOME with the AppIndicator
//! extension, XFCE (status notifier plugin), Cinnamon, MATE, LXQt, Budgie,
//! waybar/swaybar and similar. When none is running (`ksni` reports no
//! StatusNotifierWatcher, or no host behind it), that icon falls back to the
//! wrapped backend, i.e. Tauri's libappindicator tray (and through it to
//! XEmbed where libappindicator supports that).
//!
//! All D-Bus work happens in one async task on Tauri's tokio runtime, fed by
//! a channel: the `TrayBackend` methods only queue a command, so they never
//! block the caller, and show/hide requests are applied strictly in order.

use crate::models::TrayClickAction;
use crate::tray::{TrayAction, TrayBackend, TraySpec, MENU_CLOSE_LABEL, MENU_SHOW_LABEL};
use ksni::TrayMethods;
use std::collections::HashMap;
use tauri::AppHandle;
use tokio::sync::mpsc;

enum Command {
    Show(TraySpec),
    Hide(String),
    Refresh(TraySpec),
}

pub struct SniTray {
    tx: mpsc::UnboundedSender<Command>,
}

impl SniTray {
    /// `fallback` draws the icons this backend can't (no StatusNotifierItem
    /// host in the session).
    pub fn new(app: AppHandle, fallback: Box<dyn TrayBackend>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tauri::async_runtime::spawn(run(app, fallback, rx));
        SniTray { tx }
    }
}

impl TrayBackend for SniTray {
    fn show(&self, _app: &AppHandle, spec: TraySpec) {
        let _ = self.tx.send(Command::Show(spec));
    }

    fn hide(&self, _app: &AppHandle, app_id: &str) {
        let _ = self.tx.send(Command::Hide(app_id.to_string()));
    }

    fn refresh(&self, _app: &AppHandle, spec: TraySpec) {
        let _ = self.tx.send(Command::Refresh(spec));
    }
}

/// Who is drawing a given app's icon.
enum Entry {
    Sni(SniHandle),
    Fallback,
}

async fn run(app: AppHandle, fallback: Box<dyn TrayBackend>, mut rx: mpsc::UnboundedReceiver<Command>) {
    let mut entries: HashMap<String, Entry> = HashMap::new();

    while let Some(command) = rx.recv().await {
        match command {
            Command::Show(spec) => match entries.remove(&spec.app_id) {
                Some(Entry::Sni(handle)) => {
                    let handle = handle.apply(&app, spec.clone()).await;
                    entries.insert(spec.app_id, Entry::Sni(handle));
                }
                Some(Entry::Fallback) => {
                    fallback.show(&app, spec.clone());
                    entries.insert(spec.app_id, Entry::Fallback);
                }
                None => {
                    let app_id = spec.app_id.clone();
                    match SniHandle::spawn(&app, spec.clone()).await {
                        Ok(handle) => {
                            entries.insert(app_id, Entry::Sni(handle));
                        }
                        Err(e) => {
                            eprintln!("[tray] StatusNotifierItem unavailable ({e}), falling back to libappindicator");
                            fallback.show(&app, spec);
                            entries.insert(app_id, Entry::Fallback);
                        }
                    }
                }
            },
            Command::Hide(app_id) => match entries.remove(&app_id) {
                Some(Entry::Sni(handle)) => handle.shutdown().await,
                Some(Entry::Fallback) => fallback.hide(&app, &app_id),
                None => {}
            },
            Command::Refresh(spec) => match entries.remove(&spec.app_id) {
                Some(Entry::Sni(handle)) => {
                    let handle = handle.apply(&app, spec.clone()).await;
                    entries.insert(spec.app_id, Entry::Sni(handle));
                }
                Some(Entry::Fallback) => {
                    fallback.refresh(&app, spec.clone());
                    entries.insert(spec.app_id, Entry::Fallback);
                }
                None => {}
            },
        }
    }
}

/// A running StatusNotifierItem. `MENU_ON_ACTIVATE` (what `ItemIsMenu` is
/// derived from) is a compile-time constant in `ksni` and hosts only read it
/// when the item registers, so each click action is its own item type and a
/// change of action re-registers the item.
enum SniHandle {
    Open(ksni::Handle<SniItem<false>>),
    Menu(ksni::Handle<SniItem<true>>),
}

impl SniHandle {
    async fn spawn(app: &AppHandle, spec: TraySpec) -> Result<Self, ksni::Error> {
        Ok(match spec.click_action {
            TrayClickAction::Open => SniHandle::Open(SniItem::<false>::new(app, spec).spawn().await?),
            TrayClickAction::Menu => SniHandle::Menu(SniItem::<true>::new(app, spec).spawn().await?),
        })
    }

    fn click_action(&self) -> TrayClickAction {
        match self {
            SniHandle::Open(_) => TrayClickAction::Open,
            SniHandle::Menu(_) => TrayClickAction::Menu,
        }
    }

    /// Updates the running item to `spec`, re-registering it if the click
    /// action changed. Returns the handle now in use; if re-registering
    /// fails the old item is kept, with just its contents updated.
    async fn apply(self, app: &AppHandle, spec: TraySpec) -> Self {
        if self.click_action() != spec.click_action {
            match SniHandle::spawn(app, spec.clone()).await {
                Ok(new) => {
                    self.shutdown().await;
                    return new;
                }
                Err(e) => eprintln!("[tray] could not re-register tray icon: {e}"),
            }
        }
        match &self {
            SniHandle::Open(h) => {
                h.update(|item| item.set(&spec)).await;
            }
            SniHandle::Menu(h) => {
                h.update(|item| item.set(&spec)).await;
            }
        }
        self
    }

    async fn shutdown(self) {
        match self {
            SniHandle::Open(h) => h.shutdown().await,
            SniHandle::Menu(h) => h.shutdown().await,
        }
    }
}

struct SniItem<const MENU_ON_ACTIVATE: bool> {
    app: AppHandle,
    app_id: String,
    name: String,
    icon: Vec<ksni::Icon>,
}

impl<const M: bool> SniItem<M> {
    fn new(app: &AppHandle, spec: TraySpec) -> Self {
        let mut item = SniItem {
            app: app.clone(),
            app_id: spec.app_id.clone(),
            name: String::new(),
            icon: Vec::new(),
        };
        item.set(&spec);
        item
    }

    fn set(&mut self, spec: &TraySpec) {
        self.name = spec.name.clone();
        self.icon = spec.icon.as_ref().map(to_sni_icon).into_iter().collect();
    }
}

/// Tauri images are RGBA; StatusNotifierItem pixmaps are ARGB32 in network
/// byte order.
fn to_sni_icon(image: &tauri::image::Image<'_>) -> ksni::Icon {
    let data = image
        .rgba()
        .chunks_exact(4)
        .flat_map(|p| [p[3], p[0], p[1], p[2]])
        .collect();
    ksni::Icon {
        width: image.width() as i32,
        height: image.height() as i32,
        data,
    }
}

impl<const M: bool> ksni::Tray for SniItem<M> {
    const MENU_ON_ACTIVATE: bool = M;

    fn id(&self) -> String {
        // Per app, and stable across sessions: hosts like Plasma remember
        // per-id settings (e.g. "always show this icon").
        format!("silos-{}", self.app_id)
    }

    fn title(&self) -> String {
        self.name.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.name.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        crate::tray::dispatch(&self.app, &self.app_id, TrayAction::Activate);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: MENU_SHOW_LABEL.into(),
                activate: Box::new(|item: &mut Self| crate::tray::dispatch(&item.app, &item.app_id, TrayAction::Show)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: MENU_CLOSE_LABEL.into(),
                activate: Box::new(|item: &mut Self| crate::tray::dispatch(&item.app, &item.app_id, TrayAction::Close)),
                ..Default::default()
            }
            .into(),
        ]
    }
}
