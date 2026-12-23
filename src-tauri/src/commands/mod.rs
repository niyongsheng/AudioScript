use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

use crate::config::{
    effective_target_lang, AppRef, EndpointConfig, EndpointProfile, OverlayConfig, OverlayMode,
    Preferences, PrefsPatch, SessionConfig, TranslateEngine,
};
pub use crate::error::CmdError;
use crate::i18n::{tf, tr, Key};
use crate::{audio, monitor, overlay, permission, prefs, session, shortcut, update};

#[tauri::command]
pub async fn dispatch(app: AppHandle, name: String, args: Value) -> Result<Value, CmdError> {
    tracing::debug!(cmd = %name, "command received");
    let t0 = std::time::Instant::now();

    let out = route_async(&app, &name, &args).await;

    if let Err(e) = &out {
        tracing::warn!(cmd = %name, error = %e, "command failed");
    } else if name == "session_stop" {
        tracing::info!(ms = t0.elapsed().as_millis(), "stop command returned");
    }

    out
}

async fn run_blocking<F, R>(task: F, timeout: std::time::Duration) -> Result<R, CmdError>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("cmd-blocking".into())
        .spawn(move || {
            let _ = tx.send(task());
        })
        .map_err(|e| CmdError::Failed(tf(Key::CmdThreadStartFailed, &[&e.to_string()])))?;

    await_task(rx, timeout).await
}

async fn await_task<R>(
    rx: tokio::sync::oneshot::Receiver<R>,
    timeout: std::time::Duration,
) -> Result<R, CmdError> {
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) => Err(CmdError::Failed(tr(Key::CmdTaskPanicked).into())),
        Err(_) => Err(CmdError::Failed(tr(Key::CmdTimeout).into())),
    }
}

type CmdTask = Box<dyn FnOnce() + Send>;

struct CmdExecutors {
    quick: std::sync::mpsc::Sender<CmdTask>,
    session: std::sync::mpsc::Sender<CmdTask>,
}

static CMD_EXECUTORS: std::sync::OnceLock<CmdExecutors> = std::sync::OnceLock::new();

fn spawn_cmd_lane(name: &str) -> Result<std::sync::mpsc::Sender<CmdTask>, String> {
    let (tx, rx) = std::sync::mpsc::channel::<CmdTask>();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            while let Ok(task) = rx.recv() {
                task();
            }
        })
        .map_err(|e| format!("failed to start {name}: {e}"))?;
    Ok(tx)
}

pub fn init_executors() -> Result<(), String> {
    let quick = spawn_cmd_lane("cmd-quick")?;
    let session = spawn_cmd_lane("cmd-session")?;
    let _ = CMD_EXECUTORS.set(CmdExecutors { quick, session });
    Ok(())
}

pub(crate) fn enqueue_session(task: impl FnOnce() + Send + 'static) {
    let Some(executors) = CMD_EXECUTORS.get() else {
        tracing::warn!("command executor is not ready yet; ignoring background audio task");
        return;
    };
    let task: CmdTask = Box::new(task);
    if executors.session.send(task).is_err() {
        tracing::warn!("command executor has exited; ignoring background audio task");
    }
}

#[derive(Clone, Copy)]
enum Lane {
    Quick,
    Session,
}

async fn run_lane<F, R>(lane: Lane, task: F, timeout: std::time::Duration) -> Result<R, CmdError>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let Some(executors) = CMD_EXECUTORS.get() else {
        return run_blocking(task, timeout).await;
    };

    let sender = match lane {
        Lane::Quick => &executors.quick,
        Lane::Session => &executors.session,
    };

    let (tx, rx) = tokio::sync::oneshot::channel();
    sender
        .send(Box::new(move || {
            let _ = tx.send(task());
        }))
        .map_err(|_| CmdError::Failed(tr(Key::CmdLaneExited).into()))?;

    await_task(rx, timeout).await
}

pub async fn route_async(app: &AppHandle, name: &str, args: &Value) -> Result<Value, CmdError> {
    match name {
        "update_check" => {
            return update::check(app)
                .await
                .map(|r| json!(r))
                .map_err(CmdError::Failed)
        }
        "update_install" => {
            return update::install(app)
                .await
                .map(|version| json!({ "version": version }))
                .map_err(CmdError::Failed)
        }
        _ => {}
    }

    let plan = match name {
        "session_start" => Some((Lane::Session, std::time::Duration::from_secs(60))),
        "monitor_start" => Some((Lane::Session, std::time::Duration::from_secs(90))),
        "monitor_stop" => Some((Lane::Session, std::time::Duration::from_secs(15))),
        "library_import_audio" => Some((Lane::Session, std::time::Duration::from_secs(600))),
        "voiceprints_add" => Some((Lane::Session, std::time::Duration::from_secs(120))),
        "permission_probe_system_audio" => Some((Lane::Quick, std::time::Duration::from_secs(30))),
        "permission_request_mic" => Some((Lane::Quick, std::time::Duration::from_secs(40))),
        "models_list" => Some((Lane::Quick, std::time::Duration::from_secs(10))),
        "mac_translation_languages" => Some((Lane::Quick, std::time::Duration::from_secs(10))),
        "mac_speech_status" => Some((Lane::Quick, std::time::Duration::from_secs(20))),
        "mac_speech_request" => Some((Lane::Quick, std::time::Duration::from_secs(30))),
        "model_remove" => Some((Lane::Quick, std::time::Duration::from_secs(60))),
        "model_dir_set" => Some((Lane::Quick, std::time::Duration::from_secs(20))),
        "audio_processes" => Some((Lane::Quick, std::time::Duration::from_secs(5))),
        _ => None,
    };

    if let Some((lane, timeout)) = plan {
        let (app, name, args) = (app.clone(), name.to_string(), args.clone());
        return run_lane(lane, move || route(&app, &name, &args), timeout).await?;
    }

    route(app, name, args)
}

pub fn route(app: &AppHandle, name: &str, args: &Value) -> Result<Value, CmdError> {
    match name {
        "app_info" => Ok(app_info()),
        "frontend_error" => {
            let report: crate::telemetry::FrontendError = json_arg(args, "report")?;
            crate::telemetry::capture_frontend_error(app, report);
            Ok(json!(null))
        }
        "mac_translation_languages" => mac_translation_languages(),
        "mac_speech_status" => {
            let status = crate::asr::mac_native::status();
            tracing::info!(
                availability = crate::asr::mac_native::available(),
                authorization = %status.authorization,
                installed = ?status.installed_locales,
                "macOS system speech status"
            );
            Ok(json!(status))
        }
        "mac_speech_request" => {
            let code = crate::asr::mac_native::request_authorization(20_000);
            tracing::info!(
                authorization = code,
                "macOS system speech authorization request completed"
            );
            Ok(json!(crate::asr::mac_native::status()))
        }
        "locale_get" => Ok(json!(crate::i18n::locale().as_str())),

        "update_restart" => {
            tracing::info!("restarting to apply update");
            crate::telemetry::report_exit(app, "update");
            app.restart();
        }
        "overlay_toggle" => overlay::toggle(app)
            .map(|v| json!(v))
            .map_err(CmdError::Failed),
        "overlay_set_mode" => {
            let raw = str_arg(args, "mode")?;
            let mode = OverlayMode::parse(raw)
                .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdUnknownMode, &[raw])))?;
            overlay::set_mode(app, mode)
                .map(|m| json!(m.as_str()))
                .map_err(CmdError::Failed)
        }

        "overlay_debug" => overlay::debug_state(app).map_err(CmdError::Failed),

        "overlay_bloom_begin" => {
            let margin: u32 = json_arg(args, "margin")?;
            overlay::bloom_begin(app, margin)
                .map(|margin| json!({ "margin": margin }))
                .map_err(CmdError::Failed)
        }

        "overlay_bloom_end" => overlay::bloom_end(app)
            .map(|_| json!(null))
            .map_err(CmdError::Failed),

        "prefs_get" => Ok(json!(prefs::load(app))),

        "prefs_set" => {
            let patch: PrefsPatch = json_arg(args, "patch")?;

            patch.validate().map_err(CmdError::BadArgs)?;

            let updated = prefs::update(app, |p| patch.apply_to(p)).map_err(CmdError::Failed)?;
            crate::apply_language(app, updated.language);
            Ok(json!(updated))
        }

        "prefs_reset" => {
            let fresh = Preferences::default();
            let updated = prefs::update(app, |p| *p = fresh).map_err(CmdError::Failed)?;
            crate::apply_language(app, updated.language);
            Ok(json!(updated))
        }

        "permission_status" => Ok(json!(permission::snapshot())),

        "permission_request_mic" => permission::request_mic()
            .map(|r| json!(r))
            .map_err(CmdError::Failed),

        "permission_probe_system_audio" => {
            if app.state::<session::SessionState>().is_running() {
                return Err(CmdError::Failed(tr(Key::CmdProbeWhileCapturing).into()));
            }
            monitor::stop(app);
            Ok(json!(permission::probe_system_audio(app)))
        }

        "open_system_settings" => {
            let pane = args
                .get("pane")
                .and_then(Value::as_str)
                .unwrap_or("systemAudio");
            #[cfg(target_os = "macos")]
            {
                let url = permission::settings_url(pane)
                    .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdUnknownPane, &[pane])))?;
                if let Err(e) = std::process::Command::new("open").arg(url).spawn() {
                    tracing::warn!(pane, "failed to open system settings pane directly (URI scheme may have changed): {e}");
                }
            }
            #[cfg(target_os = "windows")]
            if let Err(e) = std::process::Command::new("explorer.exe")
                .arg(permission::windows_settings_uri(pane))
                .spawn()
            {
                tracing::warn!(pane, "failed to open system settings pane: {e}");
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let _ = pane;
            Ok(json!(null))
        }

        "open_repo" => {
            open_with_system(std::ffi::OsStr::new(REPO_URL), tr(Key::OpenWhatBrowser))?;
            Ok(json!(null))
        }

        "open_sponsor" => {
            open_with_system(std::ffi::OsStr::new(SPONSOR_URL), tr(Key::OpenWhatBrowser))?;
            Ok(json!(null))
        }

        "open_contact" => {
            open_with_system(std::ffi::OsStr::new(CONTACT_URL), tr(Key::OpenWhatLink))?;
            Ok(json!(null))
        }

        "open_url" => {
            let url = str_arg(args, "url")?;
            if !is_allowed_link(url) {
                return Err(CmdError::BadArgs(tf(Key::CmdLinkRejected, &[url])));
            }
            open_with_system(std::ffi::OsStr::new(url), tr(Key::OpenWhatLink))?;
            Ok(json!(null))
        }

        "open_friend_app" => {
            let id = str_arg(args, "id")?;
            let url = friend_link(id)
                .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdLinkRejected, &[id])))?;
            open_with_system(std::ffi::OsStr::new(url), tr(Key::OpenWhatBrowser))?;
            Ok(json!(null))
        }

        "reveal_path" => {
            let target = args
                .get("path")
                .and_then(Value::as_str)
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| app.state::<crate::log::LogDir>().0.clone());
            reveal_in_file_manager(&target)?;
            Ok(json!(null))
        }

        "logs_export" => {
            let dir = app.state::<crate::log::LogDir>().0.clone();
            let dest = export_logs(app, &dir)?;
            Ok(json!({ "path": dest.display().to_string() }))
        }

        "transcript_export" => {
            let stamp = args
                .get("stamp")
                .and_then(Value::as_str)
                .unwrap_or("export");
            let path = str_arg(args, "path")?;
            let path = export_transcript(app, stamp, std::path::Path::new(path))?;
            Ok(json!({ "path": path.display().to_string() }))
        }

        "autostart_get" => Ok(json!({
            "enabled": app.autolaunch().is_enabled().unwrap_or(false),
        })),

        "autostart_set" => {
            let on = args
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| CmdError::BadArgs(tr(Key::CmdMissingEnabled).into()))?;

            let r = if on {
                app.autolaunch().enable()
            } else {
                app.autolaunch().disable()
            };
            r.map_err(|e| CmdError::Failed(tf(Key::CmdAutostartFailed, &[&e.to_string()])))?;

            Ok(json!({
                "enabled": app.autolaunch().is_enabled().unwrap_or(false),
            }))
        }

        "models_list" => Ok(json!(crate::models::status::inspect(app))),

        "model_open_dir" => {
            let dir = crate::paths::ensure_user_models_root(app).map_err(CmdError::Failed)?;
            open_with_system(dir.as_os_str(), tr(Key::OpenWhatModelDir))?;
            Ok(json!(null))
        }

        "model_dir_set" => {
            let path = args.get("path").and_then(Value::as_str);
            Ok(json!(set_model_dir(app, path)?))
        }

        "model_download" => {
            let id = str_arg(args, "modelId")?;
            let job_id =
                crate::models::install::start_download(app, id).map_err(model_cmd_error)?;
            Ok(json!({ "jobId": job_id }))
        }

        "model_cancel" => {
            let job_id = str_arg(args, "jobId")?;
            Ok(json!({ "cancelled": crate::models::install::cancel(app, job_id) }))
        }

        "model_remove" => {
            let id = str_arg(args, "modelId")?;
            crate::models::install::remove_model(app, id).map_err(model_cmd_error)?;
            Ok(json!(crate::models::status::inspect(app)))
        }

        "model_select" => {
            let id = str_arg(args, "modelId")?;
            Ok(json!(select_model(app, id)?))
        }

        "config_defaults" => Ok(json!({
            "overlay": OverlayConfig::default(),
            "endpoint": EndpointConfig::default(),
            "endpointProfiles": {
                "interpretation": EndpointConfig::for_profile(EndpointProfile::Interpretation),
                "dictation": EndpointConfig::for_profile(EndpointProfile::Dictation),
            },
        })),

        "overlay_config_get" => Ok(json!(overlay::config(app))),

        "overlay_visible" => Ok(json!(overlay::is_visible(app))),

        "overlay_config_set" => {
            let cfg: OverlayConfig = json_arg(args, "config")?;

            let applied = overlay::set_config(app, cfg).map_err(CmdError::Failed)?;
            Ok(json!(applied))
        }

        "audio_devices" => {
            let source = args
                .get("source")
                .and_then(Value::as_str)
                .and_then(audio::AudioSourceKind::parse)
                .unwrap_or_default();
            audio::list_devices(source)
                .map(|d| json!(d))
                .map_err(|e| CmdError::Failed(e.to_string()))
        }

        "audio_processes" => audio::list_processes()
            .map(|p| json!(p))
            .map_err(|e| CmdError::Failed(e.to_string())),

        "monitor_start" => {
            let targets = args
                .get("targets")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let source = item
                                .get("source")
                                .and_then(Value::as_str)
                                .and_then(audio::AudioSourceKind::parse)?;
                            let device = item.get("device").and_then(Value::as_str);
                            let apps = match item.get("apps") {
                                None | Some(Value::Null) => Vec::new(),
                                Some(v) => serde_json::from_value::<Vec<AppRef>>(v.clone()).ok()?,
                            };
                            Some(monitor::Target::new(source, device, apps))
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for target in &targets {
                if let Some(permission) = permission::certain_denial(target.source) {
                    return Err(CmdError::Permission {
                        permission,
                        message: tr(Key::CmdMicDenied).into(),
                    });
                }
            }
            monitor::start(app, &targets).map_err(|e| match e {
                monitor::MonitorError::Audio(audio::AudioError::Permission {
                    permission,
                    message,
                }) => CmdError::Permission {
                    permission,
                    message,
                },
                other => CmdError::Failed(other.to_string()),
            })?;
            Ok(json!(null))
        }

        "monitor_stop" => {
            monitor::stop(app);
            Ok(json!(null))
        }

        "session_start" => {
            let cfg: SessionConfig = args
                .get("config")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()
                .map_err(|e| CmdError::BadArgs(tf(Key::CmdConfigParseFailed, &[&e.to_string()])))?
                .unwrap_or_default();

            let device = args
                .get("device")
                .and_then(Value::as_str)
                .map(str::to_owned);

            let source = args
                .get("source")
                .and_then(Value::as_str)
                .and_then(audio::AudioSourceKind::parse)
                .unwrap_or_default();

            let mix_mic = args
                .get("mixMicDeviceId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let mix_system = args
                .get("mixSystemDeviceId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let app_targets: Vec<AppRef> = args
                .get("appTargets")
                .filter(|v| !v.is_null())
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()
                .map_err(|e| CmdError::BadArgs(tf(Key::CmdConfigParseFailed, &[&e.to_string()])))?
                .unwrap_or_default();
            let devices = if source == audio::AudioSourceKind::Mix {
                audio::DeviceSelection::mix(mix_mic, mix_system)
            } else {
                let apps = if source == audio::AudioSourceKind::App {
                    app_targets
                } else {
                    Vec::new()
                };
                audio::DeviceSelection::single(device).with_apps(apps)
            };

            let record_audio = args
                .get("recordAudio")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut cfg = cfg;
            let prefs = prefs::load(app);
            cfg.asr.engine_type = prefs.asr_engine;
            cfg.asr.source_lang = cfg.translate.source_lang.clone();
            cfg.asr.endpoint = prefs.endpoint.sanitized();
            cfg.translate.mt_model_tier = prefs.mt_model_tier;

            tracing::info!(
                asr_engine = cfg.asr.engine_type.as_str(),
                source_lang = %cfg.translate.source_lang,
                target_lang = %effective_target_lang(
                    cfg.translate.engine,
                    cfg.translate.mt_model_tier,
                    &cfg.translate.source_lang,
                    &cfg.translate.target_lang
                ),
                zh_script = cfg.translate.zh_script.as_str(),
                engine = cfg.translate.engine.as_str(),
                trailing_silence_ms = cfg.asr.endpoint.trailing_silence_ms,
                max_utterance_ms = cfg.asr.endpoint.max_utterance_ms,
                "session config resolved (missing fields filled with defaults)"
            );

            if let Some(permission) = permission::certain_denial(source) {
                return Err(CmdError::Permission {
                    permission,
                    message: tr(Key::CmdMicDenied).into(),
                });
            }

            monitor::suspend(app);
            match session::start(app, cfg, source, devices, record_audio) {
                Ok(effective) => {
                    let saved = prefs::update(app, |p| {
                        p.apply_session(
                            source.as_str(),
                            effective.device.clone(),
                            effective.apps.clone(),
                        );
                        if source == audio::AudioSourceKind::Mix {
                            p.apply_mix_devices(
                                effective.mix_mic.clone(),
                                effective.mix_system.clone(),
                            );
                        }
                    });
                    if let Err(e) = saved {
                        tracing::error!(
                            "failed to save preferences; this change will not be remembered: {e}"
                        );
                    }
                    Ok(json!(session::TaskStatus::Capturing))
                }
                Err(e) => {
                    let handle = app.clone();
                    enqueue_session(move || monitor::resume(&handle));
                    match permission::certain_denial(source) {
                        Some(permission) => Err(CmdError::Permission {
                            permission,
                            message: e.to_string(),
                        }),
                        None => Err(e),
                    }
                }
            }
        }
        "session_stop" => session::stop(app)
            .map(|()| json!(session::TaskStatus::Ready))
            .map_err(CmdError::Failed),

        "session_snapshot" => Ok(json!(app.state::<session::SessionState>().snapshot())),

        "session_status" => Ok(json!(app.state::<session::SessionState>().info())),

        "library_list" => {
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let _ = library.reconcile();
            Ok(json!(library.list_items()))
        }

        "library_read" => {
            let id = str_arg(args, "id")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let content = library.read(id).map_err(|e| {
                CmdError::Failed(tf(Key::LibraryTranscriptMissing, &[&e.to_string()]))
            })?;
            Ok(json!({ "content": content }))
        }

        "library_search" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let _ = library.reconcile();
            Ok(json!(library.search(query)))
        }

        "library_save_markdown" => {
            let id = str_arg(args, "id")?;
            let content = str_arg(args, "content")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            library
                .save_markdown(id, content)
                .map_err(library_cmd_error)?;
            Ok(json!(null))
        }

        "library_delete" => {
            let id = str_arg(args, "id")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            library.delete(id).map_err(library_cmd_error)?;
            Ok(json!(null))
        }

        "library_update_title" => {
            let id = str_arg(args, "id")?;
            let title = str_arg(args, "title")?.trim();
            if title.is_empty() || title.contains('\n') || title.contains('\r') {
                return Err(CmdError::BadArgs(tf(Key::LibraryInvalidTitle, &[])));
            }
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            library.update_title(id, title).map_err(library_cmd_error)?;
            let _ = app.emit(crate::postprocess::EVENT_LIBRARY_UPDATED, id);
            Ok(json!(null))
        }

        "library_import_audio" => {
            let source_arg = str_arg(args, "path")?;
            let source = std::path::Path::new(source_arg);
            if !source.is_file() {
                return Err(CmdError::BadArgs(tf(
                    Key::LibraryImportSourceMissing,
                    &[source_arg],
                )));
            }
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let prefs = prefs::load(app);
            let roots = crate::paths::search_roots(app);
            let source_lang = prefs.source_lang.clone();
            crate::diarization::resolve_models(&roots)
                .map_err(|e| CmdError::Failed(tf(Key::LibraryPostprocessModelsMissing, &[&e])))?;
            crate::asr::slice::resolve_model(&roots, prefs.asr_model_tier, &source_lang)
                .map_err(|e| CmdError::Failed(tf(Key::LibraryPostprocessModelsMissing, &[&e])))?;

            let id = uuid::Uuid::new_v4().to_string();
            let temp_dir = library.in_progress_dir();
            std::fs::create_dir_all(&temp_dir).map_err(|e| {
                CmdError::Failed(tf(Key::LibraryOperationFailed, &[&e.to_string()]))
            })?;
            let temp_wav = temp_dir.join(format!("{id}.wav"));
            let samples = match crate::audio::import::decode_to_16k_mono(source) {
                Ok(samples) => samples,
                Err(e) => {
                    let _ = std::fs::remove_file(&temp_wav);
                    return Err(CmdError::Failed(e));
                }
            };
            if let Err(e) = crate::audio::import::write_wav_pcm16(&temp_wav, &samples) {
                let _ = std::fs::remove_file(&temp_wav);
                return Err(CmdError::Failed(tf(Key::LibraryOperationFailed, &[&e])));
            }
            let duration_ms = (samples.len() as u64 * 1000) / crate::asr::TARGET_SAMPLE_RATE as u64;
            drop(samples);

            let fallback_title = crate::library::session_title_now();
            let title = source
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::trim)
                .filter(|stem| !stem.is_empty())
                .unwrap_or(&fallback_title)
                .to_owned();
            let target_lang = effective_target_lang(
                prefs.translate_engine,
                prefs.mt_model_tier,
                &source_lang,
                &prefs.target_lang,
            );
            let translate_enabled = prefs.translate_engine != TranslateEngine::Off;
            let target_language = if translate_enabled
                && crate::config::base_lang(&target_lang) != crate::config::base_lang(&source_lang)
            {
                Some(target_lang.to_owned())
            } else {
                None
            };
            let meta = crate::transcript::MarkdownMeta {
                id: id.clone(),
                date: crate::library::now_iso8601(),
                title,
                duration_ms,
                language: source_lang,
                target_language,
                audio_source: Some("file".to_owned()),
                asr_engine: Some("local-streaming".to_owned()),
                translate_engine: Some(prefs.translate_engine.as_str().to_owned()),
            };
            let markdown_path = library
                .create(&meta, &[])
                .map_err(|e| CmdError::Failed(tf(Key::LibraryOperationFailed, &[&e])))?;
            let audio_relative = match library.attach_audio(&id, &temp_wav) {
                Ok(relative) => relative,
                Err(e) => {
                    let _ = std::fs::remove_file(&markdown_path);
                    let _ = std::fs::remove_file(&temp_wav);
                    return Err(CmdError::Failed(tf(Key::LibraryOperationFailed, &[&e])));
                }
            };
            library
                .mark_postprocess_pending(&id, true)
                .map_err(library_cmd_error)?;
            let audio_path = library.folder().join(audio_relative);
            crate::postprocess::submit(crate::postprocess::PostJob {
                library: library.clone(),
                meta,
                audio: Some(audio_path),
                remember_voices: true,
                speaker_count: prefs.speaker_count,
                snapshot: None,
            });
            tracing::info!(
                id = %id,
                source = %source.display(),
                duration_ms,
                "local audio imported for meeting transcription"
            );
            Ok(json!({ "id": id }))
        }

        "library_postprocess" => {
            let id = str_arg(args, "id")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let index = library.load_index();
            let entry = index
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .ok_or_else(|| CmdError::BadArgs(tf(Key::LibraryTranscriptMissing, &[id])))?;
            let audio_relative = entry
                .audio
                .clone()
                .ok_or_else(|| CmdError::BadArgs(tf(Key::LibraryPostprocessAudioMissing, &[])))?;
            let audio_path = library.folder().join(audio_relative);
            if !audio_path.is_file() {
                return Err(CmdError::BadArgs(tf(
                    Key::LibraryPostprocessAudioMissing,
                    &[],
                )));
            }
            let snapshot = library.read_postprocess_snapshot(id).ok();
            let meta = match &snapshot {
                Some(snapshot) => snapshot.meta.clone(),
                None => library.meta(id).map_err(library_cmd_error)?,
            };
            let prefs = prefs::load(app);
            let source_lang = if meta.language.trim().is_empty() {
                prefs.source_lang.clone()
            } else {
                meta.language.clone()
            };
            let roots = crate::paths::search_roots(app);
            crate::diarization::resolve_models(&roots)
                .map_err(|e| CmdError::Failed(tf(Key::LibraryPostprocessModelsMissing, &[&e])))?;
            crate::asr::slice::resolve_model(&roots, prefs.asr_model_tier, &source_lang)
                .map_err(|e| CmdError::Failed(tf(Key::LibraryPostprocessModelsMissing, &[&e])))?;
            let snapshot_path = snapshot
                .as_ref()
                .map(|_| library.postprocess_snapshot_path(id));
            crate::postprocess::submit(crate::postprocess::PostJob {
                library: library.clone(),
                meta,
                audio: Some(audio_path),
                remember_voices: true,
                speaker_count: prefs.speaker_count,
                snapshot: snapshot_path,
            });
            tracing::info!(id, "manual voice separation queued");
            Ok(json!(null))
        }

        "library_speakers" => {
            let id = str_arg(args, "id")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let speakers = library.speakers(id).map_err(library_cmd_error)?;
            Ok(json!(speakers))
        }

        "library_rename_speaker" => {
            let id = str_arg(args, "id")?;
            let label = str_arg(args, "label")?;
            let name = str_arg(args, "name")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let remember = true;
            let speakers = library
                .rename_speaker(
                    id,
                    label,
                    name,
                    remember,
                    crate::voiceprint::EMBEDDING_MODEL,
                )
                .map_err(library_cmd_error)?;
            let _ = app.emit(crate::postprocess::EVENT_LIBRARY_UPDATED, id);
            Ok(json!(speakers))
        }

        "voiceprints_list" => {
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let store = crate::voiceprint::VoicePrintStore::new(library.data_dir());
            Ok(json!(store.summaries()))
        }

        "voiceprints_add" => {
            let name = str_arg(args, "name")?;
            let source_arg = str_arg(args, "path")?;
            let source = std::path::Path::new(source_arg);
            if !source.is_file() {
                return Err(CmdError::BadArgs(tf(
                    Key::LibraryImportSourceMissing,
                    &[source_arg],
                )));
            }
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let roots = crate::paths::search_roots(app);
            let model = crate::diarization::resolve_embedding_model(&roots)
                .map_err(|e| CmdError::Failed(tf(Key::LibraryPostprocessModelsMissing, &[&e])))?;
            let samples =
                crate::audio::import::decode_to_16k_mono(source).map_err(CmdError::Failed)?;
            const MIN_SAMPLE_SECONDS: usize = 3;
            if samples.len() < crate::asr::TARGET_SAMPLE_RATE as usize * MIN_SAMPLE_SECONDS {
                return Err(CmdError::BadArgs(tr(Key::VoicePrintSampleTooShort).into()));
            }
            let embedding = crate::diarization::extract_speaker_embedding(&model, &samples)
                .map_err(|e| {
                    tracing::warn!(error = %e, "failed to extract voiceprint from audio sample");
                    CmdError::Failed(tr(Key::VoicePrintSampleUnusable).into())
                })?;
            let store = crate::voiceprint::VoicePrintStore::new(library.data_dir());
            store
                .add_manual(name, &embedding, &crate::library::now_iso8601())
                .map_err(voiceprint_cmd_error)?;
            Ok(json!(store.summaries()))
        }

        "voiceprints_rename" => {
            let id = str_arg(args, "id")?;
            let name = str_arg(args, "name")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let store = crate::voiceprint::VoicePrintStore::new(library.data_dir());
            store.rename(id, name).map_err(voiceprint_cmd_error)?;
            Ok(json!(store.summaries()))
        }

        "voiceprints_delete" => {
            let id = str_arg(args, "id")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let store = crate::voiceprint::VoicePrintStore::new(library.data_dir());
            store.delete(id).map_err(CmdError::Failed)?;
            Ok(json!(store.summaries()))
        }

        "voiceprints_delete_all" => {
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let store = crate::voiceprint::VoicePrintStore::new(library.data_dir());
            store.delete_all().map_err(CmdError::Failed)?;
            Ok(json!(store.summaries()))
        }

        "glossary_list" => {
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let store = crate::glossary::GlossaryStore::new(library.data_dir());
            Ok(json!(store.load()))
        }

        "glossary_upsert" => {
            let input: crate::glossary::GlossaryInput = json_arg(args, "term")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let store = crate::glossary::GlossaryStore::new(library.data_dir());
            store.upsert(&input).map_err(glossary_cmd_error)?;
            Ok(json!(store.load()))
        }

        "glossary_delete" => {
            let id = str_arg(args, "id")?;
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let store = crate::glossary::GlossaryStore::new(library.data_dir());
            store.delete(id).map_err(glossary_cmd_error)?;
            Ok(json!(store.load()))
        }

        "glossary_delete_all" => {
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;
            let store = crate::glossary::GlossaryStore::new(library.data_dir());
            store.delete_all().map_err(glossary_cmd_error)?;
            Ok(json!(Vec::<crate::glossary::GlossaryTerm>::new()))
        }

        "debug_dir_open" => {
            let library = crate::paths::library(app)
                .ok_or_else(|| CmdError::Failed(tf(Key::DebugDirMissing, &[])))?;
            let dir = library.debug_dir();
            std::fs::create_dir_all(&dir)
                .map_err(|e| CmdError::Failed(tf(Key::DebugDirCreateFailed, &[&e.to_string()])))?;
            reveal_in_file_manager(&dir)?;
            Ok(json!(null))
        }

        "session_clear" => {
            session::clear(app);
            Ok(json!(null))
        }

        "hotkey_failures" => Ok(json!(app.state::<shortcut::HotkeyState>().failures())),

        "shortcuts_get" => Ok(json!(shortcut::list(app))),

        "shortcuts_set" => {
            let id = str_arg(args, "id")?;
            let accelerator = str_arg(args, "accelerator")?;

            shortcut::rebind(app, id, accelerator)
                .map(|list| json!(list))
                .map_err(CmdError::Failed)
        }

        other => Err(CmdError::Unknown(other.to_string())),
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, CmdError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdMissingArg, &[key])))
}

fn json_arg<T: serde::de::DeserializeOwned>(args: &Value, key: &str) -> Result<T, CmdError> {
    let value = args
        .get(key)
        .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdMissingArg, &[key])))?;
    serde_json::from_value(value.clone())
        .map_err(|e| CmdError::BadArgs(tf(Key::CmdArgParseFailed, &[key, &e.to_string()])))
}

fn app_info() -> Value {
    json!({
        "name": "AudioScript",
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "osVersion": crate::env_info::os_version(),
        "macSpeechSupported": crate::asr::mac_native::available() == crate::asr::mac_native::AVAILABLE,
        "appAudioSupported": crate::env_info::app_audio_supported(),
        "overlayAlwaysOnTop": crate::env_info::overlay_always_on_top(),
        "mklSupported": crate::cpu::mkl_supported(),
        "analyticsTier": crate::telemetry::ANALYTICS_TIER.as_str(),
        "builtAtMs": exe_mtime_ms(),
    })
}

fn mac_translation_languages() -> Result<Value, CmdError> {
    #[cfg(target_os = "macos")]
    {
        use std::sync::OnceLock;
        use translation::LanguageAvailability;

        static CACHE: OnceLock<Vec<String>> = OnceLock::new();
        if let Some(languages) = CACHE.get() {
            return Ok(json!(languages));
        }

        let availability =
            LanguageAvailability::new().map_err(|e| CmdError::Failed(e.to_string()))?;
        let languages = availability
            .supported_languages()
            .map_err(|e| CmdError::Failed(e.to_string()))?;
        let languages = CACHE.get_or_init(|| languages);
        Ok(json!(languages))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(json!([]))
    }
}

const REPO_URL: &str = "https://github.com/niyongsheng/AudioScript";
const SITE_URL: &str = "https://audioscript.looplooptech.com/";

const SPONSOR_URL: &str = "https://ifdian.net/a/nico2026";

const CONTACT_URL: &str = "mailto:niyongsheng@Outlook.com";

const FRIEND_LINKS: [(&str, &str); 7] = [
    ("mythpen", "https://mythpen.looplooptech.com"),
    ("daydreamer", "https://daydreamer.looplooptech.com"),
    ("copycraft", "https://copycraft.looplooptech.com"),
    ("pinshell", "https://pinshell.looplooptech.com"),
    ("moler", "https://moler.looplooptech.com"),
    ("arcc", "https://niyongsheng.github.io/arcc/"),
    ("best-load", "https://github.com/niyongsheng/best-load"),
];

fn friend_link(id: &str) -> Option<&'static str> {
    FRIEND_LINKS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, url)| *url)
}

fn export_dir(app: &AppHandle) -> Result<std::path::PathBuf, CmdError> {
    app.path()
        .desktop_dir()
        .or_else(|_| app.path().home_dir())
        .map_err(|e| CmdError::Failed(tf(Key::CmdNoWritableDir, &[&e.to_string()])))
}

fn export_transcript(
    app: &AppHandle,
    stamp: &str,
    dest: &std::path::Path,
) -> Result<std::path::PathBuf, CmdError> {
    let segments = app.state::<session::SessionState>().snapshot();
    let p = prefs::load(app);
    let translate_enabled = p.translate_engine != TranslateEngine::Off;
    let target_lang = effective_target_lang(
        p.translate_engine,
        p.mt_model_tier,
        &p.source_lang,
        &p.target_lang,
    );
    let duration_ms = segments
        .iter()
        .filter(|s| s.is_persistable())
        .map(|s| s.end_ms)
        .max()
        .unwrap_or(0);
    let meta = crate::transcript::MarkdownMeta {
        id: uuid::Uuid::new_v4().to_string(),
        date: crate::library::now_iso8601(),
        title: stamp.to_owned(),
        duration_ms,
        language: p.source_lang.clone(),
        target_language: (translate_enabled
            && crate::config::base_lang(target_lang) != crate::config::base_lang(&p.source_lang))
        .then(|| target_lang.to_owned()),
        audio_source: Some(p.audio_source.clone()),
        asr_engine: Some(p.asr_engine.as_str().to_owned()),
        translate_engine: Some(p.translate_engine.as_str().to_owned()),
    };

    let mut file = dest.to_path_buf();
    if file.extension().is_none() {
        file.set_extension("md");
    }

    let md = crate::transcript::to_markdown(&segments, &meta);
    std::fs::write(&file, md).map_err(|e| {
        CmdError::Failed(tf(
            Key::CmdWriteFailed,
            &[&file.display().to_string(), &e.to_string()],
        ))
    })?;

    tracing::info!(path = %file.display(), "transcript exported");
    Ok(file)
}

fn is_allowed_link(url: &str) -> bool {
    const PREFIXES: [&str; 7] = [
        REPO_URL,
        SITE_URL,
        "https://github.com/k2-fsa/sherpa-onnx",
        "https://github.com/Helsinki-NLP/Opus-MT",
        "https://huggingface.co/Helsinki-NLP/",
        "https://www.apache.org/licenses/LICENSE-2.0",
        "https://creativecommons.org/licenses/by/4.0/",
    ];

    PREFIXES.iter().any(|prefix| {
        if prefix.ends_with('/') {
            url.starts_with(prefix)
        } else {
            url.strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        }
    })
}

fn open_with_system(target: &std::ffi::OsStr, what: &str) -> Result<(), CmdError> {
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut cmd = std::process::Command::new("explorer");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");

    cmd.arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| CmdError::Failed(tf(Key::CmdOpenFailed, &[what, &e.to_string()])))
}

fn reveal_in_file_manager(path: &std::path::Path) -> Result<(), CmdError> {
    if !path.exists() {
        return Err(CmdError::Failed(tf(
            Key::CmdPathMissing,
            &[&path.display().to_string()],
        )));
    }
    let what = tr(Key::OpenWhatFileManager);
    let failed =
        |e: std::io::Error| CmdError::Failed(tf(Key::CmdOpenFailed, &[what, &e.to_string()]));
    let is_dir = path.is_dir();
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut cmd = std::process::Command::new("open");
        if is_dir {
            cmd.arg(path);
        } else {
            cmd.arg("-R").arg(path);
        }
        cmd
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut cmd = std::process::Command::new("explorer");
        if is_dir {
            cmd.arg(path);
        } else {
            cmd.arg(format!("/select,{}", path.display()));
        }
        cmd
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let dir = if is_dir {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(dir);
        cmd
    };
    cmd.spawn().map(|_| ()).map_err(failed)
}

fn export_logs(app: &AppHandle, src: &std::path::Path) -> Result<std::path::PathBuf, CmdError> {
    let stamp = newest_log_stamp(src).unwrap_or_else(|| "unknown".into());
    let dest = export_dir(app)?.join(tf(Key::CmdLogsFolderName, &[&stamp]));
    let files = copy_logs(src, &dest)?;

    tracing::info!(from = %src.display(), to = %dest.display(), files, "logs exported");
    Ok(dest)
}

fn copy_logs(src: &std::path::Path, dest: &std::path::Path) -> Result<usize, CmdError> {
    std::fs::create_dir_all(dest).map_err(|e| {
        CmdError::Failed(tf(
            Key::CmdCreateDirFailed,
            &[&dest.display().to_string(), &e.to_string()],
        ))
    })?;

    let entries = std::fs::read_dir(src)
        .map_err(|e| CmdError::Failed(tf(Key::CmdReadLogDirFailed, &[&e.to_string()])))?;

    let mut copied = 0usize;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(name) = p.file_name() else { continue };
        std::fs::copy(&p, dest.join(name)).map_err(|e| {
            CmdError::Failed(tf(
                Key::CmdCopyFailed,
                &[&p.display().to_string(), &e.to_string()],
            ))
        })?;
        copied += 1;
    }

    if copied == 0 {
        return Err(CmdError::Failed(tf(
            Key::CmdNoLogs,
            &[&src.display().to_string()],
        )));
    }
    Ok(copied)
}

fn newest_log_stamp(dir: &std::path::Path) -> Option<String> {
    let mut stamps: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter_map(|n| {
            n.strip_prefix(crate::log::LOG_FILE_PREFIX)
                .and_then(|rest| rest.strip_prefix('.'))
                .map(str::to_owned)
        })
        .collect();
    stamps.sort();
    stamps.pop()
}

fn library_cmd_error(e: crate::library::LibraryError) -> CmdError {
    use crate::library::LibraryError as L;
    match e {
        L::NotFound(id) => CmdError::BadArgs(tf(Key::LibraryTranscriptMissing, &[&id])),
        L::InvalidId(id) => CmdError::BadArgs(tf(Key::LibraryEditInvalidId, &[&id])),
        L::UnknownSpeaker(label) => CmdError::BadArgs(tf(Key::LibraryUnknownSpeaker, &[&label])),
        L::InvalidSpeakerName(name) => {
            CmdError::BadArgs(tf(Key::LibraryInvalidSpeakerName, &[&name]))
        }
        L::Io(message) => CmdError::Failed(tf(Key::LibraryOperationFailed, &[&message])),
    }
}

fn voiceprint_cmd_error(e: crate::voiceprint::VoicePrintError) -> CmdError {
    use crate::voiceprint::VoicePrintError as V;
    match e {
        V::NotFound(id) => CmdError::BadArgs(tf(Key::VoicePrintNotFound, &[&id])),
        V::InvalidName => CmdError::BadArgs(tf(Key::VoicePrintInvalidName, &[])),
        V::DuplicateName(name) => CmdError::BadArgs(tf(Key::VoicePrintDuplicateName, &[&name])),
        V::Io(message) => CmdError::Failed(tf(Key::VoicePrintOperationFailed, &[&message])),
    }
}

fn glossary_cmd_error(e: crate::glossary::GlossaryError) -> CmdError {
    use crate::glossary::GlossaryError as G;
    match e {
        G::NotFound(id) => CmdError::BadArgs(tf(Key::GlossaryNotFound, &[&id])),
        G::Invalid(detail) => CmdError::BadArgs(tf(Key::GlossaryInvalid, &[&detail])),
        G::Duplicate(source) => CmdError::BadArgs(tf(Key::GlossaryDuplicate, &[&source])),
        G::Io(message) => CmdError::Failed(tf(Key::GlossaryOperationFailed, &[&message])),
    }
}

fn model_cmd_error(e: crate::models::ModelError) -> CmdError {
    use crate::models::ModelError as M;
    match e {
        M::UnknownModel(_)
        | M::NotDownloadable(_)
        | M::AlreadyInstalled(_)
        | M::Bundled
        | M::Selected
        | M::InUse
        | M::JobInProgress => CmdError::BadArgs(e.to_string()),
        _ => CmdError::Failed(e.to_string()),
    }
}

fn select_model(app: &AppHandle, id: &str) -> Result<crate::models::status::ModelsList, CmdError> {
    use crate::config::AsrModelTier;

    let entry = crate::models::catalog::entry(id)
        .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdUnknownModel, &[id])))?;

    let mut list = crate::models::status::inspect(app);
    let complete = list
        .asr
        .iter()
        .chain(list.mt.iter())
        .find(|m| m.id == id)
        .map(|m| m.complete)
        .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdUnknownModel, &[id])))?;
    if !complete {
        return Err(CmdError::BadArgs(tf(
            Key::CmdModelNotReady,
            &[&entry.localized_title()],
        )));
    }

    match entry.kind {
        crate::models::ModelKind::Asr => {
            let tier = AsrModelTier::parse(&entry.tier)
                .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdUnknownAsrTier, &[&entry.tier])))?;
            crate::prefs::update(app, |p| p.asr_model_tier = tier).map_err(CmdError::Failed)?;
            for m in &mut list.asr {
                m.selected = m.id == id;
            }
        }
        crate::models::ModelKind::Mt => {
            let tier = crate::config::MtModelTier::parse(&entry.tier)
                .ok_or_else(|| CmdError::BadArgs(tf(Key::CmdUnknownMtTier, &[&entry.tier])))?;
            crate::prefs::update(app, |p| p.mt_model_tier = tier).map_err(CmdError::Failed)?;
            for m in &mut list.mt {
                m.selected = m.id == id;
            }
        }
        crate::models::ModelKind::Diarization => {
            return Err(CmdError::BadArgs(tf(
                Key::CmdUnknownAsrTier,
                &[&entry.tier],
            )));
        }
    }

    tracing::info!(model = %entry.id, "model switched (takes effect on next session start)");
    Ok(list)
}

fn set_model_dir(
    app: &AppHandle,
    raw: Option<&str>,
) -> Result<crate::models::status::ModelsList, CmdError> {
    if app.state::<crate::models::state::ModelState>().is_busy() {
        return Err(CmdError::Failed(tr(Key::PathCustomDirBusy).into()));
    }

    let models_dir = match raw {
        Some(value) => Some(
            crate::paths::validate_models_dir(app, value)
                .map_err(CmdError::Failed)?
                .display()
                .to_string(),
        ),
        None => None,
    };

    crate::prefs::update(app, |p| p.models_dir = models_dir.clone()).map_err(CmdError::Failed)?;

    match &models_dir {
        Some(dir) => tracing::info!(dir = %dir, "model storage location updated"),
        None => tracing::info!("model storage location reset to default"),
    }

    Ok(crate::models::status::inspect(app))
}

fn exe_mtime_ms() -> Option<u64> {
    let exe = std::env::current_exe().ok()?;
    let mtime = std::fs::metadata(exe).ok()?.modified().ok()?;
    mtime
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("audioscript-logs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn copy_logs_copies_every_file() {
        let src = tmp("src");
        std::fs::write(src.join("audioscript.log.2026-10-15"), b"a").unwrap();
        std::fs::write(src.join("audioscript.log.2026-10-14"), b"b").unwrap();
        let dest = src.join("out");

        assert_eq!(copy_logs(&src, &dest).unwrap(), 2);
        assert!(dest.join("audioscript.log.2026-10-15").is_file());
        assert!(dest.join("audioscript.log.2026-10-14").is_file());

        std::fs::create_dir_all(src.join("sub")).unwrap();
        let dest2 = src.join("out2");
        assert_eq!(copy_logs(&src, &dest2).unwrap(), 2, "子目录不该被算进去");

        std::fs::remove_dir_all(&src).ok();
    }

    #[test]
    fn copy_logs_fails_on_empty_source_instead_of_succeeding_silently() {
        let src = tmp("empty");
        let e = copy_logs(&src, &src.join("out")).unwrap_err();
        assert!(e.to_string().contains("没有日志文件"), "{e}");
        std::fs::remove_dir_all(&src).ok();
    }

    #[test]
    fn newest_stamp_picks_the_latest_date() {
        let src = tmp("stamp");
        for d in ["2026-10-13", "2026-10-15", "2026-10-14"] {
            std::fs::write(src.join(format!("audioscript.log.{d}")), b"x").unwrap();
        }
        std::fs::write(src.join("notes.txt"), b"x").unwrap();

        assert_eq!(newest_log_stamp(&src).as_deref(), Some("2026-10-15"));
        std::fs::remove_dir_all(&src).ok();
    }

    #[test]
    fn newest_stamp_is_none_when_there_are_no_logs() {
        let src = tmp("nostamp");
        assert_eq!(newest_log_stamp(&src), None);
        std::fs::remove_dir_all(&src).ok();
    }

    #[test]
    fn only_known_links_can_be_opened() {
        assert!(is_allowed_link(
            "https://github.com/niyongsheng/AudioScript/releases/tag/v0.1.5"
        ));
        assert!(is_allowed_link(
            "https://github.com/niyongsheng/AudioScript"
        ));
        assert!(is_allowed_link(SITE_URL));
        assert!(!is_allowed_link(
            "https://niyongsheng.github.io.evil/AudioScript/"
        ));
        assert!(is_allowed_link(
            "https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models"
        ));
        assert!(is_allowed_link(
            "https://huggingface.co/Helsinki-NLP/opus-mt-en-zh"
        ));
        assert!(is_allowed_link(
            "https://creativecommons.org/licenses/by/4.0/"
        ));
        assert!(!is_allowed_link("https://github.com/niyongsheng/other"));
        assert!(!is_allowed_link(
            "https://github.com/niyongsheng/AudioScript-evil"
        ));
        assert!(!is_allowed_link(
            "https://github.com/k2-fsa/sherpa-onnx-evil"
        ));
        assert!(!is_allowed_link("https://huggingface.co/other/model"));
        assert!(!is_allowed_link(
            "http://github.com/niyongsheng/AudioScript"
        ));
        assert!(!is_allowed_link("javascript:alert(1)"));
    }

    #[test]
    fn friend_links_resolve_by_id() {
        assert_eq!(
            friend_link("daydreamer"),
            Some("https://daydreamer.looplooptech.com")
        );
        assert_eq!(
            friend_link("best-load"),
            Some("https://github.com/niyongsheng/best-load")
        );
        assert_eq!(
            friend_link("mythpen"),
            Some("https://mythpen.looplooptech.com")
        );
        assert_eq!(friend_link("unknown"), None);
        assert_eq!(friend_link("https://evil.example"), None);
    }
}
