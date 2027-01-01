//! IntuitiveCAD: native Windows B-Rep CAD with direct manipulation.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bodies;
mod carver;
mod copying;
mod cut_list;
mod digging;
mod edging;
mod examples;
mod export;
mod files;
mod frame_stats;
mod gpu;
mod grid;
mod hollowing;
mod kernel;
mod merger;
mod mirror_image;
mod mitring;
mod mover;
mod own_file;
mod paper;
mod pdf;
mod pivot;
mod preferences;
mod project;
mod recent;
mod redraw;
mod repeating;
mod sample_scene;
mod selection;
mod setup;
mod shape_maker;
mod sketching;
mod snap;
mod support;
mod trials;
mod ui;
mod units;
mod viewport;
mod workspace;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use winit::event_loop::EventLoop;

use crate::app::{App, AppEvent};
use crate::gpu::InitError;
use crate::kernel::protocol::KernelCommand;
use crate::kernel::worker::Kernel;
use crate::preferences::Preferences;
use crate::recent::Recent;

const DEFAULT_LOG_FILTER: &str = "warn,IntuitiveCAD=info";

fn main() -> ExitCode {
    let started = Instant::now();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_LOG_FILTER))
        .init();
    let show_stats = env::args().any(|argument| argument == "--frame-stats");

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
    let app_waker = waker.clone();
    let folder = own_folder();
    let own = |name| folder.as_ref().map(|folder| folder.join(name));
    let kernel = Kernel::start(own("Recovery"), move || {
        // This only fails once the app has closed, when there is nothing left to show.
        let _ = waker.send_event(AppEvent::KernelReady);
    })?;
    // For as long as the app is in development, there is something to try things on. It is asked for
    // first, so that the kernel works on it while the window opens.
    kernel.send(KernelCommand::StartWith(sample_scene::commands()));
    let recent = Recent::new(own("Recent.json"), env::home_dir());
    let preferences = Preferences::new(own("Preferences.json"));
    let mut app = App::new(started, show_stats, kernel, recent, preferences, app_waker);
    event_loop.run_app(&mut app)?;
    app.into_failure().map_or(Ok(()), Err)
}

/// Where to put what the app keeps for itself: with whatever else Windows has for this user alone.
fn own_folder() -> Option<PathBuf> {
    let own = env::var_os("LOCALAPPDATA").filter(|folder| !folder.is_empty())?;
    Some(PathBuf::from(own).join("IntuitiveCAD"))
}

/// A windowed program has no console, so a fatal error needs its own dialog.
fn show_failure(error: &InitError) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("IntuitiveCAD")
        .set_description(format!("IntuitiveCAD could not continue.\n\n{error}"))
        .show();
}
