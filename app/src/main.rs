// Hangar desktop app: one process. The web UI runs in the system webview (WKWebView, WebView2) and calls the core
// in-process through the `api` command, the same router hangar-server exposes over HTTP to the tests.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use hangar_core::cloud::oauth::AuthError;
use hangar_core::commands::menu as item;
use hangar_core::{Config, Hangar, Reply};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use tauri_plugin_window_state::{AppHandleExt, StateFlags, WindowExt};

/// Passed by the login item: Hangar comes up as Settings say (Hangar::login_start): without its window (on Windows, in
/// the tray), with it minimized, or shown.
const HIDDEN: &str = "--hidden";

/// A hangar:// link: only the sign-in callback means anything, and the core accepts it only for the sign-in it is
/// waiting for (state, issuer). On Windows the link arrives as the argument of a second instance, from anyone.
fn open_link(app: &AppHandle, url: &str) {
    if !url.starts_with(hangar_core::cloud::oauth::REDIRECT_URI) {
        return;
    }
    let Some(cloud) = app.state::<Arc<Hangar>>().cloud() else { return };
    let (app, url) = (app.clone(), url.to_string());
    std::thread::spawn(move || {
        let r = cloud.complete_login(&url);
        // A link that isn't for the sign-in under way (any web page can open one) is dropped without a sound.
        if matches!(&r, Err(AuthError::Invalid(e)) if ["state", "iss", "query", "callback"].contains(&e.as_str())) {
            return;
        }
        show_main(&app);
        if let Some(w) = app.get_webview_window("main") {
            let err = r.err().map(|e| e.to_string()).unwrap_or_default();
            let _ = w.eval(format!("cloudLinked({})", serde_json::Value::String(err)));
        }
    });
}

/// The UI's whole API: `api(method, path, body)` resolves to the JSON body or rejects with its `error`.
#[tauri::command(async)]
fn api(app: AppHandle, method: String, path: String, body: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    let r = call(&app, &method, &path, &body.map(|b| b.to_string()).unwrap_or_default());
    if r.status < 400 {
        Ok(r.body)
    } else {
        Err(r.body["error"].as_str().map_or_else(|| r.status.to_string(), String::from))
    }
}

/// The core's API, for the page and for commands.
fn call(app: &AppHandle, method: &str, path: &str, body: &str) -> Reply {
    let r = app.state::<Arc<Hangar>>().handle(method, path, body);
    // Open at Login from Settings: the core kept the choice, the login item follows it.
    if r.status < 400 && method == "PATCH" && path == "/api/app" {
        if let Some(on) = serde_json::from_str::<serde_json::Value>(body).ok().and_then(|b| b["openAtLogin"].as_bool()) {
            set_login_item(app, on);
        }
    }
    r
}

/// The app for the commands (core/src/cli.rs), each answered on a thread of its own: one may come, or start the app,
/// before its core, window and page are there, and waits for them.
struct Commands(AppHandle);

const START_WAIT: Duration = Duration::from_secs(30);

fn wait_for<T>(mut get: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + START_WAIT;
    loop {
        if let Some(v) = get() {
            return Some(v);
        }
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

impl Commands {
    fn window(&self) -> Result<WebviewWindow, String> {
        wait_for(|| self.0.get_webview_window("main")).ok_or_else(|| "no window".into())
    }

    /// What the expression `js` gives in the page, once its script is in.
    fn page(&self, js: &str) -> Result<Value, String> {
        let w = self.window()?;
        // As text, which comes back the same from both webviews.
        let js = format!("(() => {{ try {{ const r = ({js}); return JSON.stringify([r ?? null]); }} catch {{ return ''; }} }})()");
        let text = wait_for(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            w.eval_with_callback(format!("typeof showView === 'function' ? {js} : ''"), move |r| drop(tx.send(r))).ok()?;
            let r = rx.recv_timeout(Duration::from_secs(5)).ok()?;
            serde_json::from_str::<String>(&r).ok().filter(|s| !s.is_empty())
        });
        let v: Value = serde_json::from_str(&text.ok_or("the window's page didn't load")?).map_err(|e| e.to_string())?;
        Ok(v[0].clone())
    }
}

impl hangar_core::cli::App for Commands {
    fn hangar(&self) -> Arc<Hangar> {
        self.0.state::<Arc<Hangar>>().inner().clone()
    }

    fn api(&self, method: &str, path: &str, body: &str) -> Reply {
        call(&self.0, method, path, body)
    }

    fn act(&self, action: &str, value: Option<&str>) -> Result<Value, String> {
        let app = &self.0;
        let value = Value::from(value.unwrap_or_default());
        let said = |e: tauri::Error| e.to_string();
        match action {
            "status" => {
                let (w, page) = (self.window()?, self.page("{ view, language: LOCALE }")?);
                return Ok(json!({ "version": app.package_info().version.to_string(), "visible": w.is_visible().map_err(said)?,
                    "minimized": w.is_minimized().map_err(said)?, "view": page["view"], "language": page["language"] }));
            }
            "show" => self.window().map(|_| show_main(app))?,
            "hide" => self.window()?.hide().map_err(said)?,
            "minimize" => self.window()?.minimize().map_err(said)?,
            // After the answer: a page going away may take it along.
            "reload" => drop(self.page("setTimeout(() => location.reload())")?),
            "language" => drop(self.page(&format!("setTimeout(() => setLocale({value}))"))?),
            "view" => {
                self.page(&format!("showView({value})"))?;
                show_main(app);
            }
            "quit" => {
                // The answer goes out first.
                let app = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(500));
                    app.exit(0);
                });
            }
            _ => return Err(format!("unknown action {action}")),
        }
        Ok(json!({ "ok": true }))
    }

    fn changed(&self) {
        if let Some(w) = self.0.get_webview_window("main") {
            let _ = w.eval("window.commandRan?.()");
        }
    }
}

/// Open at Login's check items: the app menu's, and the tray's on Windows.
struct LoginItem(std::sync::Mutex<Vec<CheckMenuItem<Wry>>>);

fn build_menu(app: &AppHandle) -> tauri::Result<(Menu<Wry>, CheckMenuItem<Wry>)> {
    let login = CheckMenuItem::with_id(app, item("login"), "Open at Login", true, false, None::<&str>)?;
    let reload = MenuItem::with_id(app, item("reload"), "Reload", true, Some("CmdOrCtrl+R"))?;
    let settings = MenuItem::with_id(app, item("settings"), "Settings…", true, Some("CmdOrCtrl+,"))?;
    let sep = || PredefinedMenuItem::separator(app);
    let view = Submenu::with_items(app, "View", true, &[&reload])?;
    #[cfg(target_os = "macos")]
    let menu = {
        let hangar = Submenu::with_items(app, "Hangar", true, &[
            &PredefinedMenuItem::about(app, Some("About Hangar"), None)?, &sep()?, &settings, &login, &sep()?,
            &PredefinedMenuItem::hide(app, Some("Hide Hangar"))?, &PredefinedMenuItem::quit(app, Some("Quit Hangar"))?,
        ])?;
        // Without an Edit menu, copy/paste/select-all shortcuts do nothing inside the web view.
        let edit = Submenu::with_items(app, "Edit", true, &[
            &PredefinedMenuItem::undo(app, None)?, &PredefinedMenuItem::redo(app, None)?, &sep()?,
            &PredefinedMenuItem::cut(app, None)?, &PredefinedMenuItem::copy(app, None)?, &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ])?;
        let window = Submenu::with_items(app, "Window", true, &[&PredefinedMenuItem::close_window(app, None)?, &PredefinedMenuItem::minimize(app, None)?])?;
        Menu::with_items(app, &[&hangar, &edit, &view, &window])?
    };
    // WebView2 handles the editing shortcuts itself; the menu bar only carries what has no other home.
    #[cfg(not(target_os = "macos"))]
    let menu = {
        let hangar = Submenu::with_items(app, "Hangar", true, &[&settings, &login, &sep()?, &PredefinedMenuItem::quit(app, Some("Quit"))?])?;
        Menu::with_items(app, &[&hangar, &view])?
    };
    Ok((menu, login))
}

/// The login item, the person's own: a LaunchAgent on macOS, HKCU's Run key on Windows (never HKLM's, which an
/// elevated app would otherwise get, starting Hangar for every user of the machine).
fn launcher(app: &AppHandle) -> Option<auto_launch::AutoLaunch> {
    let exe = std::env::current_exe().map_err(|e| eprintln!("open at login: {e}")).ok()?;
    #[cfg(target_os = "macos")]
    let exe = exe.canonicalize().map_err(|e| eprintln!("open at login: {e}")).ok()?;
    // Quoted on Windows: the Run value is the command line, and an unquoted path with spaces runs `C:\Users\John.exe`
    // first if there is one.
    #[cfg(windows)]
    let path = format!("\"{}\"", exe.display());
    #[cfg(not(windows))]
    let path = exe.display().to_string();
    let mut b = auto_launch::AutoLaunchBuilder::new();
    b.set_app_name(&app.package_info().name).set_app_path(&path).set_args(&[HIDDEN]);
    #[cfg(target_os = "macos")]
    b.set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent);
    #[cfg(windows)]
    b.set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser);
    b.build().map_err(|e| eprintln!("open at login: {e}")).ok()
}

fn login_enabled(app: &AppHandle) -> bool {
    launcher(app).is_some_and(|l| l.is_enabled().unwrap_or(false))
}

fn refresh_login_item(app: &AppHandle) {
    let on = login_enabled(app);
    for item in app.state::<LoginItem>().0.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        let _ = item.set_checked(on);
    }
}

/// A test instance leaves the login item alone (it would point it at the test build), unless a spec is about it.
static LOGIN_ITEM: AtomicBool = AtomicBool::new(true);

/// Open at Login on or off: the login item written or removed, the menus' checks and Settings brought in line.
fn set_login_item(app: &AppHandle, on: bool) {
    if LOGIN_ITEM.load(Ordering::SeqCst) {
        if let Some(l) = launcher(app) {
            if let Err(e) = if on { l.enable() } else { l.disable() } {
                eprintln!("open at login: {e}");
            }
            // Off, unless the item is the machine's (HKLM, left by an elevated Hangar before), which only an admin removes.
            if !on && l.is_enabled().unwrap_or(false) {
                eprintln!("open at login: the login item is the machine's (HKLM's Run key); removing it needs an administrator");
            }
        }
    }
    refresh_login_item(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval("window.appSettingsChanged?.()");
    }
}

/// The menu's and the tray's Open at Login: the other way round from now, kept by the core like Settings' switch.
fn toggle_login_item(app: &AppHandle) {
    if !LOGIN_ITEM.load(Ordering::SeqCst) {
        return;
    }
    let on = !login_enabled(app);
    app.state::<Arc<Hangar>>().set_login_item_wanted(on);
    set_login_item(app, on);
}

/// Windows: a login item in HKLM's Run key, which starts Hangar for every user (the autostart plugin wrote one when
/// Hangar ran elevated).
#[cfg(windows)]
fn machine_login_item(app: &AppHandle) -> bool {
    windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run")
        .and_then(|k| k.get_string(&app.package_info().name))
        .is_ok()
}

/// Windows: a login item is there (a Run value, the person's in HKCU or an old one in HKLM) but turned off in Task
/// Manager's or Settings' Startup apps, which keep the switch in the same root's StartupApproved\Run: an odd first byte
/// is off.
#[cfg(windows)]
fn login_item_turned_off(app: &AppHandle) -> bool {
    let name = app.package_info().name.clone();
    [windows_registry::CURRENT_USER, windows_registry::LOCAL_MACHINE].into_iter().any(|root| {
        let registered = root.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run").and_then(|k| k.get_string(&name)).is_ok();
        let approved = root.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run").and_then(|k| k.get_value(&name));
        registered && approved.is_ok_and(|v| v.first().is_some_and(|b| b & 1 == 1))
    })
}

/// At startup: Open at Login as the person left it. A login item taken away under Hangar (on Windows, the installer's
/// uninstall step, run on every update from its window, deletes it) is written again; one from before Hangar kept the
/// choice counts as on. A login item from before --hidden is written again, with it; on Windows one in HKLM moves to
/// HKCU (the removal works only elevated; otherwise it stays, and is said).
fn update_login_item(app: &AppHandle) {
    let Some(l) = launcher(app) else { return };
    let hangar = app.state::<Arc<Hangar>>();
    let present = l.is_enabled().unwrap_or(false);
    match hangar.login_item_wanted() {
        Some(true) => {}
        Some(false) => return,
        None if present => hangar.set_login_item_wanted(true),
        None => return,
    }
    // Turned off by the person in Windows' own Startup apps: that is their choice, kept and shown in Settings. Writing
    // the item again (which also marks it approved) is only for one taken away, as the installer does.
    #[cfg(windows)]
    if login_item_turned_off(app) {
        hangar.set_login_item_wanted(false);
        return;
    }
    #[cfg(windows)]
    if machine_login_item(app) {
        let _ = l.disable();
        if machine_login_item(app) {
            eprintln!("open at login: the login item is the machine's (HKLM's Run key); removing it needs an administrator");
        }
    }
    if let Err(e) = l.enable() {
        eprintln!("open at login: {e}");
    }
}

/// The window started hidden and hasn't been shown yet: its saved size and place (window-state) wait for its first
/// showing, since restoring a maximized or full-screen window shows it.
static STATE_PENDING: AtomicBool = AtomicBool::new(false);
/// window-state's file as the hidden launch found it (None: there was none).
static SAVED_STATE: OnceLock<Option<Vec<u8>>> = OnceLock::new();

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        if STATE_PENDING.swap(false, Ordering::SeqCst) {
            let _ = w.restore_state(StateFlags::all() - StateFlags::VISIBLE);
        }
        let _ = w.show();
        // Hidden while minimized (minimize to tray): it comes back as a window, not as a taskbar button.
        if w.is_minimized().unwrap_or(false) {
            let _ = w.unminimize();
        }
        // An off-screen test instance never takes the keyboard from whoever is at the computer.
        if std::env::var_os("HANGAR_WINDOW_OFFSCREEN").is_none() {
            let _ = w.set_focus();
        }
    }
}

/// The app menu's and the tray's items.
fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "login" | "tray-login" => toggle_login_item(app),
        "tray-open" => show_main(app),
        "tray-quit" => app.exit(0),
        "reload" => {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.eval("location.reload()");
            }
        }
        // Settings is a view of the page (web/index.html), the same one its header button opens.
        "settings" => {
            show_main(app);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.eval("showView('settings')");
            }
        }
        _ => {}
    }
}

/// Debug builds: the desktop e2e specs pick a menu or tray item, which the DevTools protocol can't reach.
#[cfg(debug_assertions)]
#[tauri::command]
fn e2e_menu(app: AppHandle, id: String) {
    // ...and the window's own close and minimize buttons, as the person would press them.
    let w = app.get_webview_window("main");
    match (id.as_str(), w) {
        ("window-close", Some(w)) => drop(w.close()),
        ("window-minimize", Some(w)) => drop(w.minimize()),
        _ => on_menu(&app, &id),
    }
}

/// Windows: the tray icon brings the window back (a click, or Open Hangar), turns Open at Login on or off, and quits.
#[cfg(windows)]
fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let open = MenuItem::with_id(app, item("tray-open"), "Open Hangar", true, None::<&str>)?;
    let login = CheckMenuItem::with_id(app, item("tray-login"), "Open at Login", true, login_enabled(app), None::<&str>)?;
    let quit = MenuItem::with_id(app, item("tray-quit"), "Quit", true, None::<&str>)?;
    app.state::<LoginItem>().0.lock().unwrap_or_else(|e| e.into_inner()).push(login.clone());
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("Hangar")
        .menu(&Menu::with_items(app, &[&open, &login, &PredefinedMenuItem::separator(app)?, &quit])?)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn main() {
    // `Hangar --offer` / `--pair`: a command that asks the running app (see core/src/cli.rs).
    if let Some(code) = hangar_core::cli::client() {
        std::process::exit(code);
    }
    // Test instances run side by side on throwaway data: no single instance, no device identity in the real keychain.
    // One with a name (HANGAR_INSTANCE) is the single instance of that name: commands given the same name reach it, and
    // never the installed app.
    let name = std::env::var("HANGAR_INSTANCE").ok().filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric()));
    let test_instance = std::env::var_os("HANGAR_WEBVIEW_DATA").is_some() || name.is_some();
    let single = !test_instance || name.is_some();
    let mut context = tauri::generate_context!();
    if let Some(n) = name {
        context.config_mut().identifier = format!("{}.{n}", context.config().identifier);
    }
    // Started by the login item: how it comes up is Settings' to say (in the tray, the window minimized, or shown).
    let from_login = std::env::args().any(|a| a == HIDDEN);
    let login_item = !test_instance || std::env::var_os("HANGAR_E2E_LOGIN").is_some();
    LOGIN_ITEM.store(login_item, Ordering::SeqCst);
    #[cfg(debug_assertions)]
    let handlers: fn(tauri::ipc::Invoke<Wry>) -> bool = tauri::generate_handler![api, e2e_menu];
    #[cfg(not(debug_assertions))]
    let handlers: fn(tauri::ipc::Invoke<Wry>) -> bool = tauri::generate_handler![api];

    let mut app = tauri::Builder::default();
    if single {
        // First: a second launch (on Windows, how a hangar:// link arrives; a command) hands its arguments to this
        // instance and quits.
        app = app.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if app.try_state::<Arc<Hangar>>().is_none() {
                // Still starting, its core not open yet: a command waits for it; the window is about to show anyway.
                if hangar_core::cli::launched(&argv) {
                    let app = app.clone();
                    std::thread::spawn(move || {
                        if wait_for(|| app.try_state::<Arc<Hangar>>().map(drop)).is_some() {
                            hangar_core::cli::serve(Commands(app), &argv);
                        }
                    });
                }
                return;
            }
            if hangar_core::cli::serve(Commands(app.clone()), &argv) {
                return;
            }
            for a in argv.iter().skip(1) {
                open_link(app, a);
            }
            if !argv.iter().any(|a| a == HIDDEN) {
                show_main(app);
            }
        }));
    }
    #[allow(unused_mut)]
    let mut app = app
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(handlers)
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .setup(move |app| {
            let handle = app.handle().clone();
            // Once this is the only instance: a second launch (every command is one) quit in the plugin above, without
            // reading the transcripts and the database for nothing.
            let hangar = Hangar::open(Config::from_env()).unwrap_or_else(|e| {
                eprintln!("hangar: {e}");
                std::process::exit(1);
            });
            hangar.spawn_background();
            let login_start = if from_login { hangar.login_start() } else { "window".into() };
            // A command that had to start Hangar gets its answer, not a window.
            let hidden = login_start == "tray" || hangar_core::cli::launched(&std::env::args().collect::<Vec<_>>());
            let minimized = login_start == "minimized";
            app.manage(hangar);
            // Off-screen test instances must neither restore nor overwrite the real window position, unless given a
            // file of their own (HANGAR_WINDOW_STATE, absolute: it replaces the config dir's).
            let state_file = std::env::var("HANGAR_WINDOW_STATE").ok();
            if std::env::var_os("HANGAR_WINDOW_OFFSCREEN").is_none() || state_file.is_some() {
                // Whether the window shows is the launch's to say (HIDDEN), not the last session's.
                let mut state = tauri_plugin_window_state::Builder::default().with_state_flags(StateFlags::all() - StateFlags::VISIBLE);
                if let Some(f) = state_file {
                    state = state.with_filename(f);
                }
                if hidden {
                    state = state.skip_initial_state("main");
                    STATE_PENDING.store(true, Ordering::SeqCst);
                }
                handle.plugin(state.build())?;
            }
            if STATE_PENDING.load(Ordering::SeqCst) {
                if let Ok(dir) = handle.path().app_config_dir() {
                    let _ = SAVED_STATE.set(std::fs::read(dir.join(handle.filename())).ok());
                }
            }
            // Remote control starts once this is the only instance: a second launch quits in the plugin above, before
            // it could load the device identity or open a second link to the relay.
            if !test_instance {
                let hangar = app.state::<Arc<Hangar>>();
                if let Err(e) = hangar.start_cloud() {
                    eprintln!("cloud: {e}");
                }
                // Only the one instance notes herdr's terminals.
                hangar.spawn_herdr();
            }
            // The CLI suite points a test instance at a local relay and identity stand-in (see hangar-server.rs).
            #[cfg(debug_assertions)]
            if test_instance && std::env::var_os("HANGAR_TEST_CLOUD").is_some() {
                if let Err(e) = app.state::<Arc<Hangar>>().start_cloud() {
                    eprintln!("cloud: {e}");
                }
            }
            // Started by a command when the app wasn't running.
            if single {
                hangar_core::cli::serve(Commands(handle.clone()), &std::env::args().collect::<Vec<_>>());
            }
            // macOS delivers links as events; on Windows the installer registers the scheme, and a dev build
            // registers it here.
            #[cfg(all(windows, debug_assertions))]
            let _ = app.deep_link().register_all();
            let links = handle.clone();
            app.deep_link().on_open_url(move |e| {
                for u in e.urls() {
                    open_link(&links, u.as_str());
                }
            });
            if let Ok(Some(urls)) = app.deep_link().get_current() {
                for u in urls {
                    open_link(&handle, u.as_str());
                }
            }
            let (menu, login) = build_menu(&handle)?;
            app.set_menu(menu)?;
            app.manage(LoginItem(std::sync::Mutex::new(vec![login])));
            refresh_login_item(&handle);
            if login_item {
                update_login_item(&handle);
                refresh_login_item(&handle);
            }
            #[cfg(windows)]
            if single {
                build_tray(&handle)?;
            }

            // Hangar opened again right after it quit waits here for the last one's webview to let go of the profile.
            #[cfg(debug_assertions)]
            let started = Instant::now();
            let mut retried = false;
            let window = hangar_core::webview::open(|retry| {
                retried = retry;
                // The CLI suite's stand-in for a held profile, for this many ms.
                #[cfg(debug_assertions)]
                if let Some(ms) = std::env::var("HANGAR_E2E_WEBVIEW_HELD").ok().and_then(|v| v.parse().ok()) {
                    if started.elapsed() < Duration::from_millis(ms) {
                        return Err(format!("held by the spec: {}", hangar_core::webview::HELD));
                    }
                }
                let opener = handle.clone();
                let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()));
                // The desktop e2e target runs app instances side by side: each needs its own webview profile
                // (on Windows, its own WebView2 browser process and DevTools port).
                if let Some(dir) = std::env::var_os("HANGAR_WEBVIEW_DATA") {
                    builder = builder.data_directory(dir.into());
                    // macOS has no such folder: every instance would share one storage (with the installed app's, for
                    // a packaged build), where only the first one's writes last. In memory, each has its own.
                    #[cfg(target_os = "macos")]
                    {
                        builder = builder.incognito(true);
                    }
                }
                // ...and must not flood the desktop: off screen, unfocused, out of the taskbar. Still "visible", so the
                // webview isn't throttled the way a hidden window would be.
                if std::env::var_os("HANGAR_WINDOW_OFFSCREEN").is_some() {
                    builder = builder.position(-32000.0, -32000.0).focused(false).skip_taskbar(true);
                }
                // ...and drives the webview over the DevTools protocol (WebView2 only). Extra browser arguments replace
                // Tauri's own, so they are kept, and --disable-features is merged since a second one would override the
                // first.
                #[cfg(windows)]
                if let Ok(args) = std::env::var("HANGAR_WEBVIEW_ARGS") {
                    let mut features = vec!["msWebOOUI", "msPdfOOUI", "msSmartScreenProtection"];
                    let mut rest = vec![];
                    for a in args.split_whitespace() {
                        match a.strip_prefix("--disable-features=") {
                            Some(f) => features.extend(f.split(',')),
                            None => rest.push(a),
                        }
                    }
                    builder = builder.additional_browser_args(&format!("--disable-features={} {}", features.join(","), rest.join(" ")));
                }
                builder
                    .title("Hangar")
                    // A retry's window shows once it has its webview, not on every try.
                    .visible(!hidden && !retry)
                    .inner_size(1100.0, 800.0)
                    .min_inner_size(480.0, 400.0)
                    // Links that leave the app open in the default browser. `tauri dev` serves the page from 127.0.0.1.
                    .on_navigation(move |url| {
                        let internal = !matches!(url.scheme(), "http" | "https") || matches!(url.host_str(), Some("tauri.localhost" | "localhost" | "127.0.0.1"));
                        if !internal {
                            let _ = opener.opener().open_url(url.as_str(), None::<&str>);
                        }
                        internal
                    })
                    .build()
                    .map_err(|e| e.to_string())
            })?;
            if retried && !hidden {
                let _ = window.show();
            }
            if minimized {
                let _ = window.minimize();
            }
            // On macOS closing the window keeps Hangar running (done detection, backups); the Dock icon brings it back.
            #[cfg(target_os = "macos")]
            {
                let w = window.clone();
                window.on_window_event(move |e| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                        api.prevent_close();
                        let _ = w.hide();
                    }
                });
            }
            // Windows: closing leaves Hangar in the tray unless Settings say to quit; minimizing puts it in the tray
            // when Settings say so. Either way Hangar keeps running (done detection, backups, herdr).
            #[cfg(not(target_os = "macos"))]
            {
                let w = window.clone();
                let h = handle.clone();
                window.on_window_event(move |e| {
                    let hangar = h.state::<Arc<Hangar>>();
                    match e {
                        tauri::WindowEvent::CloseRequested { api, .. } if hangar.close_to_tray() => {
                            api.prevent_close();
                            let _ = w.hide();
                        }
                        // Windows reports a minimize as a resize to 0×0, before the window may say it's minimized.
                        // Hidden once the minimize is over: hiding while Windows is still minimizing it doesn't stick.
                        tauri::WindowEvent::Resized(s) if (s.width == 0 && s.height == 0 || w.is_minimized().unwrap_or(false)) && hangar.minimize_to_tray() => {
                            let w = w.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(std::time::Duration::from_millis(200));
                                if w.is_minimized().unwrap_or(false) {
                                    let _ = w.hide();
                                }
                            });
                        }
                        _ => {}
                    }
                });
            }
            Ok(())
        })
        .build(context)
        .expect("error while building Hangar");
    // Off screen on macOS: no Dock icon, and never the active app.
    #[cfg(target_os = "macos")]
    if std::env::var_os("HANGAR_WINDOW_OFFSCREEN").is_some() {
        app.set_activation_policy(tauri::ActivationPolicy::Prohibited);
    }
    app.run(|app, event| match event {
        // Never shown: window-state just saved the hidden window's default size (its exit handler runs before this
        // one) over the state it was waiting to restore; that state goes back.
        tauri::RunEvent::Exit if STATE_PENDING.load(Ordering::SeqCst) => {
            if let (Ok(dir), Some(saved)) = (app.path().app_config_dir(), SAVED_STATE.get()) {
                let file = dir.join(app.filename());
                let _ = match saved {
                    Some(bytes) => std::fs::write(file, bytes),
                    None => std::fs::remove_file(file),
                };
            }
        }
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } => show_main(app),
        _ => {}
    });
}
