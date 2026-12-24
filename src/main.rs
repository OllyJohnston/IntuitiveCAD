//! IntuitiveCAD: native Windows B-Rep CAD with direct manipulation.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bodies;
mod copying;
mod frame_stats;
mod gpu;
mod grid;
mod kernel;
mod merger;
mod mitring;
mod mover;
mod opening_scene;
mod pivot;
mod redraw;
mod selection;
mod shape_maker;
mod snap;
mod ui;
mod units;
mod viewport;
mod workspace;

use std::process::ExitCode;
use std::time::Instant;

use winit::event_loop::EventLoop;

use crate::app::{App, KernelReady};
use crate::gpu::InitError;
use crate::kernel::protocol::KernelCommand;
use crate::kernel::worker::Kernel;

const DEFAULT_LOG_FILTER: &str = "warn,IntuitiveCAD=info";

fn main() -> ExitCode {
    let started = Instant::now();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_LOG_FILTER))
        .init();
    let show_stats = std::env::args().any(|argument| argument == "--frame-stats");

    match run(started, show_stats) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            log::error!(error:%; "IntuitiveCAD stopped");
            show_failure(&error);
            ExitCode::FAILURE
        }
    }
}

fn run(started: Instant, show_stats: bool) -> Result<(), InitError> {
    let event_loop = EventLoop::with_user_event().build()?;
    let waker = event_loop.create_proxy();
    let kernel = Kernel::start(move || {
        // This only fails once the app has closed, when there is nothing left to show.
        let _ = waker.send_event(KernelReady);
    })?;
    // Asked for first, so that the kernel works on them while the window opens.
    opening_scene::commands()
        .into_iter()
        .chain([KernelCommand::StartHistory])
        .for_each(|command| kernel.send(command));
    let mut app = App::new(started, show_stats, kernel);
    event_loop.run_app(&mut app)?;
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
