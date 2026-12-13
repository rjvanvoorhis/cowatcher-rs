//! `cowatcher`: the window. On Windows it has no console; it logs to a
//! file next to the executable (`cowatcher.log`, replaced each run).
#![cfg_attr(windows, windows_subsystem = "windows")]

use adapter_player_mpv::MpvConfig;
use adapter_ui_egui::UiHandle;
use bin_client::settings;
use bin_client::start::mpv_program;
use bin_client::window;
use std::fs::File;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

/// How long closing the window waits for the session to leave the room.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);

/// Sends logs to `cowatcher.log` next to the executable (else the temp dir);
/// to nowhere if that file can't be created.
fn init_logging(exe_dir: Option<&std::path::Path>) {
    let path: PathBuf = exe_dir
        .map_or_else(std::env::temp_dir, std::path::Path::to_path_buf)
        .join("cowatcher.log");
    let builder = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_ansi(false);
    match File::create(&path) {
        Ok(file) => builder.with_writer(Mutex::new(file)).init(),
        Err(_) => builder.with_writer(std::io::sink).init(),
    }
}

fn main() -> anyhow::Result<()> {
    let exe = std::env::current_exe().ok();
    let exe_dir = exe.as_deref().and_then(std::path::Path::parent);
    init_logging(exe_dir);
    tracing::info!("cowatcher starting");

    let settings_path = settings::default_path();
    if settings_path.is_none() {
        tracing::warn!("no config folder; the server and passphrase won't be remembered");
    }
    let saved = settings_path.as_deref().and_then(|path| {
        settings::load(path)
            .inspect_err(|e| tracing::warn!("ignoring the saved settings: {e:#}"))
            .ok()
            .flatten()
    });

    let connection_open = saved.is_none();
    let mpv = MpvConfig {
        program: mpv_program(exe_dir),
        ..MpvConfig::default()
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .inspect_err(|e| tracing::error!("could not start the runtime: {e}"))?;
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let ui = UiHandle::new();
    let controller = runtime.spawn(window::control(rx, ui.clone(), mpv, settings_path));

    // Blocks until the window closes; `tx` is dropped on return, which ends `control`.
    let result = adapter_ui_egui::run(ui, tx, settings::initial_form(saved), connection_open);
    if let Err(e) = &result {
        tracing::error!("the window failed: {e}");
    }
    runtime.block_on(async {
        let _ = tokio::time::timeout(SHUTDOWN_WAIT, controller).await;
    });
    result.map_err(|e| anyhow::anyhow!("{e}"))
}
