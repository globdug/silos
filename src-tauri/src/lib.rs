mod commands;
mod downloads;
mod layout;
mod models;
mod platform;
mod shortcuts;
mod store;
mod tray;
mod updater;

use layout::{ActiveSubspaces, BackgroundApps, LockedApps, SidebarWidths, TabRegistry};
use store::Store;
use tauri::utils::config::Color;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

const APP_BG: Color = Color(24, 25, 27, 255);

/// A "--open-app <id>" CLI arg (as passed by a per-webapp Start Menu shortcut)
/// opens that app's window directly instead of the dashboard. Used both for
/// the process's own argv and for args forwarded by tauri-plugin-single-instance
/// when a shortcut is clicked while Silos is already running.
fn open_app_arg(args: &[String]) -> Option<String> {
    args.iter()
        .position(|a| a == "--open-app")
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// "(Dev)" suffix so a `tauri dev` window run alongside the built exe (see
/// `tauri.dev.conf.json`, which gives it a separate identifier so the two
/// don't fight over the single-instance lock) is visually distinguishable
/// in the taskbar.
fn dashboard_title() -> &'static str {
    if cfg!(debug_assertions) {
        "Silos (Dev)"
    } else {
        "Silos"
    }
}

pub(crate) fn show_dashboard(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_focus();
        return;
    }
    if let Ok(window) = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title(dashboard_title())
        .inner_size(1000.0, 700.0)
        .background_color(APP_BG)
        .build()
    {
        if let Some(icon) = commands::default_icon_image() {
            let _ = window.set_icon(icon);
        }
        #[cfg(windows)]
        platform::windows::winid::set_window_app_id(window.hwnd(), |f| window.run_on_main_thread(f), "Silos.Dashboard");
    }
}

fn handle_launch_args(app: &AppHandle, args: &[String]) {
    if let Some(app_id) = open_app_arg(args) {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            // Shortcut launches carry no PIN; if the app is protected this
            // errors out, so fall back to the dashboard where it can be
            // opened (and unlocked) through the normal UI flow.
            let result = commands::open_app(
                handle.clone(),
                handle.state(),
                handle.state(),
                handle.state(),
                app_id,
                None,
            )
            .await;
            if result.is_err() {
                show_dashboard(&handle);
            }
        });
    } else {
        show_dashboard(app);
    }
}

/// Value following `flag` in `args`, e.g. `--reopen a,b`.
fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

/// First thing a freshly-updated exe does (before the single-instance plugin
/// gets a say): wait for the old process to be gone — otherwise it would
/// still hold the single-instance lock, forward our launch to itself and
/// leave us exiting — then remove the exe it was renamed to.
fn finish_update_handover(args: &[String]) {
    let Some(old_pid) = arg_value(args, "--updated-from").and_then(|p| p.parse::<u32>().ok()) else {
        return;
    };

    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, old_pid) {
            WaitForSingleObject(handle, 10_000);
            let _ = CloseHandle(handle);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let proc_dir = std::path::PathBuf::from(format!("/proc/{old_pid}"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while proc_dir.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = old_pid;
        std::thread::sleep(std::time::Duration::from_secs(2));
    }

    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        let _ = std::fs::remove_file(dir.join(updater::STAGED_OLD));
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    finish_update_handover(&std::env::args().collect::<Vec<_>>());

    // Each subspace gets its own WebView2 environment (separate GPU
    // process), and running several side by side has been seen making the
    // mouse cursor go invisible over any Silos window while clicks still
    // land fine, recovering only once every Silos process is killed — a
    // known WebView2/Chromium hardware-cursor-plane conflict between
    // multiple GPU processes. Must be set before any WebView2 environment
    // is created (the first webview build), so it has to happen before
    // `tauri::Builder::default()` does anything that could create one.
    #[cfg(windows)]
    {
        #[allow(unused_mut)]
        let mut args = String::from("--disable-features=CalculateNativeWinOcclusion,DirectCompositionSoftwareOverlays");
        // Dev builds only: let CDP clients attach to the tab webviews. Port 0
        // because every subspace has its own WebView2 environment and a fixed
        // port could only be bound by the first one; each environment writes
        // the port it got to `DevToolsActivePort` in its user data dir.
        #[cfg(debug_assertions)]
        args.push_str(" --remote-debugging-port=0 --remote-allow-origins=*");
        std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", args);
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            handle_launch_args(app, &args);
        }))
        // Default `open_js_links_on_click` patches every webview (including
        // tab content) to intercept target="_blank"/http(s) link clicks and
        // route them through the `opener` plugin's `open_url` IPC command
        // before `on_new_window` ever sees them. Tab webviews aren't granted
        // that command (opening arbitrary page links in the system browser
        // isn't what should happen there), so the click was silently
        // swallowed instead of falling through to our own new-window
        // handling in `commands::open_tab_internal`.
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            let store = Store::load(app.handle());
            app.manage(store);
            app.manage(ActiveSubspaces::new());
            app.manage(SidebarWidths::new());
            app.manage(TabRegistry::new());
            app.manage(BackgroundApps::new());
            app.manage(LockedApps::new());
            app.manage(tray::TrayService::new(app.handle()));
            app.manage(downloads::DownloadRegistry::new());

            let args: Vec<String> = std::env::args().collect();
            match arg_value(&args, "--reopen") {
                // Restart after a self-update: bring back what was open.
                Some(list) => {
                    let entries: Vec<String> = list.split(',').filter(|e| !e.is_empty()).map(str::to_string).collect();
                    let handle = app.handle().clone();
                    tauri::async_runtime::spawn(async move {
                        if entries.is_empty() {
                            show_dashboard(&handle);
                        } else {
                            commands::reopen_apps(handle, entries).await;
                        }
                    });
                }
                None => handle_launch_args(app.handle(), &args),
            }

            app.on_menu_event(|app_handle, event| {
                let id = event.id().0.clone();
                let parts: Vec<&str> = id.split('|').collect();
                match parts.as_slice() {
                    ["reload", app_id, subspace_id] => {
                        let _ = commands::reload_subspace(
                            app_handle.clone(),
                            app_handle.state(),
                            app_id.to_string(),
                            subspace_id.to_string(),
                        );
                    }
                    ["settings", app_id, subspace_id] => {
                        let handle = app_handle.clone();
                        let app_id = app_id.to_string();
                        let subspace_id = subspace_id.to_string();
                        tauri::async_runtime::spawn(async move {
                            let _ = commands::open_subspace_settings(
                                handle.clone(),
                                handle.state(),
                                app_id,
                                subspace_id,
                            )
                            .await;
                        });
                    }
                    ["tray-show", app_id] => {
                        tray::dispatch(app_handle, app_id, tray::TrayAction::Show);
                    }
                    ["tray-close", app_id] => {
                        tray::dispatch(app_handle, app_id, tray::TrayAction::Close);
                    }
                    _ => {}
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_apps,
            commands::get_app_info,
            commands::create_app,
            commands::delete_app,
            commands::create_subspace,
            commands::regenerate_shortcut,
            commands::delete_subspace,
            commands::set_subspace_session_group,
            commands::open_app,
            commands::select_subspace,
            commands::clear_subspace_data,
            commands::fetch_subspace_favicon,
            commands::set_subspace_icon,
            commands::fetch_app_favicon,
            commands::set_app_icon,
            commands::resolve_site,
            commands::fetch_favicon_for_url,
            commands::get_tab_icon,
            commands::pick_local_icon,
            commands::get_macos_icons_api_key,
            commands::set_macos_icons_api_key,
            commands::search_macos_icons,
            commands::pick_macos_icon,
            commands::pick_icon_from_url,
            commands::crop_icon,
            commands::save_clipboard_image,
            commands::get_icon_source_info,
            commands::list_session_groups,
            commands::read_icon_data_url,
            commands::show_subspace_menu,
            commands::toggle_sidebar,
            commands::get_sidebar_expanded,
            commands::open_add_subspace_popup,
            commands::open_quit_confirm_popup,
            commands::open_downloads_popup,
            commands::check_for_update,
            commands::install_update,
            commands::get_auto_update_check,
            commands::set_auto_update_check,
            commands::list_downloads,
            commands::clear_downloads,
            commands::open_download,
            commands::reveal_download,
            commands::set_app_download_mode,
            commands::set_app_icon_style,
            commands::set_app_icon_background,
            commands::set_subspace_icon_background,
            commands::set_app_run_in_background,
            commands::set_app_tray_click_action,
            commands::set_app_eager_load_subspaces,
            commands::set_app_ignore_certificate_errors,
            commands::set_app_hibernate_delay_secs,
            commands::set_app_pin,
            commands::set_app_pin_lock,
            commands::unlock_app_window,
            commands::cancel_app_unlock,
            commands::show_background_app,
            commands::rename_app,
            commands::set_app_url,
            commands::reset_app_sessions,
            commands::open_app_settings,
            commands::quit_app,
            commands::open_global_settings,
            commands::open_dashboard,
            commands::rename_subspace,
            commands::reorder_subspaces,
            commands::set_subspace_start_url,
            commands::reload_subspace,
            commands::open_subspace_settings,
            commands::open_tab,
            commands::switch_tab,
            commands::close_tab,
            commands::navigate_tab,
            commands::tab_back,
            commands::tab_forward,
            commands::reload_tab,
            commands::get_tabs,
            commands::get_active_tab,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

