pub mod asr;
pub mod audio;
pub mod commands;
pub mod config;
pub mod cpu;
pub mod diarization;
pub mod env_info;
pub mod error;
pub mod glossary;
pub mod i18n;
pub mod language_guard;
pub mod library;
pub mod lifecycle;
pub mod log;
pub mod models;
pub mod monitor;
pub mod overlay;
pub mod paths;
pub mod permission;
pub mod postprocess;
pub mod power;
pub mod prefs;
pub mod session;
pub mod session_core;
pub mod session_recorder;
pub mod shortcut;
pub mod speaker;
pub mod telemetry;
pub mod transcript;
pub mod translate;
pub mod tray;
pub mod update;
pub mod voiceprint;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_LOCALE: &str = "app://locale";

static MAIN_TICK_MS: AtomicU64 = AtomicU64::new(0);

fn update_window_titles(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(lifecycle::MAIN_LABEL) {
        let _ = window.set_title(i18n::tr(i18n::Key::AppWindowTitle));
    }
}

pub fn apply_language(app: &AppHandle, language: config::Language) {
    let locale = i18n::Locale::from_language(language);
    if !i18n::set_locale(locale) {
        return;
    }
    update_window_titles(app);
    tray::relocalize(app);
    if let Err(e) = app.emit(EVENT_LOCALE, locale.as_str()) {
        tracing::warn!("failed to broadcast UI language: {e}");
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn spawn_main_thread_watchdog(app: &AppHandle) {
    MAIN_TICK_MS.store(now_ms(), Ordering::Relaxed);
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("main-thread-watchdog".into())
        .spawn(move || {
            let mut last_warn = 0u64;
            loop {
                if app
                    .run_on_main_thread(|| {
                        MAIN_TICK_MS.store(now_ms(), Ordering::Relaxed);
                    })
                    .is_err()
                {
                    break;
                }

                std::thread::sleep(Duration::from_secs(2));
                let now = now_ms();
                let gap = now.saturating_sub(MAIN_TICK_MS.load(Ordering::Relaxed));
                if gap >= 5000 && now.saturating_sub(last_warn) >= 10_000 {
                    last_warn = now;
                    tracing::warn!(gap_ms = gap, "main thread unresponsive for {}ms", gap);
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("failed to start main-thread watchdog: {e}");
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    cpu::apply_ct2_backend_env();
    telemetry::mark_start();
    let mut builder = tauri::Builder::default();

    builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        tracing::info!("second launch detected; focusing the existing instance");
        lifecycle::show_main(app);
    }));

    builder = builder.plugin(tauri_plugin_aptabase::Builder::new(telemetry::APP_KEY).build());

    #[cfg(target_os = "macos")]
    {
        builder = builder.plugin(tauri_nspanel::init());
    }

    builder
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(lifecycle::LifecycleState::default())
        .manage(overlay::OverlayState::default())
        .manage(shortcut::HotkeyState::default())
        .manage(models::state::ModelState::default())
        .manage(monitor::MonitorState::default())
        .manage(session::SessionState::default())
        .invoke_handler(tauri::generate_handler![commands::dispatch])
        .on_window_event(lifecycle::on_window_event)
        .on_page_load(|webview, payload| {
            if webview.label() != overlay::LABEL {
                return;
            }
            if !matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                return;
            }
            overlay::on_page_loaded(webview.app_handle());
        })
        .setup(|app| {
            let handle = app.handle().clone();

            handle.manage(log::LogDir(log::init(&handle)));
            handle.manage(telemetry::init_error_reporting(&handle));

            if let Err(e) = session::init_emitter(&handle) {
                tracing::error!("{e}");
            }
            if let Err(e) = session::init_teardown_executor() {
                tracing::error!("{e}");
            }
            if let Err(e) = session::init_translate_worker() {
                tracing::error!("{e}");
            }
            if let Err(e) = session_recorder::init_worker() {
                tracing::error!("{e}");
            }
            if let Err(e) = postprocess::init_worker(&handle) {
                tracing::error!("{e}");
            }
            if let Err(e) = speaker::init_worker() {
                tracing::error!("{e}");
            }
            if let Err(e) = power::init() {
                tracing::error!("{e}");
            }
            if let Err(e) = crate::asr::offline::init_worker() {
                tracing::error!("{e}");
            }
            if let Err(e) = commands::init_executors() {
                tracing::error!("{e}");
            }

            spawn_main_thread_watchdog(&handle);

            let cleanup_handle = handle.clone();
            if let Err(e) = std::thread::Builder::new()
                .name("models-cleanup".into())
                .spawn(move || {
                    paths::log_startup_selfcheck(&cleanup_handle);
                    models::install::cleanup_stale(&cleanup_handle);
                })
            {
                tracing::warn!("failed to start model temp-dir cleanup thread: {e}");
            }

            let saved_prefs = prefs::load(&handle);
            cpu::apply_mkl_preference(saved_prefs.mkl_enabled);
            i18n::set_locale(i18n::Locale::from_language(saved_prefs.language));
            update_window_titles(&handle);
            env_info::log_startup(&saved_prefs);
            if let Some(library) = paths::library(&handle) {
                let stats = library.reconcile();
                if stats.moved > 0 || stats.removed > 0 {
                    tracing::info!(
                        moved = stats.moved,
                        removed = stats.removed,
                        "transcript library reconciled"
                    );
                }
                library.cleanup_stale_in_progress();
            }
            telemetry::track_at(
                &handle,
                telemetry::Detail::Launch,
                "app_started",
                Some(serde_json::json!({
                    "asr_model_tier": saved_prefs.asr_model_tier.as_str(),
                    "asr_engine": saved_prefs.asr_engine.as_str(),
                    "mt_model_tier": saved_prefs.mt_model_tier.as_str(),
                    "audio_source": saved_prefs.audio_source.as_str(),
                    "translate_engine": saved_prefs.translate_engine.as_str(),
                    "source_lang": saved_prefs.source_lang,
                    "target_lang": saved_prefs.target_lang,
                    "onboarding_done": if saved_prefs.onboarding_done { 1 } else { 0 },
                })),
            );
            if let Err(e) = overlay::init(&handle, saved_prefs.overlay, saved_prefs.overlay_geometry) {
                tracing::error!("overlay initialization failed: {e}");
            }

            if let Err(e) = tray::init(&handle) {
                tracing::error!("tray initialization failed: {e}");
            }

            if let Err(e) = shortcut::init(&handle) {
                tracing::error!("global hotkey initialization failed: {e}");
            }

            lifecycle::show_main(&handle);

            if std::env::var("AUDIOSCRIPT_SMOKE_ROUTE").is_ok() {
                let source = audio::source_from_env();
                let device = config::normalize_device(std::env::var(audio::ENV_DEVICE).ok());

                let args = serde_json::json!({
                    "device": device,
                    "source": source.as_str(),
                    "config": {
                        "translate": { "engine": "local-nmt", "sourceLang": "en" }
                    }
                });

                tracing::info!("AUDIOSCRIPT_SMOKE_ROUTE is set; starting via the real command path");

                for src in ["loopback", "mic"] {
                    match commands::route(
                        &handle,
                        "audio_devices",
                        &serde_json::json!({ "source": src }),
                    ) {
                        Ok(v) => {
                            let arr = v.as_array().cloned().unwrap_or_default();
                            let names: Vec<String> = arr
                                .iter()
                                .filter_map(|d| d["name"].as_str().map(str::to_owned))
                                .collect();
                            tracing::info!(
                                source = src,
                                count = arr.len(),
                                names = ?names,
                                "smoke: device enumeration succeeded"
                            );
                        }
                        Err(e) => {
                            tracing::error!(source = src, "smoke: device enumeration failed: {e}")
                        }
                    }
                }

                for (cmd, a) in [
                    ("app_info", serde_json::json!({})),
                    ("permission_status", serde_json::json!({})),
                    (
                        "open_system_settings",
                        serde_json::json!({ "pane": "不存在的页" }),
                    ),
                    ("prefs_get", serde_json::json!({})),
                    ("config_defaults", serde_json::json!({})),
                    ("models_list", serde_json::json!({})),
                    (
                        "prefs_set",
                        serde_json::json!({ "patch": { "theme": "dark" } }),
                    ),
                    ("autostart_get", serde_json::json!({})),
                    ("autostart_set", serde_json::json!({ "enabled": false })),
                    ("logs_export", serde_json::json!({})),
                    ("shortcuts_get", serde_json::json!({})),
                    (
                        "shortcuts_set",
                        serde_json::json!({
                            "id": "overlay.toggleVisible",
                            "accelerator": "CmdOrControl+Shift+H"
                        }),
                    ),
                    (
                        "shortcuts_set",
                        serde_json::json!({ "id": "不存在的热键", "accelerator": "CmdOrControl+Shift+H" }),
                    ),
                ] {
                    match commands::route(&handle, cmd, &a) {
                        Ok(_) => tracing::info!(cmd, "smoke: command succeeded"),
                        Err(e) => tracing::error!(cmd, "smoke: command failed: {e}"),
                    }
                }

                let after = prefs::load(&handle);
                tracing::info!(
                    theme = ?after.theme,
                    audio_source = %after.audio_source,
                    source_lang = %after.source_lang,
                    font_size = after.overlay.font_size,
                    endpoint_ms = after.endpoint.trailing_silence_ms,
                    "smoke: preferences after changing theme (other fields should match the previous state)"
                );

                match commands::route(&handle, "session_start", &args) {
                    Ok(_) => tracing::info!("smoke (real command path): session_start succeeded"),
                    Err(e) => {
                        tracing::error!("smoke (real command path): session_start failed: {e}")
                    }
                }
            }

            if std::env::var("AUDIOSCRIPT_AUTOSTART").is_ok() {
                let device = config::normalize_device(std::env::var(audio::ENV_DEVICE).ok());
                let source = audio::source_from_env();
                let translate_source = std::env::var("AUDIOSCRIPT_SOURCE_LANG")
                    .ok()
                    .filter(|v| v == "zh" || v == "en")
                    .unwrap_or_else(|| "en".into());
                tracing::info!(
                    source = source.as_str(),
                    device = ?device,
                    "AUDIOSCRIPT_AUTOSTART is set; starting transcription automatically"
                );
                match session::start(
                    &handle,
                    config::SessionConfig {
                        asr: config::AsrConfig::default(),
                        translate: config::TranslateConfig {
                            engine: std::env::var("AUDIOSCRIPT_TRANSLATE")
                                .ok()
                                .and_then(|v| config::TranslateEngine::parse(&v))
                                .unwrap_or(config::TranslateEngine::LocalNmt),
                            source_lang: translate_source.clone(),
                            ..Default::default()
                        },
                    },
                    source,
                    audio::DeviceSelection::single(device),
                    false,
                ) {
                    Ok(_) => tracing::info!("auto-start transcription succeeded"),
                    Err(e) => tracing::error!("auto-start transcription failed: {e}"),
                }
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match &event {
            tauri::RunEvent::ExitRequested { api, .. } => {
                if lifecycle::on_run_event(app, &event) {
                    api.prevent_exit();
                }
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => lifecycle::show_main(app),
            tauri::RunEvent::Exit => {
                telemetry::report_exit(app, "os");
                telemetry::flush_error_reporting(app);
            }
            _ => {}
        });
}
