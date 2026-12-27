mod board_fans;
mod compositor;
mod free_layout;
mod pawnio;
mod telemetry;
mod usb_display;

use compositor::{
    decode_media_frames, detect_media_kind, normalize_rotation, DisplayConfig, FrameCompositor,
    MediaKind,
};
use free_layout::LayoutMode;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use telemetry::{
    acquire_single_instance_mutex, bring_hwnd_to_foreground, is_elevated, relaunch_as_admin,
    release_single_instance_mutex, spawn_wake_event_listener, TelemetryCollector, TelemetrySnapshot,
};
use usb_display::{DeviceStatus, UsbDisplay};

/// Record a rare GUI-subsystem startup failure (there is no console in release builds).
/// Prefers `%LOCALAPPDATA%\VK-Cool-Lite\webview-error.log`, falling back to the exe directory.
pub fn diag_log(message: &str) {
    use std::io::Write;
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(base).join("VK-Cool-Lite");
    let mut targets = vec![dir.join("webview-error.log")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            targets.push(parent.join("vk-cool-lite-error.log"));
        }
    }
    for path in targets {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{} {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), message);
            break;
        }
    }
}

/// Optional self-contained runtime override: if a known-good fixed-version WebView2 runtime
/// is placed next to the executable (`WebView2Runtime\msedgewebview2.exe`), point only this
/// process at it. An explicit `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` set by the user always wins.
fn configure_bundled_webview_runtime() {
    if std::env::var_os("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER").is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let runtime = dir.join("WebView2Runtime");
    if runtime.join("msedgewebview2.exe").is_file() {
        std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &runtime);
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AppStateSnapshot {
    pub config: DisplayConfig,
    pub telemetry: TelemetrySnapshot,
    pub device: DeviceStatus,
    pub cached_frames: usize,
}

pub struct SharedEngine {
    pub config: Mutex<DisplayConfig>,
    pub telemetry: Mutex<TelemetrySnapshot>,
    pub device: Mutex<DeviceStatus>,
    pub compositor: Mutex<FrameCompositor>,
    pub config_dirty: AtomicBool,
    pub force_quit: AtomicBool,
}

fn config_file_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("VK-Cool-Lite").join("config.json")
}

fn load_persisted_config() -> DisplayConfig {
    let path = config_file_path();
    if let Ok(text) = std::fs::read_to_string(path) {
        if let Ok(mut cfg) = serde_json::from_str::<DisplayConfig>(&text) {
            cfg.free_layout.sanitize();
            cfg.rotation = normalize_rotation(cfg.rotation);
            if let Some(ref p) = cfg.media_path {
                if !std::path::Path::new(p).exists() {
                    cfg.media_kind = MediaKind::Builtin;
                    cfg.media_path = None;
                }
            }
            return cfg;
        }
    }
    DisplayConfig::default()
}

fn save_persisted_config(cfg: &DisplayConfig) {
    let path = config_file_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(path, json);
    }
}

impl SharedEngine {
    pub fn new() -> Self {
        let cfg = load_persisted_config();
        let mut collector = TelemetryCollector::new();
        let initial_telemetry = collector.sample();
        let compositor = FrameCompositor::new(&cfg.builtin_theme);
        Self {
            config: Mutex::new(cfg),
            telemetry: Mutex::new(initial_telemetry),
            device: Mutex::new(DeviceStatus {
                connected: false,
                device_name: "VK V36 AMG · MS USB Display".to_string(),
                resolution: "480x480".to_string(),
                error: Some("正在连接设备...".to_string()),
            }),
            compositor: Mutex::new(compositor),
            config_dirty: AtomicBool::new(true),
            force_quit: AtomicBool::new(false),
        }
    }
}

fn spawn_initial_media_restore(engine: Arc<SharedEngine>) {
    let cfg = engine.config.lock().clone();
    if cfg.media_kind == MediaKind::Builtin || cfg.media_path.is_none() {
        return;
    }
    std::thread::spawn(move || {
        if let Ok(decoded) = decode_media_frames(
            &cfg.media_kind,
            &cfg.builtin_theme,
            cfg.media_path.as_deref(),
            cfg.fps,
        ) {
            engine.compositor.lock().replace_media(decoded);
            engine.config_dirty.store(true, Ordering::Relaxed);
        }
    });
}

fn spawn_engine_loop(engine: Arc<SharedEngine>) {
    std::thread::spawn(move || {
        let mut collector = TelemetryCollector::new();
        let mut usb = UsbDisplay::new();
        let _ = usb.connect();
        *engine.device.lock() = usb.status();

        let mut last_telemetry_sec: Option<i64> = None;
        let mut last_reconnect = Instant::now();
        let mut last_static_sig = String::new();

        loop {
            if engine.force_quit.load(Ordering::Relaxed) {
                usb.disconnect();
                break;
            }

            // Follow wall-clock second boundaries so the second hand never drifts or skips a second
            let now_sec = chrono::Utc::now().timestamp();
            if last_telemetry_sec != Some(now_sec) {
                let snap = collector.sample();
                *engine.telemetry.lock() = snap;
                last_telemetry_sec = Some(now_sec);
            }

            let cfg = engine.config.lock().clone();
            if !cfg.pushing {
                std::thread::sleep(Duration::from_millis(120));
                continue;
            }

            if !usb.is_connected() {
                if last_reconnect.elapsed() >= Duration::from_secs(3) {
                    let _ = usb.connect();
                    *engine.device.lock() = usb.status();
                    last_reconnect = Instant::now();
                    engine.config_dirty.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }

            let telem = engine.telemetry.lock().clone();
            let dirty = engine.config_dirty.swap(false, Ordering::Relaxed);
            let is_static_mode =
                cfg.fps == 0 || cfg.media_kind == MediaKind::Image || cfg.media_kind == MediaKind::Builtin;

            if cfg.layout_mode == LayoutMode::Free {
                // Free layout: widgets show live telemetry, so render continuously. In static mode
                // a 1 Hz cadence is enough for the clock and sensor readings.
                let frame_start = Instant::now();
                let mut comp = engine.compositor.lock();
                let frame = comp.render_next_free_layout(&cfg, &telem, cfg.fps > 0);
                let pushed = usb.push_frame(frame).is_ok();
                drop(comp);
                *engine.device.lock() = usb.status();
                if !pushed {
                    engine.config_dirty.store(true, Ordering::Relaxed);
                }
                let target_fps = if cfg.fps == 0 { 1 } else { cfg.fps.clamp(1, 60) };
                let interval = Duration::from_millis((1000 / target_fps) as u64);
                let elapsed = frame_start.elapsed();
                if elapsed < interval {
                    std::thread::sleep(interval - elapsed);
                }
            } else if is_static_mode {
                let sec_key = if cfg.media_kind == MediaKind::Builtin && cfg.show_clock {
                    telem.second
                } else {
                    0
                };
                let sig = format!(
                    "{}|{}|{}|{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                    telem.clock,
                    sec_key,
                    telem.date_str,
                    telem.cpu_temp,
                    telem.cpu_usage,
                    telem.cpu_power_w,
                    telem.cpu_freq_ghz,
                    telem.gpu_temp,
                    telem.gpu_usage,
                    telem.gpu_power_w,
                    telem.gpu_freq_mhz,
                    telem.ram_usage,
                    cfg.brightness,
                    cfg.swap_rb,
                    cfg.builtin_theme,
                    cfg.show_clock,
                    cfg.show_cpu_temp,
                    cfg.show_cpu_usage,
                    cfg.show_cpu_power,
                    cfg.show_cpu_freq,
                    cfg.show_gpu_temp,
                    cfg.show_gpu_usage,
                    cfg.show_gpu_power,
                    cfg.show_gpu_freq,
                    cfg.show_ram_usage
                ) + &format!(
                    "|{:?}|{:?}|{:?}|{:?}|{}",
                    telem.gpu_hotspot_temp,
                    telem.gpu_vram_temp,
                    telem.cpu_fan_rpm,
                    telem.gpu_fan_rpm,
                    cfg.rotation
                );
                if dirty || sig != last_static_sig {
                    let mut comp = engine.compositor.lock();
                    let frame = comp.render_next_rgb565(&cfg, &telem, false);
                    let pushed = usb.push_frame(frame).is_ok();
                    drop(comp);
                    *engine.device.lock() = usb.status();
                    if pushed {
                        last_static_sig = sig;
                    } else {
                        engine.config_dirty.store(true, Ordering::Relaxed);
                    }
                }
                std::thread::sleep(Duration::from_millis(180));
            } else {
                let frame_start = Instant::now();
                let mut comp = engine.compositor.lock();
                let frame = comp.render_next_rgb565(&cfg, &telem, true);
                let _ = usb.push_frame(frame);
                drop(comp);
                *engine.device.lock() = usb.status();

                let interval = Duration::from_millis((1000 / cfg.fps.clamp(10, 60)) as u64);
                let elapsed = frame_start.elapsed();
                if elapsed < interval {
                    std::thread::sleep(interval - elapsed);
                }
            }
        }
    });
}

#[tauri::command]
fn get_state(engine: tauri::State<'_, Arc<SharedEngine>>) -> AppStateSnapshot {
    AppStateSnapshot {
        config: engine.config.lock().clone(),
        telemetry: engine.telemetry.lock().clone(),
        device: engine.device.lock().clone(),
        cached_frames: engine.compositor.lock().frame_count(),
    }
}

#[tauri::command]
async fn apply_config(
    mut new_config: DisplayConfig,
    engine: tauri::State<'_, Arc<SharedEngine>>,
) -> Result<AppStateSnapshot, String> {
    if let Some(ref p) = new_config.media_path {
        if !p.trim().is_empty() {
            new_config.media_kind = detect_media_kind(p);
        } else {
            new_config.media_kind = MediaKind::Builtin;
            new_config.media_path = None;
        }
    } else {
        new_config.media_kind = MediaKind::Builtin;
    }
    new_config.free_layout.sanitize();
    new_config.rotation = normalize_rotation(new_config.rotation);

    let old_config = engine.config.lock().clone();
    let media_changed = old_config.media_kind != new_config.media_kind
        || old_config.media_path != new_config.media_path
        || (new_config.media_kind == MediaKind::Builtin
            && old_config.builtin_theme != new_config.builtin_theme)
        || (new_config.media_kind == MediaKind::Video && old_config.fps != new_config.fps)
        || (new_config.media_kind == MediaKind::Gif && (old_config.fps == 0) != (new_config.fps == 0));

    if media_changed {
        let kind = new_config.media_kind.clone();
        let theme = new_config.builtin_theme.clone();
        let path = new_config.media_path.clone();
        let fps = new_config.fps;

        // Decode off the UI/IPC thread without holding any mutex
        let decoded = tauri::async_runtime::spawn_blocking(move || {
            decode_media_frames(&kind, &theme, path.as_deref(), fps)
        })
        .await
        .map_err(|e| format!("后台解码任务中断: {e}"))??;

        engine.compositor.lock().replace_media(decoded);
    }

    save_persisted_config(&new_config);
    *engine.config.lock() = new_config;
    engine.config_dirty.store(true, Ordering::Relaxed);

    Ok(AppStateSnapshot {
        config: engine.config.lock().clone(),
        telemetry: engine.telemetry.lock().clone(),
        device: engine.device.lock().clone(),
        cached_frames: engine.compositor.lock().frame_count(),
    })
}

#[tauri::command]
fn get_preview_frame(engine: tauri::State<'_, Arc<SharedEngine>>) -> tauri::ipc::Response {
    let is_free = engine.config.lock().layout_mode == LayoutMode::Free;
    let bytes = if is_free {
        engine.compositor.lock().current_rendered_rgba480()
    } else {
        engine.compositor.lock().current_preview_rgba240()
    };
    tauri::ipc::Response::new(bytes)
}

#[tauri::command]
fn install_pawnio() -> Result<(), String> {
    pawnio::install_embedded_pawnio()
}

#[tauri::command]
fn relaunch_admin(app: AppHandle, engine: tauri::State<'_, Arc<SharedEngine>>) -> Result<(), String> {
    // Release single-instance mutex BEFORE launching elevated process so new instance won't exit immediately
    release_single_instance_mutex();
    if let Err(e) = relaunch_as_admin() {
        // User cancelled UAC: re-acquire mutex and keep current instance running
        let _ = acquire_single_instance_mutex();
        return Err(e);
    }
    engine.force_quit.store(true, Ordering::Relaxed);
    // Explicitly destroy WebView2 window before exiting so no orphaned white window remains
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.destroy();
    }
    std::thread::sleep(Duration::from_millis(260));
    app.exit(0);
    Ok(())
}

fn webview_data_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    // Use fresh V36 profiles: the legacy WebView_User / WebView_Admin folders may be
    // locked or left in an incompatible state by the earlier 374A WinUSB build.
    let sub = if is_elevated() {
        "WebView_Admin_V36"
    } else {
        "WebView_User_V36"
    };
    PathBuf::from(base).join("VK-Cool-Lite").join(sub)
}

fn force_focus_window(win: &tauri::WebviewWindow) {
    let _ = win.unminimize();
    let _ = win.show();
    if let Ok(hwnd) = win.hwnd() {
        bring_hwnd_to_foreground(hwnd.0 as isize);
    }
    let _ = win.set_focus();
}

fn open_or_focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        force_focus_window(&win);
        return;
    }

    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("VK-Cool Lite")
        .data_directory(webview_data_dir())
        .inner_size(960.0, 640.0)
        .min_inner_size(900.0, 600.0)
        .resizable(true)
        .focused(true)
        .visible(true)
        .center();
    if let Ok(win_icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png")) {
        builder = builder.icon(win_icon).unwrap_or_else(|_| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        });
    }
    match builder.build() {
        Ok(win) => {
            force_focus_window(&win);
            // Re-assert foreground once WebView2 completes initial paint so it never drops behind other apps
            let app_clone = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(140));
                let app_inner = app_clone.clone();
                let _ = app_clone.run_on_main_thread(move || {
                    if let Some(w) = app_inner.get_webview_window("main") {
                        force_focus_window(&w);
                    }
                });
            });
        }
        Err(e) => {
            diag_log(&format!("创建主窗口失败: {e}"));
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    configure_bundled_webview_runtime();
    // On Windows Insider builds this app's WebView2 only starts with an elevated token.
    // Always request elevation before creating the tray/engine, so launching the exe directly
    // (or from a background launcher) can never leave a windowless tray-only process behind.
    // If the user declines UAC, exit cleanly instead of silently continuing without a window.
    if !is_elevated() {
        if let Err(e) = relaunch_as_admin() {
            diag_log(&format!("启动时需要管理员权限，但提权失败: {e}"));
        }
        return;
    }
    if !acquire_single_instance_mutex() {
        return;
    }

    let engine = Arc::new(SharedEngine::new());
    spawn_initial_media_restore(Arc::clone(&engine));
    spawn_engine_loop(Arc::clone(&engine));

    let engine_for_run = Arc::clone(&engine);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(engine)
        .invoke_handler(tauri::generate_handler![
            get_state,
            get_preview_frame,
            apply_config,
            relaunch_admin,
            install_pawnio
        ])
        .setup(|app| {
            let show_item = MenuItem::with_id(app, "show", "打开控制台", true, None::<&str>)?;
            let toggle_item = MenuItem::with_id(app, "toggle", "暂停 / 恢复推屏", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出 VK-Cool Lite", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &toggle_item, &quit_item])?;

            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
            let _tray = TrayIconBuilder::new()
                .icon(icon)
                .tooltip("VK-Cool Lite · 低功耗推屏引擎运行中")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => open_or_focus_main_window(app),
                    "toggle" => {
                        let eng = app.state::<Arc<SharedEngine>>();
                        let mut cfg = eng.config.lock();
                        cfg.pushing = !cfg.pushing;
                        save_persisted_config(&cfg);
                        eng.config_dirty.store(true, Ordering::Relaxed);
                    }
                    "quit" => {
                        let eng = app.state::<Arc<SharedEngine>>();
                        eng.force_quit.store(true, Ordering::Relaxed);
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| match event {
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                    | TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    } => {
                        open_or_focus_main_window(tray.app_handle());
                    }
                    _ => {}
                })
                .build(app)?;

            let wake_handle = app.handle().clone();
            spawn_wake_event_listener(move || {
                let h = wake_handle.clone();
                let _ = wake_handle.run_on_main_thread(move || {
                    open_or_focus_main_window(&h);
                });
            });

            let start_silent = std::env::args().any(|a| a == "--silent");
            if !start_silent {
                open_or_focus_main_window(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |_app_handle, event| {
            if let RunEvent::ExitRequested { api, .. } = event {
                if !engine_for_run.force_quit.load(Ordering::Relaxed) {
                    api.prevent_exit();
                }
            }
        });
}
