//! A single thread owns the [`Service`]; everything else sends it closures.
//! This serialises every hardware write and keeps non-`Send` controls off the
//! async executor.

use crate::service::Service;
use std::sync::mpsc::{channel, Sender};
use std::thread;

type Job = Box<dyn FnOnce(&mut Service) + Send>;

pub struct Worker {
    tx: Sender<Job>,
}

impl Worker {
    /// `make` runs on the worker thread, so the `Service` it builds never
    /// needs to be `Send`.
    pub fn spawn<F>(make: F) -> Self
    where
        F: FnOnce() -> Service + Send + 'static,
    {
        let (tx, rx) = channel::<Job>();
        thread::Builder::new()
            .name("ideapad-controld-worker".into())
            .spawn(move || {
                let mut svc = make();
                for job in rx {
                    job(&mut svc);
                }
            })
            .expect("spawn worker thread");
        Self { tx }
    }

    /// Run `f` on the worker and wait for the result. `None` only if the worker died.
    pub fn call<T, F>(&self, f: F) -> Option<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Service) -> T + Send + 'static,
    {
        let (rtx, rrx) = channel();
        self.tx
            .send(Box::new(move |s| {
                let _ = rtx.send(f(s));
            }))
            .ok()?;
        rrx.recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use ideapad_control_core::control::{FakeRunner, PowerProfile};
    use ideapad_control_core::Sysfs;

    fn worker() -> Worker {
        Worker::spawn(|| {
            Service::new(
                Sysfs::with_root("/nonexistent"),
                vec![Box::new(PowerProfile::new(Box::new(FakeRunner::new("balanced"))))],
                None,
            )
        })
    }

    #[test]
    fn calls_run_on_worker_and_return_results() {
        let w = worker();
        assert_eq!(w.call(|s| s.get("profile").unwrap()).unwrap(), "balanced");
        w.call(|s| s.set("profile", "performance").unwrap()).unwrap();
        assert_eq!(w.call(|s| s.get("profile").unwrap()).unwrap(), "performance");
    }

    #[test]
    fn concurrent_callers_are_serialised() {
        let w = Arc::new(worker());
        let handles: Vec<_> = ["power-saver", "performance", "balanced", "performance"]
            .into_iter()
            .map(|v| {
                let w = w.clone();
                std::thread::spawn(move || w.call(move |s| s.set("profile", v).is_ok()).unwrap())
            })
            .collect();
        assert!(handles.into_iter().all(|h| h.join().unwrap()));
        // Whatever order they ran in, the final value is one of the four, never corrupt.
        let end = w.call(|s| s.get("profile").unwrap()).unwrap();
        assert!(["power-saver", "performance", "balanced"].contains(&end.as_str()));
    }
}
