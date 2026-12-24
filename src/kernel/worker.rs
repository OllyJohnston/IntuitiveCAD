//! Runs the kernel on a thread of its own.

use std::cell::Cell;
use std::io;
use std::iter;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::modeler::Modeler;
use super::protocol::{Answer, KernelCommand, KernelResult};

/// The app's end of the kernel. Dropping it stops the kernel after the command in hand,
/// or once the last file already asked for has been saved.
pub struct Kernel {
    commands: Option<Sender<KernelCommand>>,
    results: Receiver<Answer>,
    /// How many of the commands have no answer yet that was taken in.
    unanswered: Cell<usize>,
    closing: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Kernel {
    /// Calls `wake` from the kernel's thread each time that a result is ready.
    pub fn start(wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let work = || {
            let mut modeler = Modeler::default();
            move |command| {
                let result = modeler.execute(command);
                let past = Some(modeler.past());
                Answer { result, past }
            }
        };
        Self::run(work, wake)
    }

    /// `start_work` is called on the new thread, which nothing that it makes ever leaves.
    fn run<W: FnMut(KernelCommand) -> Answer>(
        start_work: impl FnOnce() -> W + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let (commands, inbox) = unbounded::<KernelCommand>();
        let (outbox, results) = unbounded();
        let closing = Arc::new(AtomicBool::new(false));
        let is_closing = Arc::clone(&closing);
        let thread = thread::Builder::new()
            .name("kernel".into())
            .spawn(move || {
                let mut execute = start_work();
                let mut carry_out = |command: KernelCommand| {
                    let result = carry_out(&mut execute, command);
                    if outbox.send(result).is_ok() {
                        wake();
                    }
                };
                for command in &inbox {
                    if is_closing.load(Ordering::Acquire) {
                        let rest = iter::once(command).chain(&inbox).collect();
                        still_wanted(rest).into_iter().for_each(carry_out);
                        return;
                    }
                    carry_out(command);
                }
            })?;
        Ok(Self {
            commands: Some(commands),
            results,
            unanswered: Cell::new(0),
            closing,
            thread: Some(thread),
        })
    }

    /// Queues a command and returns at once.
    pub fn send(&self, command: KernelCommand) {
        let name = command.name();
        let sent = self.commands.as_ref().map(|queue| queue.send(command));
        if !matches!(sent, Some(Ok(()))) {
            log::error!(command = name; "Kernel is not running");
            return;
        }
        self.unanswered.update(|count| count + 1);
    }

    /// Whether there is more to come of what was asked for.
    pub fn is_busy(&self) -> bool {
        self.unanswered.get() > 0
    }

    /// The results that are ready, without waiting for more.
    pub fn results(&self) -> impl Iterator<Item = Answer> {
        let results = self.results.try_iter();
        results.inspect(|_| self.unanswered.update(|count| count - 1))
    }
}

/// Carries out a command, and reports a crash like any other failure.
fn carry_out(execute: &mut impl FnMut(KernelCommand) -> Answer, command: KernelCommand) -> Answer {
    let (name, body) = (command.name(), command.body());
    let started = Instant::now();
    // A command replaces a body only once all has gone well, so one that crashes leaves nothing
    // half done.
    let result = catch_unwind(AssertUnwindSafe(|| execute(command)));
    let took = started.elapsed();
    log::debug!(command = name, took:?; "Kernel command finished");
    result.unwrap_or_else(|_| Answer {
        result: KernelResult::KernelError {
            body,
            command: name,
            message: "The shape could not be worked out.".into(),
        },
        past: None,
    })
}

/// What is left to do when the app closes: only what a file is waiting for.
fn still_wanted(mut commands: Vec<KernelCommand>) -> Vec<KernelCommand> {
    let last_file = commands.iter().rposition(KernelCommand::saves_a_file);
    commands.truncate(last_file.map_or(0, |index| index + 1));
    commands
}

impl Drop for Kernel {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Release);
        self.commands = None;
        if self
            .thread
            .take()
            .is_some_and(|thread| thread.join().is_err())
        {
            log::error!("Kernel thread crashed");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crossbeam_channel::bounded;
    use glam::{DVec3, Vec3};

    use super::super::protocol::BodyId;
    use super::*;

    const PATIENCE: Duration = Duration::from_secs(20);

    fn block(body: u32, size: f64) -> KernelCommand {
        KernelCommand::CreateBox {
            body: BodyId(body),
            min: DVec3::ZERO,
            size: DVec3::splat(size),
            color: Vec3::ONE,
        }
    }

    fn done(command: &KernelCommand) -> Answer {
        let path = command.name().into();
        Answer {
            result: KernelResult::ExportComplete { path },
            past: None,
        }
    }

    fn results(kernel: &Kernel) -> Vec<KernelResult> {
        kernel.results().map(|answer| answer.result).collect()
    }

    #[test]
    fn a_solid_made_in_the_background_wakes_the_app() {
        let (wake, woken) = unbounded();
        let kernel = Kernel::start(move || wake.send(()).expect("a listener")).expect("a thread");
        kernel.send(block(1, 20.0));
        woken.recv_timeout(PATIENCE).expect("woken");
        assert!(kernel.is_busy(), "until it is taken in");
        let answers: Vec<_> = kernel.results().collect();
        assert!(!kernel.is_busy());
        let past = answers[0].past.as_ref().expect("a history");
        assert_eq!(past.rows[0].command, block(1, 20.0));
        let results: Vec<_> = answers.into_iter().map(|answer| answer.result).collect();
        assert!(matches!(
            results[..],
            [KernelResult::MeshUpdate {
                body: BodyId(1),
                ..
            }]
        ));
    }

    #[test]
    fn slow_work_never_holds_up_the_app() {
        let (release, held) = bounded::<()>(0);
        let (wake, woken) = unbounded();
        let slow = move |command: KernelCommand| {
            held.recv().expect("released");
            done(&command)
        };
        let kernel = Kernel::run(move || slow, move || wake.send(()).expect("a listener"))
            .expect("a thread");
        // Nothing is released until all has been asked for, so this ends only if it never waits.
        for body in 0..1000 {
            kernel.send(block(body, 20.0));
            assert_eq!(kernel.results().count(), 0);
        }
        for _ in 0..1000 {
            release.send(()).expect("still working");
            woken.recv_timeout(PATIENCE).expect("woken");
        }
        assert_eq!(kernel.results().count(), 1000);
    }

    #[test]
    fn a_command_that_crashes_is_reported_and_the_next_one_still_works() {
        let (wake, woken) = unbounded();
        let mut has_crashed = false;
        let fragile = move |command: KernelCommand| {
            if !std::mem::replace(&mut has_crashed, true) {
                panic!("a mistake in the library");
            }
            done(&command)
        };
        let kernel = Kernel::run(move || fragile, move || wake.send(()).expect("a listener"))
            .expect("a thread");
        kernel.send(block(1, 20.0));
        kernel.send(block(2, 20.0));
        for _ in 0..2 {
            woken.recv_timeout(PATIENCE).expect("woken");
        }
        let results = results(&kernel);
        assert!(matches!(
            results[..],
            [
                KernelResult::KernelError {
                    body: Some(BodyId(1)),
                    command: "CreateBox",
                    ..
                },
                KernelResult::ExportComplete { .. },
            ]
        ));
    }

    /// Closes the app while the first of some commands is being worked on, and lists what was done.
    fn done_after_closing(commands: Vec<KernelCommand>) -> Vec<&'static str> {
        let (start, started) = unbounded();
        let (release, held) = unbounded::<()>();
        let (finish, finished) = unbounded();
        let work = move |command: KernelCommand| {
            start.send(()).expect("a listener");
            // Fails at once when released.
            let _ = held.recv();
            finish.send(command.name()).expect("a listener");
            done(&command)
        };
        let kernel = Kernel::run(move || work, || ()).expect("a thread");
        for command in commands {
            kernel.send(command);
        }
        started.recv_timeout(PATIENCE).expect("started");
        kernel.closing.store(true, Ordering::Release);
        drop(release);
        drop(kernel);
        finished.try_iter().collect()
    }

    #[test]
    fn closing_the_app_does_not_wait_for_work_that_nobody_will_see() {
        let commands = (0..50).map(|body| block(body, 20.0)).collect();
        assert_eq!(done_after_closing(commands), ["CreateBox"]);
    }

    #[test]
    fn closing_the_app_still_saves_the_files_asked_for() {
        let export = KernelCommand::ExportStl {
            bodies: vec![BodyId(1)],
            path: "part.stl".into(),
        };
        let commands = vec![block(0, 20.0), block(1, 20.0), export, block(2, 20.0)];
        let expected = ["CreateBox", "CreateBox", "ExportStl"];
        assert_eq!(done_after_closing(commands), expected);
    }
}
