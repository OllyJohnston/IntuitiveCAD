//! IntuitiveCAD: native Windows B-Rep CAD with direct manipulation.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod frame_stats;
mod gpu;
mod redraw;
mod snap;
mod ui;
mod units;
mod viewport;
mod workspace;

use std::process::ExitCode;
use std::time::Instant;

use winit::event_loop::EventLoop;

use crate::app::App;
use crate::gpu::InitError;

const DEFAULT_LOG_FILTER: &str = "warn,IntuitiveCAD=info";

fn main() -> ExitCode {
    let started = Instant::now();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_LOG_FILTER))
        .init();
    let show_stats = std::env::args().any(|argument| argument == "--frame-stats");

    match run(App::new(started, show_stats)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            log::error!(error:%; "IntuitiveCAD stopped");
            show_failure(&error);
            ExitCode::FAILURE
        }
    }
}

fn run(mut app: App) -> Result<(), InitError> {
    EventLoop::new()?.run_app(&mut app)?;
    app.into_failure().map_or(Ok(()), Err)
}

/// A windowed program has no console, so a fatal error needs its own dialog.
fn show_failure(error: &InitError) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("IntuitiveCAD")
        .set_description(format!("IntuitiveCAD could not continue.\n\n{error}"))
        .show();
}
