use webkit2gtk::{CookieAcceptPolicy, CookieManagerExt, WebContextExt, WebViewExt};

// TODO(linux): `platform::linux::notifications::show_toast` already renders
// a real native notification (via D-Bus) and reports clicks back — what's
// still missing here is the *interception* half Windows has: taking over
// display of a page's `Notification` API call in the first place.
// WebKitGTK's `WebKitWebView` "permission-request" and "show-notification"
// signals are the rough equivalents of WebView2's
// `PermissionRequested`/`NotificationReceived`, but reaching them means
// calling into `webkit2gtk`/`javascriptcore-rs` directly (as `with_webview`
// exposes on this platform — see the doc example in tauri's `webview/mod.rs`
// — but this app doesn't otherwise depend on those crates yet).
//
// Session isolation is NOT a gap here, unlike the note this comment used to
// carry: tauri-runtime-wry keys a `WebContext` off the exact `data_directory`
// path passed to `WebviewBuilder::data_directory()` (see its `lib.rs`,
// `web_context_key = webview_attributes.data_directory`), and wry's
// WebKitGTK backend feeds that path into
// `WebContext::builder().base_data_directory(...)` +
// `website_data_manager(...)`. So the same `.data_directory(data_dir)` call
// already used in `commands::open_tab_internal` gives each subspace its own
// WebKitGTK profile on Linux, same as it does on Windows — no extra code
// needed here for that part.
pub fn setup_web_notifications(_app_handle: &tauri::AppHandle, _data_slug: &str, _app_id: &str, _webview: &tauri::webview::Webview) {}

pub fn setup_password_autosave(_webview: &tauri::webview::Webview) {}

// TODO(linux): WebKitGTK's zoom hotkey polyfill (see tauri's
// `zoom_hotkeys_enabled` doc) has no equivalent factor-change signal to hook
// for the HUD; would need to poll or patch the polyfill itself.
pub fn setup_zoom_indicator(_webview: &tauri::webview::Webview) {}

// TODO(linux): WebKitGTK's equivalent is the `WebKitWebView`
// "load-failed-with-tls-errors" signal (or pre-allowing via
// `webkit_web_context_allow_tls_certificate_for_host`) — reachable through
// `with_webview`'s raw `webkit2gtk` handle, not wired up yet.
pub fn allow_self_signed_certificates(_webview: &tauri::webview::Webview) {}

/// WebKitGTK refuses third-party cookies by default, while WebView2 on
/// Windows takes them, and sites spread over several domains (Teams) keep
/// failing without them. Each session has its own cookie jar, so they don't
/// reach other apps or unshared subspaces.
pub fn allow_third_party_cookies(webview: &tauri::webview::Webview) {
    let _ = webview.with_webview(|platform| {
        if let Some(cookies) = platform.inner().context().and_then(|context| context.cookie_manager()) {
            cookies.set_accept_policy(CookieAcceptPolicy::Always);
        }
    });
}

/// Reports every change of the page's own address, `history.pushState`
/// included. Tauri's `on_navigation` can't be used for that here: wry hooks it
/// to WebKitGTK's `decide-policy`, which fires for iframes too (the SharePoint
/// file picker inside Teams ended up saved as the app's last page).
pub fn watch_page_url(webview: &tauri::webview::Webview, on_change: impl Fn(String) + Send + 'static) {
    let _ = webview.with_webview(move |platform| {
        platform.inner().connect_uri_notify(move |view| {
            if let Some(uri) = view.uri() {
                on_change(uri.into());
            }
        });
    });
}

/// Lets Teams start on a WebKitGTK built without WebRTC. Does nothing on
/// other sites, or once the engine has the real thing.
pub const TEAMS_WEBRTC_STAND_IN_SCRIPT: &str = include_str!("teams_webrtc_stand_in.js");

/// What WebKit's own site quirk sends to `outlook.office.com`: WebKitGTK's
/// user agent with macOS as the platform.
const MAC_SAFARI_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/60.5 Safari/605.1.15";

/// Microsoft's unified domain (`outlook.cloud.microsoft` and friends) is
/// missing from that quirk list, so Outlook there takes WebKitGTK for an
/// unsupported browser and fails to boot (`OwaBasicUnsupportedException`).
///
/// Takes both the subspace's home page and the page being opened: a tab can
/// resume on a sign-in page of another domain and only then reach Outlook,
/// and the user agent is fixed for the webview's whole life.
pub fn user_agent_override(urls: &[&str]) -> Option<&'static str> {
    urls.iter()
        .filter_map(|url| url::Url::parse(url).ok())
        .any(|url| url.host_str().is_some_and(|host| host.ends_with(".cloud.microsoft")))
        .then_some(MAC_SAFARI_USER_AGENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_user_agent_only_for_microsoft_cloud_apps() {
        let outlook = "https://outlook.cloud.microsoft/mail";
        let sign_in = "https://login.microsoftonline.com/common";
        assert_eq!(user_agent_override(&[outlook, outlook]), Some(MAC_SAFARI_USER_AGENT));
        assert_eq!(user_agent_override(&[outlook, sign_in]), Some(MAC_SAFARI_USER_AGENT));
        assert_eq!(user_agent_override(&["https://mail.google.com", sign_in]), None);
        assert_eq!(user_agent_override(&["https://notcloud.microsoft.example.com"]), None);
    }
}
