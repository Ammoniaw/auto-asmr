//! 只有勾选「自动切换」才启动同一 exe 的守护进程。它持有原设备快照，也是唯一改默认设备的进程。
//! 主程序主动关闭管道或被系统终止，守护进程都会读到 EOF，不依赖窗口消息、进程号或磁盘上的恢复文件。

use std::io::{self, BufRead, Read, Write};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use windows::core::{w, IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::Media::Audio::{eConsole, eMultimedia, eRender, ERole, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateMutexW, CREATE_NO_WINDOW};

pub(crate) const GUARD_ARG: &str = "--listen-route-guard";
const ROLES: [ERole; 2] = [eConsole, eMultimedia];

trait Defaults {
    fn get(&self, role: ERole) -> Result<String, String>;
    fn set(&self, role: ERole, id: &str) -> Result<(), String>;
}

// Windows 没有公开设置系统默认播放设备的 API。只使用 IPolicyConfig 的 SetDefaultEndpoint。
// 这个 IID 的 IUnknown 之后依次是 4 个格式、2 个周期、2 个共享模式、2 个属性方法。
#[repr(C)]
struct PolicyVtbl {
    base: IUnknown_Vtbl,
    unused: [usize; 10],
    set_default: unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, ERole) -> HRESULT,
}

#[repr(transparent)]
#[derive(Clone)]
struct Policy(IUnknown);

unsafe impl Interface for Policy {
    type Vtable = PolicyVtbl;
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
}

struct WindowsDefaults {
    devices: IMMDeviceEnumerator,
    policy: Policy,
}

impl WindowsDefaults {
    fn open() -> windows::core::Result<Self> {
        const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
        // 守护进程的主线程已初始化 COM，两个接口在 CoUninitialize 前释放。
        unsafe {
            Ok(Self {
                devices: CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?,
                policy: CoCreateInstance(&CLIENT, None, CLSCTX_ALL)?,
            })
        }
    }
}

impl Defaults for WindowsDefaults {
    fn get(&self, role: ERole) -> Result<String, String> {
        unsafe {
            let id = self
                .devices
                .GetDefaultAudioEndpoint(eRender, role)
                .and_then(|d| d.GetId())
                .map_err(|e| format!("无法读取默认播放设备：{e}"))?;
            let text = id.to_string().map_err(|e| e.to_string());
            CoTaskMemFree(Some(id.0.cast()));
            text
        }
    }

    fn set(&self, role: ERole, id: &str) -> Result<(), String> {
        let wide: Vec<_> = id.encode_utf16().chain([0]).collect();
        unsafe {
            (self.policy.vtable().set_default)(self.policy.as_raw(), PCWSTR(wide.as_ptr()), role)
                .ok()
                .map_err(|e| format!("无法设置默认播放设备：{e}"))
        }
    }
}

/// 两个角色在某些系统上联动，第一次写入之前就要记好两个原值。不改通信角色。
fn with_route(devices: &impl Defaults, target: &str, listen: impl FnOnce()) -> Result<(), String> {
    let old = [devices.get(eConsole)?, devices.get(eMultimedia)?];
    let start = || -> Result<(), String> {
        for role in ROLES {
            if !devices.get(role)?.eq_ignore_ascii_case(target) {
                devices.set(role, target)?;
            }
        }
        for role in ROLES {
            if !devices.get(role)?.eq_ignore_ascii_case(target) {
                return Err("系统未切换到所选虚拟声卡".into());
            }
        }
        Ok(())
    };
    let result = start();
    if result.is_ok() {
        listen();
    }
    // 第二个角色设置失败也要回滚第一个。只恢复仍指向本次虚拟声卡的角色，保留用户的手动切换。
    let mut failure = None;
    for (role, original) in ROLES.into_iter().zip(old) {
        if original.eq_ignore_ascii_case(target) {
            continue;
        }
        let restore = || -> Result<(), String> {
            if devices.get(role)?.eq_ignore_ascii_case(target) {
                devices.set(role, &original)?;
                if devices.get(role)?.eq_ignore_ascii_case(target) {
                    return Err("系统仍在使用虚拟声卡".into());
                }
            }
            Ok(())
        };
        if let Err(e) = restore() {
            failure = Some(e);
        }
    }
    if let Some(e) = failure {
        return Err(format!("未能恢复原播放设备，请在 Windows 声音设置中检查默认输出。{e}"));
    }
    result
}

fn wait_for_parent(mut input: impl Read, mut output: impl Write) {
    if writeln!(output, "OK").and_then(|_| output.flush()).is_ok() {
        // 父进程只发送一行设备 id。即使它在切换中崩溃，也会立即走恢复流程。
        let _ = input.read(&mut [0]);
    }
}

fn serve() -> Result<(), String> {
    let mut input = io::stdin().lock();
    let mut target = String::new();
    input.read_line(&mut target).map_err(|e| e.to_string())?;
    let target = target.trim();
    if !target.starts_with("{0.0.0.") || target.contains('\0') {
        return Err("播放设备 ID 无效".into());
    }
    // 持有命名对象直到恢复完成，避免两份程序相互覆盖原设备。
    let _lock = unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\auto-asmr.listen-route")).map_err(|e| e.to_string())?;
        let existing = GetLastError() == ERROR_ALREADY_EXISTS;
        let owned = OwnedHandle::from_raw_handle(handle.0);
        if existing {
            return Err("另一个收听窗口正在管理默认设备".into());
        }
        owned
    };
    let devices = WindowsDefaults::open().map_err(|e| format!("无法打开 Windows 音频策略：{e}"))?;
    with_route(&devices, target, || wait_for_parent(input, io::stdout()))
}

pub(crate) fn run_guard() {
    let result = unsafe {
        match CoInitializeEx(None, COINIT_MULTITHREADED).ok() {
            Ok(()) => {
                let result = serve();
                CoUninitialize();
                result
            }
            Err(e) => Err(e.to_string()),
        }
    };
    let _ = writeln!(io::stdout(), "{}", result.err().as_deref().unwrap_or("OK"));
}

pub(super) struct Guard {
    child: Child,
    replies: mpsc::Receiver<String>,
}

impl Guard {
    pub(super) fn start(target: &str) -> Result<Self, String> {
        let mut child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg(GUARD_ARG)
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法启动默认设备守护进程：{e}"))?;
        let out = child.stdout.take().unwrap();
        let (tx, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for line in io::BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        writeln!(child.stdin.as_mut().unwrap(), "{target}").map_err(|e| e.to_string())?;
        let guard = Self { child, replies };
        guard.reply()?;
        Ok(guard)
    }

    fn reply(&self) -> Result<(), String> {
        match self.replies.recv_timeout(Duration::from_secs(4)) {
            Ok(line) if line == "OK" => Ok(()),
            Ok(message) => Err(message),
            Err(_) => Err("默认设备守护进程未响应，请检查 Windows 默认播放设备".into()),
        }
    }

    pub(super) fn exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub(super) fn restore(mut self) -> Result<(), String> {
        drop(self.child.stdin.take());
        self.reply()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        outputs: RefCell<[String; 3]>,
        fail: Option<ERole>,
        writes: RefCell<Vec<(ERole, String)>>,
    }

    impl Defaults for Fake {
        fn get(&self, role: ERole) -> Result<String, String> {
            Ok(self.outputs.borrow()[role.0 as usize].clone())
        }

        fn set(&self, role: ERole, id: &str) -> Result<(), String> {
            if self.fail == Some(role) || id == "disconnected" {
                return Err("设备不可用".into());
            }
            self.writes.borrow_mut().push((role, id.into()));
            self.outputs.borrow_mut()[role.0 as usize] = id.into();
            Ok(())
        }
    }

    fn devices() -> Fake {
        Fake {
            outputs: RefCell::new(["headset".into(), "music".into(), "call".into()]),
            ..Fake::default()
        }
    }

    #[test]
    fn restores_each_role_without_touching_communications() {
        let d = devices();
        with_route(&d, "cable", || {
            assert_eq!(*d.outputs.borrow(), ["cable", "cable", "call"]);
        })
        .unwrap();
        assert_eq!(*d.outputs.borrow(), ["headset", "music", "call"]);
    }

    #[test]
    fn respects_manual_switch_and_preexisting_route() {
        let d = devices();
        d.outputs.borrow_mut()[0] = "CABLE".into();
        with_route(&d, "cable", || {
            d.outputs.borrow_mut()[1] = "manual".into();
        })
        .unwrap();
        assert_eq!(*d.outputs.borrow(), ["CABLE", "manual", "call"]);
        assert_eq!(d.writes.borrow().len(), 1);
    }

    #[test]
    fn partial_switch_rolls_back_before_reporting_failure() {
        let d = Fake {
            fail: Some(eMultimedia),
            ..devices()
        };
        assert!(with_route(&d, "cable", || panic!("未切换成功")).is_err());
        assert_eq!(*d.outputs.borrow(), ["headset", "music", "call"]);
    }

    #[test]
    fn missing_original_device_reports_failure_but_restores_other_role() {
        let d = devices();
        d.outputs.borrow_mut()[0] = "disconnected".into();
        let err = with_route(&d, "cable", || {}).unwrap_err();
        assert!(err.contains("未能恢复"));
        assert_eq!(*d.outputs.borrow(), ["cable", "music", "call"]);
    }

    #[test]
    fn parent_pipe_eof_restores_route_without_stop_command() {
        let (reader, writer) = io::pipe().unwrap();
        let (reply, sender) = io::pipe().unwrap();
        let worker = std::thread::spawn(move || {
            let d = devices();
            with_route(&d, "cable", || wait_for_parent(reader, sender)).unwrap();
            d.outputs.into_inner()
        });
        let mut ready = String::new();
        io::BufReader::new(reply).read_line(&mut ready).unwrap();
        assert_eq!(ready.trim(), "OK");
        assert!(!worker.is_finished());
        drop(writer);
        assert_eq!(worker.join().unwrap(), ["headset", "music", "call"]);
    }
}
