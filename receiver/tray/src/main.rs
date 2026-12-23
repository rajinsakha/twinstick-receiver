// Twinstick Receiver tray app: runs the receiver in the background, shows the pairing QR code,
// and lives in the menu bar (Mac) or system tray (Windows, Linux).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_opener::OpenerExt;
use twinstick_receiver::proto::{format_code, CAP_GAMEPAD};
use twinstick_receiver::server::{self, Config, Event, Handle};
use twinstick_receiver::{output, system};

#[derive(Default)]
struct Shared {
    phone: Option<String>,
    caps: u8,
    listening: bool,
}

struct AppState {
    cfg: Mutex<Option<Config>>,
    handle: Mutex<Option<Handle>>,
    shared: Arc<Mutex<Shared>>,
    error: Mutex<Option<String>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    name: String,
    ip: String,
    port: u16,
    code: String,
    qr_svg: String,
    listening: bool,
    phone: Option<String>,
    gamepad: bool,
    input_allowed: bool,
    os: &'static str,
    error: Option<String>,
    autostart: bool,
}

fn qr_svg(text: &str) -> String {
    qrcode::QrCode::new(text.as_bytes())
        .map(|c| c.render::<qrcode::render::svg::Color>().min_dimensions(240, 240).quiet_zone(true).build())
        .unwrap_or_default()
}

fn start_server(state: &AppState, new_code: bool) {
    if let Some(mut h) = state.handle.lock().unwrap().take() {
        h.stop();
    }
    let cfg = match server::load_config(new_code, None) {
        Ok(c) => c,
        Err(e) => {
            *state.error.lock().unwrap() = Some(format!("Could not save settings: {e}"));
            return;
        }
    };
    *state.cfg.lock().unwrap() = Some(cfg.clone());
    let shared = state.shared.clone();
    *shared.lock().unwrap() = Shared::default();
    let result = server::start(cfg, output::system, move |e| {
        let mut s = shared.lock().unwrap();
        match e {
            Event::Listening { caps, .. } => {
                s.listening = true;
                s.caps = caps;
            }
            Event::Connected { phone, .. } => s.phone = Some(phone),
            Event::Disconnected | Event::Quiet => s.phone = None,
        }
    });
    match result {
        Ok(h) => {
            *state.handle.lock().unwrap() = Some(h);
            *state.error.lock().unwrap() = None;
        }
        Err(e) => *state.error.lock().unwrap() = Some(format!("{e:#}")),
    }
}

#[tauri::command]
fn status(app: AppHandle, state: State<AppState>) -> Status {
    let cfg = state.cfg.lock().unwrap().clone();
    let name = system::computer_name();
    let shared = state.shared.lock().unwrap();
    let (code, port, url) = match &cfg {
        Some(c) => (format_code(&c.code), c.port, server::pair_url(c, &name)),
        None => (String::new(), 0, String::new()),
    };
    Status {
        qr_svg: if url.is_empty() { String::new() } else { qr_svg(&url) },
        name,
        ip: server::local_ip(),
        port,
        code,
        listening: shared.listening,
        phone: shared.phone.clone(),
        gamepad: shared.caps & CAP_GAMEPAD != 0,
        input_allowed: system::input_allowed(),
        os: std::env::consts::OS,
        error: state.error.lock().unwrap().clone(),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
    }
}

#[tauri::command]
fn new_code(state: State<AppState>) {
    start_server(&state, true);
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Result<(), String> {
    let a = app.autolaunch();
    if on { a.enable() } else { a.disable() }.map_err(|e| e.to_string())
}

#[tauri::command]
fn open_help(app: AppHandle, which: String) -> Result<(), String> {
    let url = match which.as_str() {
        "accessibility" => system::MAC_ACCESSIBILITY_URL,
        "vigembus" => system::VIGEMBUS_URL,
        _ => return Err("unknown link".into()),
    };
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    let hidden = std::env::args().any(|a| a == "--hidden");
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            cfg: Mutex::new(None),
            handle: Mutex::new(None),
            shared: Arc::new(Mutex::new(Shared::default())),
            error: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![status, new_code, set_autostart, open_help])
        .setup(move |app| {
            // Menu bar app on Mac: no Dock icon.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            start_server(&app.state::<AppState>(), false);

            let show_i = MenuItem::with_id(app, "show", "Show pairing code", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit Twinstick Receiver", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &quit_i])?;
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Twinstick Receiver")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "show" => show(app),
                    "quit" => {
                        if let Some(mut h) = app.state::<AppState>().handle.lock().unwrap().take() {
                            h.stop(); // releases every input before exiting
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show(tray.app_handle());
                    }
                })
                .build(app)?;

            if !hidden {
                show(app.handle());
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            // Closing the window keeps the receiver running in the tray.
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Twinstick Receiver");
}
