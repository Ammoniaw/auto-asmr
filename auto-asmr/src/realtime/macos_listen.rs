//! macOS 的「收听」：处理各应用送到默认输出设备的声音，不用虚拟声卡。
//!
//! 用 Core Audio 的进程 tap（macOS 14.2 起，`AudioHardwareCreateProcessTap`）截下默认输出设备第一条输出流里
//! 除本程序以外所有进程的声音。tap 设成「读取时静音」（`CATapMutedWhenTapped`）：本程序在读的时候原声被系统静音，
//! 不读了（停止、退出、崩溃）原声自动恢复。截下来的声音经一个只含 tap 的私有聚合设备交给 cpal 的输入流，
//! 处理后由本程序播回同一台设备；本程序自己的声音不在 tap 里，不会被再截回来，也不会被静音。
//!
//! tap 和输出用的是同一台设备的时钟，环形缓冲只需吸收两个回调之间的相位差。默认输出设备换了（插拔耳机、连蓝牙）
//! 或设备出错时，后台线程按新的默认设备重新建一遍；引擎的参数和位置读数都在 [`Shared`] 里，界面不用重新开始。

use super::{build_out, device_name, err_text, pick_config, realtime_denied, RtInfo, RtOptions};
use crate::dsp::engine::PostMode;
use crate::dsp::solo::Solo;
use crate::dsp::FS_USIZE;
use crate::live::{stereo_sink, Dropout, Proc, Pump, Shared, Source};
use crate::spsc;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use objc2::AnyThread;
use objc2_core_audio::{
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey, kAudioAggregateDeviceTapAutoStartKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey, kAudioDevicePropertyDataSource, kAudioDevicePropertyDeviceUID,
    kAudioDevicePropertyTransportType, kAudioDeviceTransportTypeBuiltIn, kAudioObjectPropertyScopeOutput,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyTranslatePIDToProcessObject,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
    kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey, AudioHardwareCreateAggregateDevice,
    AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap,
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress, AudioObjectPropertySelector,
    CATapDescription, CATapMuteBehavior,
};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType};
use objc2_foundation::{NSArray, NSNumber, NSString};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// 多久看一次默认输出设备有没有换。
const WATCH: Duration = Duration::from_millis(200);
/// 换设备时新设备可能还没就绪：最多试这么多次，每次隔 [`RETRY`]。
const REOPEN_TRIES: u32 = 12;
const RETRY: Duration = Duration::from_millis(250);
/// 还不知道有没有授权（系统正在问）时，多久查一次。
const PERMISSION_POLL: Duration = Duration::from_secs(1);

static INSTANCE: AtomicU32 = AtomicU32::new(0);

/// 系统录音（`kTCCServiceAudioCapture`）的授权状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Denied,
    /// 还没问过（第一次打开 tap 时系统会弹窗），或查不到。
    Unknown,
}

extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// 查系统录音授权。macOS 没有公开的查询接口，这里和常见的做法一样用 TCC 框架的 `TCCAccessPreflight`
/// （只查不弹窗）；查不到时当作 [`Permission::Unknown`]，照常开始，由系统在需要时询问。
pub fn capture_permission() -> Permission {
    type Preflight = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
    static PREFLIGHT: std::sync::OnceLock<Option<Preflight>> = std::sync::OnceLock::new();
    let preflight = *PREFLIGHT.get_or_init(|| unsafe {
        let handle = dlopen(c"/System/Library/PrivateFrameworks/TCC.framework/Versions/A/TCC".as_ptr(), 2 /* RTLD_NOW */);
        if handle.is_null() {
            return None;
        }
        let symbol = dlsym(handle, c"TCCAccessPreflight".as_ptr());
        (!symbol.is_null()).then(|| std::mem::transmute::<*mut c_void, Preflight>(symbol))
    });
    let Some(preflight) = preflight else { return Permission::Unknown };
    let service = CFString::from_str("kTCCServiceAudioCapture");
    match unsafe { preflight((&*service as *const CFString).cast(), std::ptr::null()) } {
        0 => Permission::Granted,
        1 => Permission::Denied,
        _ => Permission::Unknown,
    }
}

const NO_PERMISSION: &str = "没有「系统录音」权限：打开「系统设置 → 隐私与安全性 → 录屏与系统录音」，在「仅系统录音」里打开 auto-asmr，然后重新点启动";

fn address(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain }
}

/// 设备的一个 u32 属性（`output_scope`：取输出方向的，否则取全局的）。
fn device_u32(device: AudioObjectID, selector: AudioObjectPropertySelector, output_scope: bool) -> Option<u32> {
    let mut addr = address(selector);
    if output_scope {
        addr.mScope = kAudioObjectPropertyScopeOutput;
    }
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe { AudioObjectGetPropertyData(device, NonNull::from(&addr), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::from(&mut value).cast()) };
    (status == 0).then_some(value)
}

/// 是不是电脑的内置扬声器（Mac mini 的是单声道，MacBook 的两个喇叭也挨得很近）：双耳效果要戴耳机才听得出。
/// 内置的耳机口是另一台「外置耳机」设备，数据源不是内置扬声器。
fn builtin_speaker(device: AudioObjectID, name: &str) -> bool {
    const INTERNAL_SPEAKER: u32 = u32::from_be_bytes(*b"ispk");
    if device_u32(device, kAudioDevicePropertyTransportType, false) != Some(kAudioDeviceTransportTypeBuiltIn) {
        return false;
    }
    match device_u32(device, kAudioDevicePropertyDataSource, true) {
        Some(source) => source == INTERNAL_SPEAKER,
        None => name.contains("扬声器") || name.to_lowercase().contains("speaker"),
    }
}

fn system_u32(selector: AudioObjectPropertySelector, qualifier: Option<&i32>) -> Option<u32> {
    let addr = address(selector);
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let (q_size, q_ptr) = match qualifier {
        Some(q) => (std::mem::size_of::<i32>() as u32, (q as *const i32).cast::<c_void>()),
        None => (0, std::ptr::null()),
    };
    let status = unsafe {
        AudioObjectGetPropertyData(kAudioObjectSystemObject as AudioObjectID, NonNull::from(&addr), q_size, q_ptr, NonNull::from(&mut size), NonNull::from(&mut value).cast())
    };
    (status == 0 && value != 0).then_some(value)
}

/// 设备的 UID（重新插拔后不变，cpal 的设备 id 也用它）。
fn device_uid(device: AudioObjectID) -> Option<String> {
    let addr = address(kAudioDevicePropertyDeviceUID);
    let mut uid: *mut CFString = std::ptr::null_mut();
    let mut size = std::mem::size_of::<*mut CFString>() as u32;
    let status = unsafe { AudioObjectGetPropertyData(device, NonNull::from(&addr), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::from(&mut uid).cast()) };
    if status != 0 {
        return None;
    }
    // 按 Create 规则返回（+1），交给 CFRetained 释放
    let uid = unsafe { CFRetained::from_raw(NonNull::new(uid)?) };
    Some(uid.to_string())
}

/// 系统默认输出设备（对象 id 和 UID）。
fn default_output() -> Option<(AudioObjectID, String)> {
    let id = system_u32(kAudioHardwarePropertyDefaultOutputDevice, None)?;
    Some((id, device_uid(id)?))
}

/// 系统默认输出设备的 UID。
pub fn default_output_uid() -> Option<String> {
    default_output().map(|(_, uid)| uid)
}

/// 本程序在 Core Audio 里的进程对象（tap 用它把本程序排除在外）。程序开始用音频之后才有。
fn own_process_object() -> Option<AudioObjectID> {
    let pid = std::process::id() as i32;
    system_u32(kAudioHardwarePropertyTranslatePIDToProcessObject, Some(&pid))
}

/// 这台 Mac 有没有进程 tap（macOS 14.2 起）。
pub fn available() -> bool {
    objc2::runtime::AnyClass::get(c"CATapDescription").is_some()
}

fn cf_key(key: &CStr) -> CFRetained<CFString> {
    CFString::from_str(key.to_str().unwrap_or_default())
}

/// 进程 tap 和装着它的私有聚合设备。释放时先拆聚合设备再拆 tap，原声随之恢复。
struct Tap {
    tap: AudioObjectID,
    aggregate: AudioObjectID,
    /// 聚合设备的 UID（cpal 按它找到这台设备）。
    uid: String,
}

impl Tap {
    fn new(output_uid: &str, exclude: AudioObjectID) -> Result<Tap, String> {
        let n = INSTANCE.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let excluded = NSArray::from_retained_slice(&[NSNumber::new_u32(exclude)]);
        let desc = unsafe {
            CATapDescription::initExcludingProcesses_andDeviceUID_withStream(CATapDescription::alloc(), &excluded, &NSString::from_str(output_uid), 0)
        };
        unsafe {
            desc.setName(&NSString::from_str(&format!("auto-asmr listen {pid}.{n}")));
            desc.setPrivate(true);
            // 读的时候原声静音；停下来（包括程序退出）就恢复
            desc.setMuteBehavior(CATapMuteBehavior::MutedWhenTapped);
        }
        let mut tap: AudioObjectID = 0;
        let status = unsafe { AudioHardwareCreateProcessTap(Some(&desc), &mut tap) };
        if status != 0 || tap == 0 {
            return Err(format!("截取系统播放失败（AudioHardwareCreateProcessTap 返回 {status}）"));
        }
        let tap_uid = unsafe { desc.UUID().UUIDString() }.to_string();
        let uid = format!("local.auto-asmr.listen.{pid}.{n}");
        let sub_tap = CFDictionary::<CFString, CFType>::from_slices(
            &[&*cf_key(kAudioSubTapUIDKey), &*cf_key(kAudioSubTapDriftCompensationKey)],
            &[CFString::from_str(&tap_uid).as_ref(), CFBoolean::new(true).as_ref()],
        );
        let taps = CFArray::<CFDictionary<CFString, CFType>>::from_retained_objects(&[sub_tap]);
        let name = CFString::from_str("auto-asmr 收听");
        let agg_uid = CFString::from_str(&uid);
        let description = CFDictionary::<CFString, CFType>::from_slices(
            &[
                &*cf_key(kAudioAggregateDeviceNameKey),
                &*cf_key(kAudioAggregateDeviceUIDKey),
                &*cf_key(kAudioAggregateDeviceTapListKey),
                &*cf_key(kAudioAggregateDeviceTapAutoStartKey),
                &*cf_key(kAudioAggregateDeviceIsPrivateKey),
            ],
            &[name.as_ref(), agg_uid.as_ref(), taps.as_ref(), CFBoolean::new(true).as_ref(), CFBoolean::new(true).as_ref()],
        );
        let mut aggregate: AudioObjectID = 0;
        let status = unsafe { AudioHardwareCreateAggregateDevice(description.as_opaque(), NonNull::from(&mut aggregate)) };
        if status != 0 || aggregate == 0 {
            unsafe { AudioHardwareDestroyProcessTap(tap) };
            return Err(format!("截取系统播放失败（AudioHardwareCreateAggregateDevice 返回 {status}）"));
        }
        Ok(Tap { tap, aggregate, uid })
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        unsafe {
            AudioHardwareDestroyAggregateDevice(self.aggregate);
            AudioHardwareDestroyProcessTap(self.tap);
        }
    }
}

/// 截下来的声音按左右两路交给 `sink`（只有一个声道时左右相同，多于两个声道时取前两个）。
fn build_in_stereo<T>(dev: &cpal::Device, cfg: StreamConfig, mut sink: impl FnMut(&[f32], &[f32]) + Send + 'static, on_error: impl FnMut(cpal::Error) + Send + 'static) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = cfg.channels.max(1) as usize;
    let right = if ch > 1 { 1 } else { 0 };
    let (mut l, mut r): (Vec<f32>, Vec<f32>) = (Vec::with_capacity(16384), Vec::with_capacity(16384));
    dev.build_input_stream(
        cfg,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            l.clear();
            r.clear();
            for f in data.chunks_exact(ch) {
                l.push(f32::from_sample(f[0]));
                r.push(f32::from_sample(f[right]));
            }
            sink(&l, &r);
        },
        on_error,
        None,
    )
}

/// 设备报来的错误：短暂断流只计数；其余的（设备拔掉、格式变了……）交给后台线程按当前的默认设备重新开始。
fn on_stream_error(shared: Arc<Shared>, failed: Arc<AtomicBool>, input: bool) -> impl FnMut(cpal::Error) + Send + 'static {
    move |error| {
        if error.kind() == cpal::ErrorKind::Xrun {
            shared.dropout(if input { Dropout::InputDevice } else { Dropout::OutputDevice });
        } else if !realtime_denied(&error) {
            failed.store(true, Ordering::Relaxed);
        }
    }
}

/// 一次打开：默认输出设备上的输出流、tap 和它的输入流。字段按释放顺序排：先停止读取（原声恢复），再拆 tap，最后关输出。
struct Session {
    _input: cpal::Stream,
    _tap: Tap,
    _output: cpal::Stream,
    output_uid: String,
    failed: Arc<AtomicBool>,
    info: RtInfo,
}

impl Session {
    fn open(opts: &RtOptions, shared: &Arc<Shared>) -> Result<Session, String> {
        let host = cpal::host_from_id(cpal::HostId::CoreAudio).map_err(|e| e.to_string())?;
        let (output_id, output_uid) = default_output().ok_or("没有可用的输出设备")?;
        // 新的截取还没送来声音：引擎先按静音跑（见 `Pump` 的 idle），界面显示「等待播放」
        shared.in_frames.store(0, Ordering::Relaxed);
        let by_uid = |uid: &str| host.device_by_id(&cpal::DeviceId::new(cpal::HostId::CoreAudio, uid));
        let out_dev = by_uid(&output_uid).ok_or("找不到默认输出设备")?;
        let failed = Arc::new(AtomicBool::new(false));
        let mut info = RtInfo { input_name: "系统播放".into(), ..RtInfo::default() };

        // 先打开输出：本程序在 Core Audio 里有了进程对象，tap 才能把它排除在外
        let (out_cfg, out_fmt) = pick_config(&out_dev, false, opts.buffer_frames)?;
        info.output_name = device_name(&out_dev).unwrap_or_default();
        info.output_speaker = builtin_speaker(output_id, &info.output_name);
        info.out_rate = out_cfg.sample_rate;
        info.out_channels = out_cfg.channels;
        let (tx_l, rx_l) = spsc::channel(FS_USIZE); // 最多积压 1 秒
        let (tx_r, rx_r) = spsc::channel(FS_USIZE);
        // 左右声道两个声源事先建好：运行中改「立体声宽度」时音频线程里不分配内存
        let mut proc = Proc::Solo(Solo::new(shared.config(), PostMode::Realtime, 0.0).with_pair());
        let mono = info.mono_output();
        if mono {
            proc.set_mono_output();
        }
        let mut pump = Pump::with_proc(Source::StereoRing(rx_l, rx_r), proc, shared.clone(), out_cfg.sample_rate as f64);
        let fill = move |l: &mut [f32], r: &mut [f32]| pump.fill(l, r);
        let output = by_format!(out_fmt, build_out, &out_dev, out_cfg, mono, fill, shared.clone(), on_stream_error(shared.clone(), failed.clone(), false))
            .map_err(|e| err_text("打开输出设备失败（换一个缓冲大小试试）", e))?;
        output.play().map_err(|e| err_text("启动输出失败", e))?;

        let me = (0..20).find_map(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
            own_process_object()
        });
        let me = me.ok_or("Core Audio 里找不到本程序的进程，无法把自己的声音排除在外")?;
        let tap = Tap::new(&output_uid, me)?;
        // 刚建好的聚合设备过一会儿才出现在设备列表里
        let in_dev = (0..40).find_map(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
            by_uid(&tap.uid)
        });
        let in_dev = in_dev.ok_or("找不到截取系统播放用的聚合设备")?;
        let (in_cfg, in_fmt) = pick_config(&in_dev, true, opts.buffer_frames)?;
        info.in_rate = in_cfg.sample_rate;
        info.in_channels = in_cfg.channels;
        let sink = stereo_sink(in_cfg.sample_rate, tx_l, tx_r, shared.clone());
        let input = by_format!(in_fmt, build_in_stereo, &in_dev, in_cfg, sink, on_stream_error(shared.clone(), failed.clone(), true))
            .map_err(|e| err_text("截取系统播放失败", e))?;
        input.play().map_err(|e| err_text("截取系统播放失败", e))?;
        Ok(Session { _input: input, _tap: tap, _output: output, output_uid, failed, info })
    }
}

/// 收听的后台线程：打开一次 [`Session`]，之后盯着默认输出设备，换了就按新设备重新打开。
pub struct Listen {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    route: Arc<Mutex<Option<RtInfo>>>,
}

/// 停止时最多等后台线程多久。还没问过授权时，打开截取会一直等到用户回应 macOS 的询问，这时不等它：
/// 线程回来后看到停止标志，自己放掉刚打开的截取。
const STOP_WAIT: Duration = Duration::from_secs(1);

impl Listen {
    /// 开始收听：检查系统版本和授权后马上返回，由后台线程打开截取（还没问过授权时，macOS 这时弹窗询问，
    /// 打开会一直等到用户回应，所以不能放在界面线程里）。打开失败时把原因记进 `shared`，界面读到后停止。
    pub fn start(opts: RtOptions, shared: Arc<Shared>) -> Result<Listen, String> {
        if !available() {
            return Err("收听需要 macOS 14.2 或更高版本（系统从这一版起才能截取其他应用的播放）".into());
        }
        let permission = capture_permission();
        if permission == Permission::Denied {
            return Err(NO_PERMISSION.into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let route = Arc::new(Mutex::new(None));
        let thread = std::thread::Builder::new()
            .name("auto-asmr listen".into())
            .spawn({
                let (stop, route) = (stop.clone(), route.clone());
                move || run(opts, shared, stop, route, permission)
            })
            .map_err(|e| e.to_string())?;
        Ok(Listen { stop, thread: Some(thread), route })
    }

    /// 现在处理的是哪台输出设备（默认输出设备换了以后跟着变）；还在打开时为 None。
    pub fn route(&self) -> Option<RtInfo> {
        match self.route.lock() {
            Ok(g) => g.clone(),
            Err(e) => e.into_inner().clone(),
        }
    }
}

impl Drop for Listen {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let Some(t) = self.thread.take() else { return };
        let t0 = Instant::now();
        while !t.is_finished() && t0.elapsed() < STOP_WAIT {
            std::thread::sleep(Duration::from_millis(5));
        }
        if t.is_finished() {
            let _ = t.join();
        }
    }
}

fn run(opts: RtOptions, shared: Arc<Shared>, stop: Arc<AtomicBool>, route: Arc<Mutex<Option<RtInfo>>>, mut permission: Permission) {
    let publish = |info: &RtInfo| {
        if let Ok(mut g) = route.lock() {
            *g = Some(info.clone());
        }
    };
    let mut session = match Session::open(&opts, &shared) {
        Ok(s) => s,
        Err(e) => {
            shared.record_error(e);
            return;
        }
    };
    if stop.load(Ordering::Relaxed) {
        return; // 在等授权时已经停止：放掉刚打开的截取
    }
    publish(&session.info);
    let mut checked = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(WATCH);
        // 第一次用时系统会弹窗询问；用户拒绝了就停下来，让原声恢复
        if permission != Permission::Granted && checked.elapsed() >= PERMISSION_POLL {
            checked = Instant::now();
            permission = capture_permission();
            if permission == Permission::Denied {
                drop(session);
                shared.record_error(NO_PERMISSION.into());
                return;
            }
        }
        let moved = default_output_uid().is_some_and(|uid| uid != session.output_uid);
        if !moved && !session.failed.load(Ordering::Relaxed) {
            continue;
        }
        // 先放掉旧的（原声恢复），再按现在的默认输出设备重新打开
        drop(session);
        let mut tries = 0;
        session = loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            match Session::open(&opts, &shared) {
                Ok(s) if stop.load(Ordering::Relaxed) => {
                    drop(s);
                    return;
                }
                Ok(s) => break s,
                Err(e) => {
                    tries += 1;
                    if tries >= REOPEN_TRIES {
                        shared.record_error(format!("输出设备换了，没能接着收听：{e}"));
                        return;
                    }
                    std::thread::sleep(RETRY);
                }
            }
        };
        publish(&session.info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 手动运行（`cargo test --release -- --ignored tap_opens`，要有输出设备）：在默认输出设备上建 tap 和聚合设备，
    /// cpal 找得到这台聚合设备、读得到它的格式（和输出设备一样的采样率，立体声）。只建不读，不会弹系统录音授权。
    #[test]
    #[ignore]
    fn tap_opens_on_the_default_output_without_reading() {
        let host = cpal::host_from_id(cpal::HostId::CoreAudio).unwrap();
        let output_uid = default_output_uid().expect("default output");
        let by_uid = |uid: &str| host.device_by_id(&cpal::DeviceId::new(cpal::HostId::CoreAudio, uid));
        let out_dev = by_uid(&output_uid).expect("cpal finds the default output by UID");
        let out_cfg = out_dev.default_output_config().unwrap();
        // 先有一路输出，本程序才在 Core Audio 里有进程对象
        let output = out_dev.build_output_stream(out_cfg.config(), |data: &mut [f32], _: &cpal::OutputCallbackInfo| data.fill(0.0), |e| panic!("{e}"), None).unwrap();
        output.play().unwrap();
        let me = (0..50).find_map(|_| {
            std::thread::sleep(Duration::from_millis(10));
            own_process_object()
        });
        let me = me.expect("own process object");
        assert!(available());
        let tap = Tap::new(&output_uid, me).unwrap();
        let in_dev = by_uid(&tap.uid).expect("cpal lists the private aggregate");
        let in_cfg = in_dev.default_input_config().unwrap();
        println!("输出 {}：{} Hz {} 声道；tap：{} Hz {} 声道 {:?}；授权 {:?}", output_uid, out_cfg.sample_rate(), out_cfg.channels(), in_cfg.sample_rate(), in_cfg.channels(), in_cfg.sample_format(), capture_permission());
        assert_eq!(in_cfg.sample_rate(), out_cfg.sample_rate());
        assert!(in_cfg.channels() >= 1);
        let uid = tap.uid.clone();
        drop(tap);
        assert!(by_uid(&uid).is_none(), "拆掉后聚合设备应当消失");
    }
}
