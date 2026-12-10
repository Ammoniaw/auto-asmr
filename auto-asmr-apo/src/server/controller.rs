//! 检查控制进程的退出。音频回调只读取后台发布的原子标志。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

#[derive(Default)]
struct Status {
    running: AtomicBool,
    stopping: AtomicBool,
}

#[derive(Default)]
pub(super) struct ControllerWatch {
    status: Arc<Status>,
    worker: OnceLock<JoinHandle<()>>,
}

impl ControllerWatch {
    pub(super) fn running(&self) -> bool {
        self.status.running.load(Ordering::Acquire)
    }

    #[cfg(not(test))]
    pub(super) fn start(&self, capture: bool) {
        use auto_asmr::apo_live::controller_is_running;
        use std::thread;
        use std::time::Duration;

        let status = self.status.clone();
        status
            .running
            .store(controller_is_running(capture), Ordering::Release);
        let worker_status = status.clone();
        let worker = thread::Builder::new()
            .name("auto-asmr APO controller".into())
            .spawn(move || {
                while !worker_status.stopping.load(Ordering::Acquire) {
                    worker_status
                        .running
                        .store(controller_is_running(capture), Ordering::Release);
                    thread::park_timeout(Duration::from_millis(100));
                }
            });
        match worker {
            Ok(worker) => {
                // Initialize serializes startup and only calls this once.
                let _ = self.worker.set(worker);
            }
            Err(_) => status.running.store(false, Ordering::Release),
        }
    }

    #[cfg(test)]
    pub(super) fn start(&self, _: bool) {
        self.status.running.store(true, Ordering::Release);
    }

    pub(super) fn stop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.status.stopping.store(true, Ordering::Release);
            worker.thread().unpark();
            let _ = worker.join();
        }
    }

    #[cfg(test)]
    pub(super) fn test_stop_signal(&self) -> impl FnOnce() {
        let status = self.status.clone();
        move || status.running.store(false, Ordering::Release)
    }
}
