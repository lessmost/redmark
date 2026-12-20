//! A single worker with one replaceable pending job. Superseding a slow Git or
//! syntax call must not start another thread, or queue every intermediate file.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

type Task = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(super) struct Latest {
    pending: Arc<Mutex<Option<Task>>>,
    wake: Option<mpsc::SyncSender<()>>,
    cancelled: Option<Arc<AtomicBool>>,
}

impl Latest {
    pub fn cancel(&mut self) {
        if let Some(flag) = self.cancelled.take() {
            flag.store(true, Ordering::Relaxed);
            self.pending.lock().unwrap().take();
        }
    }

    pub fn submit(&mut self, run: impl FnOnce(&AtomicBool) + Send + 'static) -> Arc<AtomicBool> {
        self.cancel();
        let flag = Arc::new(AtomicBool::new(false));
        self.cancelled = Some(flag.clone());
        let token = flag.clone();
        *self.pending.lock().unwrap() = Some(Box::new(move || {
            if !token.load(Ordering::Relaxed) {
                run(&token);
            }
        }));
        let wake = self.wake.get_or_insert_with(|| {
            let pending = self.pending.clone();
            let (tx, rx) = mpsc::sync_channel(1);
            std::thread::spawn(move || {
                while rx.recv().is_ok() {
                    let task = pending.lock().unwrap().take();
                    if let Some(task) = task {
                        task();
                    }
                }
            });
            tx
        });
        // A full channel means the worker will already check the latest slot.
        let _ = wake.try_send(());
        flag
    }
}

impl Drop for Latest {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn blocked_worker_skips_superseded_requests() {
        let mut worker = Latest::default();
        let (started, ready) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (done, results) = mpsc::channel();
        let timeout = Duration::from_secs(3);
        let first = worker.submit(move |cancelled| {
            started.send(()).unwrap();
            gate.recv_timeout(timeout).unwrap();
            assert!(cancelled.load(Ordering::Relaxed));
        });
        ready.recv_timeout(timeout).unwrap();
        for i in 0..100 {
            let done = done.clone();
            worker.submit(move |_| done.send(i).unwrap());
        }
        assert!(first.load(Ordering::Relaxed));
        assert!(results.try_recv().is_err());
        release.send(()).unwrap();
        assert_eq!(results.recv_timeout(timeout).unwrap(), 99);
    }
}
