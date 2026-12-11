//! APO 生效期间对应的桌面进程。用 PID 和创建时间识别实例，进程退出后自动旁路。

use super::{publish_config_value, read_config_value, KEY};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const QUERY_AND_SYNCHRONIZE: u32 = 0x0010_0000 | 0x1000;
const WAIT_TIMEOUT: u32 = 258;
const VALUE: &str = "Controller";
const HEARTBEAT_MS: u64 = 350;
const LEASE_MS: u64 = 2_000;
static CAPTURE: Mutex<Option<Heartbeat>> = Mutex::new(None);
static RENDER: Mutex<Option<Heartbeat>> = Mutex::new(None);

#[repr(C)]
#[derive(Default)]
struct FileTime {
    low: u32,
    high: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(handle: isize) -> i32;
    fn GetProcessTimes(
        handle: isize,
        creation: *mut FileTime,
        exit: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> i32;
    fn WaitForSingleObject(handle: isize, timeout: u32) -> u32;
    fn GetTickCount64() -> u64;
}

fn key(capture: bool) -> &'static str {
    if capture {
        "SOFTWARE\\auto-asmr\\APO\\CaptureLive"
    } else {
        KEY
    }
}

fn creation_time(handle: isize) -> io::Result<u64> {
    let mut creation = FileTime::default();
    let mut exit = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    let result =
        unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((u64::from(creation.high) << 32) | u64::from(creation.low))
}

pub fn current_controller() -> Result<(u32, u64), String> {
    let process = unsafe { GetCurrentProcess() };
    creation_time(process)
        .map(|time| (std::process::id(), time))
        .map_err(|error| error.to_string())
}

pub fn set_controller_enabled(capture: bool, enabled: bool) -> Result<(), String> {
    let slot = if capture { &CAPTURE } else { &RENDER };
    let mut slot = slot.lock().map_err(|error| error.to_string())?;
    let path = key(capture);
    drop(slot.take());
    if !enabled {
        return publish_config_value(path, VALUE, "");
    }
    let (pid, creation) = current_controller()?;
    let identity = format!("{pid}:{creation}");
    publish_heartbeat(path, &identity)?;
    match Heartbeat::start(path, identity) {
        Ok(heartbeat) => {
            *slot = Some(heartbeat);
            Ok(())
        }
        Err(error) => {
            let _ = publish_config_value(path, VALUE, "");
            Err(error.to_string())
        }
    }
}

fn publish_heartbeat(path: &str, identity: &str) -> Result<(), String> {
    let now = unsafe { GetTickCount64() };
    publish_config_value(path, VALUE, &format!("{identity}:{now}"))
}

struct Heartbeat {
    alive: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Heartbeat {
    fn start(path: &'static str, identity: String) -> io::Result<Self> {
        let alive = Arc::new(AtomicBool::new(true));
        let running = Arc::clone(&alive);
        let thread = thread::Builder::new()
            .name("auto-asmr APO heartbeat".into())
            .spawn(move || {
                while running.load(Ordering::Acquire) {
                    thread::park_timeout(Duration::from_millis(HEARTBEAT_MS));
                    if !running.load(Ordering::Acquire) {
                        break;
                    }
                    let still_owner = read_config_value(path, VALUE)
                        .as_deref()
                        .and_then(|text| text.rsplit_once(':'))
                        .is_some_and(|(owner, _)| owner == identity);
                    if !still_owner || publish_heartbeat(path, &identity).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            alive,
            thread: Some(thread),
        })
    }
}

impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

pub fn controller_is_running(capture: bool) -> bool {
    active_controller(capture).is_some()
}

pub fn capture_controller_owned() -> bool {
    let Ok(identity) = current_controller() else {
        return false;
    };
    active_capture_controller() == Some(identity)
}

pub(super) fn active_capture_controller() -> Option<(u32, u64)> {
    active_controller(true)
}

pub(super) fn active_render_controller() -> Option<(u32, u64)> {
    active_controller(false)
}

fn active_controller(capture: bool) -> Option<(u32, u64)> {
    read_config_value(key(capture), VALUE)
        .as_deref()
        .and_then(active_identity)
}

fn active_identity(text: &str) -> Option<(u32, u64)> {
    let (identity, stamp) = text.rsplit_once(':')?;
    let stamp = stamp.parse::<u64>().ok()?;
    let now = unsafe { GetTickCount64() };
    if stamp > now || now - stamp > LEASE_MS {
        return None;
    }
    let (pid, creation) = identity.split_once(':')?;
    let (pid, creation) = (pid.parse::<u32>().ok()?, creation.parse::<u64>().ok()?);
    if pid == 0 || creation == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(QUERY_AND_SYNCHRONIZE, 0, pid) };
    if handle == 0 {
        // audiodg may be unable to open processes in the interactive user's session.
        // Only a recent heartbeat on the controller's ACL-protected key can keep it active.
        return (io::Error::last_os_error().raw_os_error() == Some(5)).then_some((pid, creation));
    }
    let matches = creation_time(handle).is_ok_and(|actual| actual == creation)
        && unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT;
    unsafe { CloseHandle(handle) };
    matches.then_some((pid, creation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_requires_the_exact_live_process_identity() {
        let (pid, creation) = current_controller().unwrap();
        let now = unsafe { GetTickCount64() };
        let controller_matches = |text: &str| active_identity(text) == Some((pid, creation));
        assert!(controller_matches(&format!("{pid}:{creation}:{now}")));
        assert!(!controller_matches(&format!(
            "{pid}:{}:{now}",
            creation - 1
        )));
        if now > LEASE_MS {
            assert!(!controller_matches(&format!(
                "{pid}:{creation}:{}",
                now - LEASE_MS - 1
            )));
        }
        assert!(!controller_matches(""));
        assert!(!controller_matches("0:0"));
    }
}
