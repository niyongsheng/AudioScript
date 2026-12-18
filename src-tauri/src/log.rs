use std::path::PathBuf;

use tauri::{AppHandle, Manager};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

pub const LOG_FILE_PREFIX: &str = "audioscript.log";

#[derive(Debug)]
pub struct LogGuard(#[allow(dead_code)] tracing_appender::non_blocking::WorkerGuard);

#[derive(Debug, Clone)]
pub struct LogDir(pub PathBuf);

pub fn init(app: &AppHandle) -> PathBuf {
    let fallback = std::env::temp_dir().join("audioscript-logs");

    let dir = app
        .path()
        .app_log_dir()
        .inspect_err(|e| {
            eprintln!(
                "failed to resolve log directory, falling back to {}: {e}",
                fallback.display()
            )
        })
        .unwrap_or_else(|_| fallback.clone());

    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("failed to create log directory {}: {e}", dir.display());
        return dir;
    }

    let file = tracing_appender::rolling::daily(&dir, LOG_FILE_PREFIX);
    let (writer, guard) = tracing_appender::non_blocking(file);
    app.manage(LogGuard(guard));

    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,app_lib=debug"));

    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .with_target(true);

    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(false);

    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .try_init();

    install_panic_hook();
    tracing::info!(dir = %dir.display(), "logging started");
    dir
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        tracing::error!(
            thread = thread.name().unwrap_or("unnamed"),
            "thread panicked: {info}"
        );
        default_hook(info);
    }));
}
