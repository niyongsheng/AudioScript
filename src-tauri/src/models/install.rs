use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager};

use super::catalog::{self, CatalogEntry};
use super::disk;
use super::download;
use super::extract::{self, ExtractSpec};
use super::state::ModelState;
use super::status::{ModelJobStatus, ModelPhase};
use super::{ModelError, ModelKind, EVENT_MODEL_PROGRESS};
use crate::config::{AsrModelTier, MtModelTier};
use crate::i18n::{tf, tr, Key};
use crate::paths;

const STAGING: &str = ".staging";
const DOWNLOADS: &str = ".downloads";
const TRASH: &str = ".trash";
const SPARE: u64 = 64 * 1024 * 1024;

pub fn start_download(app: &AppHandle, model_id: &str) -> Result<String, ModelError> {
    let entry = match catalog::entry(model_id) {
        Some(entry) => entry,
        None => {
            return Err(reject(
                app,
                model_id,
                None,
                ModelError::UnknownModel(model_id.to_owned()),
            ));
        }
    };
    if !entry.downloadable {
        return Err(reject(
            app,
            model_id,
            Some(entry),
            ModelError::NotDownloadable(model_id.to_owned()),
        ));
    }
    let Some(archive) = entry.archive.as_ref() else {
        return Err(reject(
            app,
            model_id,
            Some(entry),
            ModelError::MissingDownloadInfo(entry.id.clone()),
        ));
    };
    if archive.sha256.len() != 64 || archive.size_bytes == 0 {
        return Err(reject(
            app,
            model_id,
            Some(entry),
            ModelError::MissingChecksumInfo(entry.id.clone()),
        ));
    }
    if is_installed_complete(app, entry) {
        return Err(reject(
            app,
            model_id,
            Some(entry),
            ModelError::AlreadyInstalled(model_id.to_owned()),
        ));
    }

    let state = app.state::<ModelState>();
    let Some((job_id, cancel, status)) = state.start(model_id) else {
        return Err(reject(
            app,
            model_id,
            Some(entry),
            ModelError::JobInProgress,
        ));
    };

    let app_for_thread = app.clone();
    let model_for_thread = model_id.to_owned();
    let job_for_thread = job_id.clone();
    let kind_for_thread = entry.kind.as_str().to_owned();
    let tier_for_thread = entry.tier.clone();

    let spawned = std::thread::Builder::new()
        .name("model-install".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                run_install(
                    &app_for_thread,
                    &model_for_thread,
                    &job_for_thread,
                    &cancel,
                    &status,
                )
            }));

            app_for_thread.state::<ModelState>().clear(&job_for_thread);

            let (result, error_code, http_status) = match &outcome {
                Ok(Ok(())) => ("ok", "none", 0),
                Ok(Err(ModelError::Cancelled)) => ("cancelled", "cancelled", 0),
                Ok(Err(e)) => ("failed", e.telemetry_code(), e.http_status()),
                Err(_) => ("panicked", "panicked", 0),
            };
            let duration_ms = started.elapsed().as_millis() as u64;

            match outcome {
                Ok(Ok(())) => set_phase(&app_for_thread, &status, ModelPhase::Done, None),
                Ok(Err(ModelError::Cancelled)) => {
                    cleanup_job(&app_for_thread, &job_for_thread);
                    set_phase(&app_for_thread, &status, ModelPhase::Cancelled, None)
                }
                Ok(Err(e)) => {
                    tracing::error!(model = %model_for_thread, "{e}");
                    cleanup_job(&app_for_thread, &job_for_thread);
                    set_phase(
                        &app_for_thread,
                        &status,
                        ModelPhase::Failed,
                        Some(e.to_string()),
                    )
                }
                Err(_) => {
                    cleanup_job(&app_for_thread, &job_for_thread);
                    set_phase(
                        &app_for_thread,
                        &status,
                        ModelPhase::Failed,
                        Some(tr(Key::ModelThreadPanicked).into()),
                    )
                }
            }

            track_download(
                &app_for_thread,
                DownloadEvent {
                    model: &model_for_thread,
                    kind: &kind_for_thread,
                    tier: &tier_for_thread,
                    result,
                    phase: "install",
                    error_code,
                    http_status,
                    duration_ms,
                },
            );
        });

    if let Err(e) = spawned {
        app.state::<ModelState>().clear(&job_id);
        return Err(reject(
            app,
            model_id,
            Some(entry),
            ModelError::ThreadStartFailed(tf(Key::ModelThreadStartFailed, &[&e.to_string()])),
        ));
    }

    tracing::info!(model = model_id, job = %job_id, "model download started");
    Ok(job_id)
}

struct DownloadEvent<'a> {
    model: &'a str,
    kind: &'a str,
    tier: &'a str,
    result: &'a str,
    phase: &'a str,
    error_code: &'a str,
    http_status: u16,
    duration_ms: u64,
}

fn track_download(app: &AppHandle, event: DownloadEvent<'_>) {
    crate::telemetry::track_at(
        app,
        crate::telemetry::Detail::Standard,
        "model_download",
        Some(serde_json::json!({
            "model": event.model,
            "kind": event.kind,
            "tier": event.tier,
            "result": event.result,
            "phase": event.phase,
            "error_code": event.error_code,
            "http_status": event.http_status,
            "duration_bucket": crate::telemetry::duration_bucket(event.duration_ms),
        })),
    );
}

fn reject(
    app: &AppHandle,
    model_id: &str,
    entry: Option<&CatalogEntry>,
    error: ModelError,
) -> ModelError {
    track_download(
        app,
        DownloadEvent {
            model: model_id,
            kind: entry.map_or("unknown", |e| e.kind.as_str()),
            tier: entry.map_or("unknown", |e| e.tier.as_str()),
            result: "rejected",
            phase: "precheck",
            error_code: error.telemetry_code(),
            http_status: 0,
            duration_ms: 0,
        },
    );
    error
}

fn cleanup_job(app: &AppHandle, job_id: &str) {
    let Some(root) = paths::user_models_root(app) else {
        return;
    };
    std::fs::remove_dir_all(root.join(STAGING).join(job_id)).ok();
    std::fs::remove_file(root.join(DOWNLOADS).join(format!("{job_id}.part"))).ok();
}

fn is_installed_complete(app: &AppHandle, entry: &CatalogEntry) -> bool {
    let roots = paths::search_roots(app);
    match entry.kind {
        ModelKind::Asr => AsrModelTier::parse(&entry.tier)
            .and_then(|tier| paths::locate_asr(&roots, tier).ok())
            .and_then(|resolved| paths::missing_asr_files(&resolved.path, entry).ok())
            .map(|missing| missing.is_empty())
            .unwrap_or(false),
        ModelKind::Mt => paths::locate_mt_root(&roots, entry)
            .and_then(|resolved| paths::missing_mt_files(&resolved.path, entry))
            .map(|missing| missing.is_empty())
            .unwrap_or(false),
        ModelKind::Diarization => paths::locate_diarization(&roots, entry)
            .and_then(|resolved| paths::missing_diarization_files(&resolved.path, entry))
            .map(|missing| missing.is_empty())
            .unwrap_or(false),
    }
}

fn missing_files(root: &Path, entry: &CatalogEntry) -> Result<Vec<String>, ModelError> {
    match entry.kind {
        ModelKind::Asr => paths::missing_asr_files(root, entry).map_err(ModelError::Internal),
        ModelKind::Mt => paths::missing_mt_files(root, entry).map_err(ModelError::Internal),
        ModelKind::Diarization => {
            paths::missing_diarization_files(root, entry).map_err(ModelError::Internal)
        }
    }
}

fn run_install(
    app: &AppHandle,
    model_id: &str,
    job_id: &str,
    cancel: &AtomicBool,
    status: &Mutex<ModelJobStatus>,
) -> Result<(), ModelError> {
    let entry =
        catalog::entry(model_id).ok_or_else(|| ModelError::UnknownModel(model_id.to_owned()))?;
    let archive = entry
        .archive
        .as_ref()
        .ok_or_else(|| ModelError::MissingDownloadInfo(entry.id.clone()))?;

    let user_root = paths::ensure_user_models_root(app).map_err(ModelError::Internal)?;
    let downloads = user_root.join(DOWNLOADS);
    let staging_root = user_root.join(STAGING).join(job_id);
    let payload = staging_root.join("payload");
    std::fs::create_dir_all(&downloads)?;
    std::fs::create_dir_all(&payload)?;

    let need = archive
        .size_bytes
        .saturating_add(entry.sizes.installed_bytes)
        .saturating_add(SPARE);
    if let Some(available) = disk::available_space(&user_root) {
        if available < need {
            return Err(ModelError::DiskSpace { need, available });
        }
    }

    let part = downloads.join(format!("{job_id}.part"));
    let result = download::download_verified(
        &archive.url,
        &archive.sha256,
        archive.size_bytes,
        &part,
        cancel,
        |received, total| update_download(app, status, received, total),
    );

    if let Err(e) = result {
        discard_staging(&part, &staging_root);
        return Err(e);
    }

    set_phase(app, status, ModelPhase::Verifying, None);
    set_phase(app, status, ModelPhase::Extracting, None);

    if let Err(e) = (|| -> Result<(), ModelError> {
        let spec = ExtractSpec::from_entry(entry)?;
        extract::extract_archive(&part, &spec, &payload, cancel)?;
        Ok(())
    })() {
        discard_staging(&part, &staging_root);
        return Err(e);
    }

    set_phase(app, status, ModelPhase::Validating, None);
    let missing = missing_files(&payload, entry)?;
    if !missing.is_empty() {
        discard_staging(&part, &staging_root);
        return Err(ModelError::Incomplete(missing.join(", ")));
    }

    let final_dir = user_root.join(entry.installed_dir());
    if let Some(parent) = final_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let trash_root = user_root.join(TRASH);
    std::fs::create_dir_all(&trash_root)?;
    let old = trash_root.join(format!("{job_id}-old"));
    let moved_old = if final_dir.exists() {
        std::fs::rename(&final_dir, &old).map_err(|e| {
            ModelError::Io(tf(
                Key::ModelReplaceFailed,
                &[&final_dir.display().to_string(), &e.to_string()],
            ))
        })?;
        true
    } else {
        false
    };

    if let Err(e) = std::fs::rename(&payload, &final_dir) {
        if moved_old {
            std::fs::rename(&old, &final_dir).ok();
        }
        discard_staging(&part, &staging_root);
        return Err(ModelError::Io(tf(
            Key::ModelInstallFailed,
            &[&final_dir.display().to_string(), &e.to_string()],
        )));
    }

    discard_staging(&part, &staging_root);
    if moved_old {
        std::fs::remove_dir_all(&old).ok();
    }

    tracing::info!(model = %entry.id, dir = %final_dir.display(), "model installed");
    Ok(())
}

fn discard_staging(part: &std::path::Path, staging_root: &std::path::Path) {
    std::fs::remove_file(part).ok();
    std::fs::remove_dir_all(staging_root).ok();
}

fn update_download(
    app: &AppHandle,
    status: &Mutex<ModelJobStatus>,
    received: u64,
    total: Option<u64>,
) {
    let snapshot = {
        let mut guard = status.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_downloaded(received, total);
        guard.clone()
    };
    let _ = app.emit(EVENT_MODEL_PROGRESS, snapshot);
}

fn set_phase(
    app: &AppHandle,
    status: &Mutex<ModelJobStatus>,
    phase: ModelPhase,
    error: Option<String>,
) {
    let snapshot = {
        let mut guard = status.lock().unwrap_or_else(|e| e.into_inner());
        guard.phase = phase;
        guard.error = error;
        guard.clone()
    };
    let _ = app.emit(EVENT_MODEL_PROGRESS, snapshot);
}

pub fn cancel(app: &AppHandle, job_id: &str) -> bool {
    app.state::<ModelState>().cancel(job_id)
}

pub fn remove_model(app: &AppHandle, model_id: &str) -> Result<(), ModelError> {
    let entry =
        catalog::entry(model_id).ok_or_else(|| ModelError::UnknownModel(model_id.to_owned()))?;
    if entry.bundled {
        return Err(ModelError::Bundled);
    }

    let prefs = crate::prefs::load(app);
    let selected = match entry.kind {
        ModelKind::Asr => AsrModelTier::parse(&entry.tier) == Some(prefs.asr_model_tier),
        ModelKind::Mt => MtModelTier::parse(&entry.tier) == Some(prefs.mt_model_tier),
        ModelKind::Diarization => false,
    };
    if selected {
        return Err(ModelError::Selected);
    }

    let state = app.state::<ModelState>();
    if state.is_busy() {
        return Err(ModelError::JobInProgress);
    }
    if app.state::<crate::session::SessionState>().is_running() {
        return Err(ModelError::InUse);
    }

    let roots = paths::user_models_roots(app);
    if roots.is_empty() {
        return Err(ModelError::Internal(tr(Key::ModelNoDataDir).into()));
    }
    for root in roots {
        let dir = root.join(entry.installed_dir());
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
            tracing::info!(model = %entry.id, dir = %dir.display(), "model removed");
        }
    }

    Ok(())
}

pub fn cleanup_stale(app: &AppHandle) {
    for root in paths::user_models_roots(app) {
        for name in [DOWNLOADS, STAGING, TRASH] {
            let dir = root.join(name);
            if dir.exists() {
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => {
                        tracing::debug!(path = %dir.display(), "cleaned up model temp directory")
                    }
                    Err(e) => {
                        tracing::warn!(path = %dir.display(), "failed to clean up model temp directory: {e}")
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_files_routes_to_the_right_checker() {
        let asr = catalog::entry("asr-high-accuracy").unwrap();
        let dir = std::env::temp_dir().join(format!("models-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = missing_files(&dir, asr).unwrap();
        assert!(
            missing.iter().any(|m| m.starts_with("encoder")),
            "{missing:?}"
        );

        let mt = catalog::entry("mt-base").unwrap();
        let missing = missing_files(&dir, mt).unwrap();
        assert!(
            missing.iter().any(|m| m.contains("model.bin")),
            "{missing:?}"
        );
    }
}
