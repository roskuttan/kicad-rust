//! What of the computer heavy work may use. The person chooses it once, and everything that takes
//! long keeps to it: routing, placement, simulation, copper fills.
//!
//! ```
//! use ecad_compute::{Choice, Compute};
//! use rayon::prelude::*;
//!
//! let compute = Compute::new(Choice::default());
//! let sum: u64 = compute.pool.install(|| (0..1000u64).into_par_iter().sum());
//! assert_eq!(sum, 499_500);
//! ```

use rayon::{ThreadPool, ThreadPoolBuilder};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// What the person has chosen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Choice {
    /// Processor cores. `None` leaves one free, so that the window stays quick.
    pub cores: Option<NonZeroUsize>,
}

impl Choice {
    /// The cores that will be used on this computer.
    pub fn cores_here(&self) -> usize {
        self.cores_of(cores())
    }

    fn cores_of(&self, all: usize) -> usize {
        match self.cores {
            Some(n) => n.get().min(all),
            None => all.saturating_sub(1).max(1),
        }
    }
}

/// The processor cores of this computer that programs may use.
pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get)
}

/// What work runs on. Everything in `pool.install` or `pool.spawn` keeps to the chosen cores.
#[derive(Clone, Debug)]
pub struct Compute {
    pub pool: Arc<ThreadPool>,
}

impl Compute {
    pub fn new(choice: Choice) -> Compute {
        let name = |i| format!("work {i}");
        let pool = ThreadPoolBuilder::new().num_threads(choice.cores_here()).thread_name(name);
        Compute { pool: Arc::new(pool.build().expect("threads can be started")) }
    }
}

/// Lets the window follow work that takes long, and stop it. Both sides hold on to the same one.
#[derive(Debug, Default)]
pub struct Watch {
    own: Arc<Counts>,
    whole: Option<Arc<Counts>>,
    /// Its progress does not count for the whole.
    is_quiet: bool,
}

#[derive(Debug, Default)]
struct Counts {
    stopped: AtomicBool,
    done: AtomicU32,
    total: AtomicU32,
    stage: Mutex<&'static str>,
}

impl Watch {
    /// For one of several works that run at once. Its progress counts for the whole, and it stops
    /// with the whole.
    pub fn part(&self) -> Watch {
        Watch { own: Arc::default(), whole: Some(self.own.clone()), is_quiet: false }
    }

    /// For a small step of a work that counts in other units. It stops with the whole, and nothing
    /// else.
    pub fn quiet_part(&self) -> Watch {
        Watch { is_quiet: true, ..self.part() }
    }

    /// Asks the work to end soon and to give what it has.
    pub fn stop(&self) {
        self.own.stopped.store(true, Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        let is_stopped = |c: &Arc<Counts>| c.stopped.load(Relaxed);
        is_stopped(&self.own) || self.whole.as_ref().is_some_and(is_stopped)
    }

    /// Says what the work does now, such as "placing the parts".
    pub fn begin(&self, stage: &'static str) {
        let counts = self.whole.as_ref().filter(|_| !self.is_quiet).unwrap_or(&self.own);
        *counts.stage.lock().unwrap() = stage;
    }

    /// What was said last, or nothing.
    pub fn stage(&self) -> &'static str {
        *self.own.stage.lock().unwrap()
    }

    /// Says how far the work is.
    pub fn set(&self, done: u32, total: u32) {
        let old = (self.own.done.swap(done, Relaxed), self.own.total.swap(total, Relaxed));
        if let Some(whole) = self.whole.as_ref().filter(|_| !self.is_quiet) {
            // Adding goes around at the end of the numbers, so this also takes away.
            whole.done.fetch_add(done.wrapping_sub(old.0), Relaxed);
            whole.total.fetch_add(total.wrapping_sub(old.1), Relaxed);
        }
    }

    /// How much is done, and of how much. The two may come from different moments.
    pub fn progress(&self) -> (u32, u32) {
        (self.own.done.load(Relaxed), self.own.total.load(Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_core_stays_free_unless_said_otherwise() {
        let automatic = Choice::default();
        assert_eq!([1, 2, 8].map(|all| automatic.cores_of(all)), [1, 1, 7]);
        let six = Choice { cores: NonZeroUsize::new(6) };
        // Settings may come from a larger computer.
        assert_eq!([1, 6, 8].map(|all| six.cores_of(all)), [1, 6, 6]);
        assert_eq!(Compute::new(six).pool.current_num_threads(), six.cores_here());
    }

    #[test]
    fn work_can_be_followed_and_stopped() {
        let watch = Arc::new(Watch::default());
        let (compute, own) = (Compute::new(Choice::default()), watch.clone());
        let (send, ended) = std::sync::mpsc::channel();
        compute.pool.spawn(move || {
            let mut done = 0;
            while !own.is_stopped() {
                done += 1;
                own.set(done, u32::MAX);
                std::thread::yield_now();
            }
            send.send(done).unwrap();
        });
        while watch.progress().0 < 3 {
            std::thread::yield_now();
        }
        watch.stop();
        let done = ended.recv().unwrap();
        assert_eq!(watch.progress(), (done, u32::MAX));
    }

    #[test]
    fn parts_count_for_the_whole() {
        let whole = Watch::default();
        let (a, b) = (whole.part(), whole.part());
        a.set(3, 10);
        b.set(5, 20);
        a.set(1, 10);
        assert_eq!((a.progress(), whole.progress()), ((1, 10), (6, 30)));
        b.stop();
        assert_eq!([&a, &b, &whole].map(Watch::is_stopped), [false, true, false]);
        let c = whole.quiet_part();
        c.set(7, 7);
        assert_eq!((c.progress(), whole.progress()), ((7, 7), (6, 30)));
        whole.stop();
        assert!(a.is_stopped() && c.is_stopped());
    }
}
