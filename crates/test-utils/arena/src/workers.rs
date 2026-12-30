use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use crate::PairExecutor;

/// `WorkerSummary` describes the contiguous consumed prefix and all exclusions.
///
/// @type
#[derive(Debug, Default, PartialEq, Eq)]
pub struct WorkerSummary {
    pub consumed: usize,
    pub dispatched: usize,
    pub excluded: Vec<usize>,
    pub errors: Vec<(usize, String)>,
    pub cancelled: bool,
}

/// `DefaultPairExecutor` executes bounded windows using isolated scoped workers.
///
/// @type
pub struct DefaultPairExecutor;

impl PairExecutor for DefaultPairExecutor {
    /// @impl: PairExecutor::execute
    fn execute<T, R, W, C, S>(
        inputs: &[T],
        workers: usize,
        cancellation: &AtomicBool,
        work: W,
        mut consume: C,
        mut surplus: S,
    ) -> Result<WorkerSummary, String>
    where
        T: Sync,
        R: Send,
        W: Fn(&T) -> Result<R, String> + Sync,
        C: FnMut(&T, R) -> Result<bool, String>,
        S: FnMut(&T, Result<R, String>),
    {
        if workers == 0 {
            return Err("worker count must be positive".into());
        }

        let mut summary = WorkerSummary::default();
        let mut stopped = false;
        for start in (0..inputs.len()).step_by(workers) {
            if stopped || cancellation.load(Ordering::Acquire) {
                summary.cancelled = cancellation.load(Ordering::Acquire);
                break;
            }

            let end = inputs.len().min(start.saturating_add(workers));
            let results = thread::scope(|scope| {
                let mut handles = Vec::new();
                for input in &inputs[start..end] {
                    if cancellation.load(Ordering::Acquire) {
                        break;
                    }
                    let work = &work;
                    handles.push(scope.spawn(move || work(input)));
                }

                handles
                    .into_iter()
                    .map(|handle| {
                        handle
                            .join()
                            .unwrap_or_else(|_| Err("pair worker panicked".into()))
                    })
                    .collect::<Vec<_>>()
            });

            summary.dispatched += results.len();
            for (offset, result) in results.into_iter().enumerate() {
                let index = start + offset;
                summary.cancelled |= cancellation.load(Ordering::Acquire);
                if stopped || summary.cancelled {
                    if let Err(error) = &result {
                        summary.errors.push((index, error.clone()));
                    }
                    summary.excluded.push(index);
                    surplus(&inputs[index], result);
                    stopped = true;
                    continue;
                }

                match result {
                    Ok(value) => match consume(&inputs[index], value) {
                        Ok(keep_going) => {
                            summary.consumed += 1;
                            stopped = !keep_going;
                        }
                        Err(error) => {
                            summary.errors.push((index, error));
                            summary.excluded.push(index);
                            stopped = true;
                        }
                    },
                    Err(error) => {
                        summary.errors.push((index, error.clone()));
                        summary.excluded.push(index);
                        surplus(&inputs[index], Err(error));
                        stopped = true;
                    }
                }
            }
        }

        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Barrier, Mutex};

    use super::*;

    #[test]
    fn ordered_prefix_matches_serial_and_drains_surplus() {
        for workers in [1, 2, 4] {
            let mut consumed = Vec::new();
            let mut excluded = Vec::new();
            let report = DefaultPairExecutor::execute(
                &[0, 1, 2, 3, 4, 5],
                workers,
                &AtomicBool::new(false),
                |x| Ok(*x * 2),
                |x, result| {
                    consumed.push((*x, result));
                    Ok(*x < 2)
                },
                |x, _| excluded.push(*x),
            )
            .unwrap();
            assert_eq!(consumed, vec![(0, 0), (1, 2), (2, 4)]);
            assert_eq!(report.consumed, 3);
            assert_eq!(report.dispatched, if workers == 1 { 3 } else { 4 });
            assert_eq!(excluded.len(), report.excluded.len());
        }
    }

    #[test]
    fn forces_reordering_and_bounds_window() {
        let barrier = Barrier::new(2);
        let completion = Mutex::new(Vec::new());
        let mut ordered = Vec::new();
        let report = DefaultPairExecutor::execute(
            &[0, 1],
            2,
            &AtomicBool::new(false),
            |x| {
                if *x == 0 {
                    barrier.wait();
                } else {
                    completion.lock().unwrap().push(1);
                    barrier.wait();
                }
                Ok(*x)
            },
            |_, value| {
                ordered.push(value);
                Ok(true)
            },
            |_, _| panic!(),
        )
        .unwrap();
        assert_eq!(ordered, [0, 1]);
        assert_eq!(*completion.lock().unwrap(), [1]);
        assert_eq!(report.dispatched, 2);
    }

    #[test]
    fn errors_panics_and_cancellation_drain_without_replacement() {
        for panic_worker in [false, true] {
            let report = DefaultPairExecutor::execute(
                &[0, 1, 2],
                2,
                &AtomicBool::new(false),
                |x| {
                    if *x == 0 {
                        assert!(!panic_worker, "scripted panic");
                        return Err("scripted failure".into());
                    }
                    Ok(())
                },
                |_, _| panic!(),
                |_, _| {},
            )
            .unwrap();
            assert_eq!(report.dispatched, 2);
            assert_eq!(report.consumed, 0);
            assert_eq!(report.excluded, [0, 1]);
            assert_eq!(report.errors.len(), 1);
        }

        let cancel = AtomicBool::new(true);
        let report = DefaultPairExecutor::execute(
            &[0],
            1,
            &cancel,
            |_| -> Result<(), String> { panic!() },
            |_, _| panic!(),
            |_, _| panic!(),
        )
        .unwrap();
        assert!(report.cancelled);
        assert_eq!(report.dispatched, 0);

        cancel.store(false, Ordering::Release);
        let report = DefaultPairExecutor::execute(
            &[0, 1, 2],
            2,
            &cancel,
            |_| {
                cancel.store(true, Ordering::Release);
                Ok(())
            },
            |_, _| panic!(),
            |_, _| {},
        )
        .unwrap();
        assert!(report.cancelled);
        assert_eq!(report.consumed, 0);
        assert!(report.dispatched <= 2);
        assert_eq!(report.excluded.len(), report.dispatched);
    }
}

#[cfg(test)]
mod configuration_tests {
    use super::*;

    #[test]
    fn empty_input_zero_workers_and_consumer_error() {
        let cancellation = AtomicBool::new(false);
        let execute = |workers| {
            DefaultPairExecutor::execute(
                &[] as &[usize],
                workers,
                &cancellation,
                |_| Ok(()),
                |_, _| Ok(true),
                |_, _| {},
            )
        };
        assert!(execute(0).is_err());
        assert_eq!(execute(2).unwrap(), WorkerSummary::default());

        let mut consumed = Vec::new();
        let report = DefaultPairExecutor::execute(
            &[0, 1, 2, 3],
            2,
            &cancellation,
            |x| Ok(*x),
            |_, value| {
                consumed.push(value);
                Err("persistence failure".into())
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(consumed, [0]);
        assert_eq!(report.consumed, 0);
        assert_eq!(report.dispatched, 2);
        assert_eq!(report.excluded, [0, 1]);
        assert_eq!(report.errors, [(0, "persistence failure".into())]);
    }
}
