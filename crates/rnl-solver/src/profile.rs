//! Optional observations of a solve. The caller owns the clock and any output.
//!
//! The observer goes down with the run's context ([`Cx`]), from the clock of the public entry
//! point (`Clock::profiler`). No solver result, option, budget or deadline depends on these
//! events. A disabled observer reads no extra clock.
use std::rc::Rc;

use crate::budget::Cx;
use crate::Clock;

/// A caller-owned observer. Timing must use the existing `Clock` interface. Implementations
/// should accumulate counters in memory and throttle durable checkpoints.
pub trait ProfileObserver: Clock {
    fn record(&self, event: ProfileEvent);
}

/// A shared observer supplied by `Clock::profiler`.
pub type ProfileHandle = Rc<dyn ProfileObserver>;

/// Observations, separate from the solution and the canonical solver options.
#[derive(Clone, Debug)]
pub enum ProfileEvent {
    Level { level: usize, title: String, objects: usize, facts: usize, routes: usize, options: String, hash: String },
    LevelEnd,
    Begin { category: &'static str, name: String },
    End,
    Add { name: &'static str, value: u64 },
    Max { name: &'static str, value: u64 },
    Set { name: &'static str, value: u64 },
    Text { name: &'static str, value: String },
    Checkpoint,
}

/// Whether the run has an observer: without one, no event is made, and no extra clock is read.
pub(crate) fn enabled(cx: Cx<'_>) -> bool {
    cx.observer.is_some()
}

pub(crate) fn emit(cx: Cx<'_>, event: ProfileEvent) {
    if let Some(observer) = cx.observer {
        observer.record(event);
    }
}

pub(crate) fn add(cx: Cx<'_>, name: &'static str, value: u64) {
    if enabled(cx) {
        emit(cx, ProfileEvent::Add { name, value });
    }
}

pub(crate) fn max(cx: Cx<'_>, name: &'static str, value: u64) {
    if enabled(cx) {
        emit(cx, ProfileEvent::Max { name, value });
    }
}

pub(crate) fn set(cx: Cx<'_>, name: &'static str, value: u64) {
    if enabled(cx) {
        emit(cx, ProfileEvent::Set { name, value });
    }
}

pub(crate) fn checkpoint(cx: Cx<'_>) {
    if enabled(cx) {
        emit(cx, ProfileEvent::Checkpoint);
    }
}

/// A span of the profile, ended when it is dropped; nothing without an observer.
pub(crate) struct Span<'a>(Option<&'a dyn ProfileObserver>);

pub(crate) fn span<'a>(cx: Cx<'a>, category: &'static str, name: impl Into<String>) -> Span<'a> {
    if let Some(observer) = cx.observer {
        observer.record(ProfileEvent::Begin { category, name: name.into() });
    }
    Span(cx.observer)
}

/// A span of the solver's own stages, of which the budget's observer is told too.
pub(crate) fn stage<'a>(cx: Cx<'a>, name: &'static str) -> Span<'a> {
    cx.enter(name);
    span(cx, "stage", name)
}

/// A stage within one of [`stage`], such as a step of the lines layout: the profile counts its time
/// apart from that of the stage around it, as its own stage, and the budget's observer, which knows
/// the stage around it, is not told of it.
pub(crate) fn part<'a>(cx: Cx<'a>, name: &'static str) -> Span<'a> {
    span(cx, "stage", name)
}

pub(crate) fn span_lazy<'a>(cx: Cx<'a>, category: &'static str, name: impl FnOnce() -> String) -> Span<'a> {
    if enabled(cx) {
        span(cx, category, name())
    } else {
        Span(None)
    }
}

impl Drop for Span<'_> {
    fn drop(&mut self) {
        if let Some(observer) = self.0 {
            observer.record(ProfileEvent::End);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::tests::{fact, instance, point, problem_of};
    use crate::{Clock, SolverOptions};
    use rnl_runtime::problem::{Axis, FactKind, PointRef};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[derive(Default)]
    struct Observer(RefCell<Vec<ProfileEvent>>);
    impl Clock for Observer {
        fn elapsed(&self) -> f64 {
            0.0
        }
    }
    impl ProfileObserver for Observer {
        fn record(&self, e: ProfileEvent) {
            self.0.borrow_mut().push(e);
        }
    }
    struct Ticks {
        reads: Cell<u64>,
        observer: Option<ProfileHandle>,
    }
    impl Clock for Ticks {
        fn elapsed(&self) -> f64 {
            let n = self.reads.get();
            self.reads.set(n + 1);
            n as f64
        }
        fn profiler(&self) -> Option<ProfileHandle> {
            self.observer.clone()
        }
    }

    #[test]
    fn profiling_preserves_results_hashes_and_deadline_read_sequence() {
        let mut p = problem_of(
            vec![instance(), point()],
            vec![
                fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::X, value: 4.0 }),
                fact(FactKind::Align { axis: Axis::Y, members: vec![PointRef::Origin(1), PointRef::Origin(0)] }),
                fact(FactKind::Place { at: PointRef::Origin(1), axis: Axis::Y, value: 2.5 }),
                fact(FactKind::Place { at: PointRef::Origin(1), axis: Axis::Y, value: 9.0 }),
            ],
        );
        p.version = "0.4".into();
        for limit in [None, Some(0.0), Some(2.0), Some(8.0), Some(1000.0)] {
            let options = SolverOptions { time_limit: limit, ..SolverOptions::default() };
            let plain = Ticks { reads: Cell::new(0), observer: None };
            let observer = Rc::new(Observer::default());
            let measured = Ticks { reads: Cell::new(0), observer: Some(observer.clone()) };
            let a = crate::solve_with_clock(&p, &options, &plain);
            let b = crate::solve_with_clock(&p, &options, &measured);
            assert_eq!(a, b, "limit {limit:?}");
            assert_eq!(plain.reads.get(), measured.reads.get(), "deadline reads at {limit:?}");
            let hash = rnl_runtime::problem::sig2(&p, &options.canonical());
            let ra = rnl_runtime::solution::write_record(&p, &a.solution, crate::AUTHOR, &hash);
            let rb = rnl_runtime::solution::write_record(&p, &b.solution, crate::AUTHOR, &hash);
            assert_eq!(ra.record.as_bytes(), rb.record.as_bytes());
            let events = observer.0.borrow();
            assert!(matches!(events.first(), Some(ProfileEvent::Level { hash: h, .. }) if h == &hash));
            assert!(matches!(events.last(), Some(ProfileEvent::LevelEnd)));
        }
    }
}
