use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

/// Logs to the terminal and to a daily rolling file in the app's log folder.
/// Set `RUST_LOG` to change the level, for example `RUST_LOG=debug`.
///
/// Keep the returned guard alive, or the last lines may not reach the file.
pub fn init(log_dir: &Path) -> WorkerGuard {
    let file = tracing_appender::rolling::daily(log_dir, "app.log");
    let (file_writer, guard) = tracing_appender::non_blocking(file);
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn"));

    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer())
        .with(fmt::layer().with_ansi(false).with_writer(file_writer))
        .try_init();
    guard
}
