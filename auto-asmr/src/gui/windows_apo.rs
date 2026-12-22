//! Windows 音频端点 APO 控制。放在后台运行 PowerShell，只有修改配置时才请求管理员权限。

use super::t;
use crate::config::Saved;
use crate::dsp::mix::Voice;
use crate::dsp::params::Params;
use auto_asmr::apo_live::{self, CaptureTelemetry};
use cpal::traits::StreamTrait;
use eframe::egui;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SCRIPT: &str = "Manage-Apo.ps1";
const DLL: &str = "auto_asmr_apo.dll";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// PowerShell 自己解析脚本的 JSON。端点名可能有换行，用 NUL 分隔并显式输出 UTF-8。
const READ_STATUS: &str = r#"
    $ErrorActionPreference = 'Stop'
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    $LASTEXITCODE = 0
    $parameters = @{
        Action = $env:AUTO_ASMR_APO_STATUS_ACTION
        Target = $env:AUTO_ASMR_APO_TARGET
        Json = $true
    }
    if ($env:AUTO_ASMR_APO_DLL) { $parameters.DllPath = $env:AUTO_ASMR_APO_DLL }
    $json = & $env:AUTO_ASMR_APO_TOOL @parameters | Out-String
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $status = $json | ConvertFrom-Json
    $fields = [string[]] @(
        $status.State, $status.EndpointId, $status.EndpointName,
        $status.BoundEndpointId, $status.BoundEndpointName, $status.Registered,
        $status.Role, $status.ConflictReason, $status.RuntimeEffect, $status.RuntimeError,
        $status.InstalledDllMatches, $status.ControllerActive, $status.ControllerWritable,
        $status.RuntimeChannels, $status.CommunicationsEffect, $status.CommunicationsChannels,
        $status.CaptureSlotNeedsUpdate, $status.RenderSlotNeedsUpdate
    )
    [Console]::Write([string]::Join([char]0, $fields))
"#;

// 把数据作为环境变量交给父 PowerShell，把脚本路径、端点和 Base64 配置作为子进程参数传递。
// 不把用户的配置拼进 PowerShell 源代码。借用管理员身份运行的子进程只返回退出码。
const RUN_ELEVATED: &str = r#"
    $ErrorActionPreference = 'Stop'
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    $scriptPath = '{0}{1}{0}' -f [char]34, $env:AUTO_ASMR_APO_TOOL
    $arguments = @('-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
        '-File', $scriptPath, '-Action', $env:AUTO_ASMR_APO_ACTION, '-Target', $env:AUTO_ASMR_APO_TARGET)
    if ($env:AUTO_ASMR_APO_ACTION -in @('Start', 'Install', 'Update', 'Repair')) {
        $arguments += @('-ControllerSid', [Security.Principal.WindowsIdentity]::GetCurrent().User.Value)
        $arguments += @('-ControllerPid', $env:AUTO_ASMR_APO_PID, '-ControllerCreation', $env:AUTO_ASMR_APO_CREATION)
    }
    if ($env:AUTO_ASMR_APO_DLL) {
        $arguments += @('-DllPath', ('{0}{1}{0}' -f [char]34, $env:AUTO_ASMR_APO_DLL))
    }
    if ($env:AUTO_ASMR_APO_EXPECTED_ENDPOINT) {
        $arguments += @('-ExpectedEndpointId', $env:AUTO_ASMR_APO_EXPECTED_ENDPOINT)
    }
    if ($env:AUTO_ASMR_APO_CONFIG) {
        $config = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($env:AUTO_ASMR_APO_CONFIG))
        $arguments += @('-ConfigBase64', $config)
    }
    try {
        $process = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList $arguments -WindowStyle Hidden -Verb RunAs -Wait -PassThru
        exit $process.ExitCode
    } catch {
        $errorCause = $_.Exception
        while ($errorCause) {
            if ($errorCause -is [ComponentModel.Win32Exception] -and $errorCause.NativeErrorCode -eq 1223) { exit 1223 }
            $errorCause = $errorCause.InnerException
        }
        [Console]::Error.WriteLine($_.Exception.Message)
        exit 7
    }
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Capture,
    Render,
}

impl Target {
    const ALL: [Self; 2] = [Self::Capture, Self::Render];

    fn arg(self) -> &'static str {
        match self {
            Self::Capture => "Capture",
            Self::Render => "Render",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Capture => t("默认通信麦克风", "Default communications microphone"),
            Self::Render => t("默认播放设备", "Default playback device"),
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Install,
    Update,
    Repair,
    Remove,
    Start,
    Stop,
    StopOwnedCapture,
}

impl Action {
    fn arg(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Update => "Update",
            Self::Repair => "Repair",
            Self::Remove => "Remove",
            Self::Start => "Start",
            Self::Stop | Self::StopOwnedCapture => "Stop",
        }
    }
}

struct Change {
    action: Action,
    target: Target,
    expected_endpoint: Option<String>,
    config: Option<String>,
    local: bool,
}

struct Status {
    state: String,
    endpoint_id: String,
    name: String,
    bound_id: String,
    bound_name: String,
    registered: bool,
    role: String,
    conflict_reason: String,
    runtime_effect: Option<bool>,
    runtime_error: String,
    runtime_channels: Option<u32>,
    communications_effect: Option<bool>,
    communications_channels: Option<u32>,
    capture_slot_needs_update: bool,
    render_slot_needs_update: bool,
    installed_dll_matches: Option<bool>,
    controller_active: Option<bool>,
    controller_writable: bool,
}

impl Status {
    fn parse(stdout: Vec<u8>) -> Result<Self, String> {
        let data = String::from_utf8(stdout).map_err(|e| e.to_string())?;
        let fields: Vec<_> = data.split('\0').collect();
        let [state, endpoint_id, name, bound_id, bound_name, registered, role, conflict_reason, runtime_effect, runtime_error, installed_dll_matches, controller_active, controller_writable, runtime_channels, communications_effect, communications_channels, capture_slot_needs_update, render_slot_needs_update] =
            fields.as_slice()
        else {
            return Err(t("无法读取 APO 状态", "Could not parse APO status").into());
        };
        Ok(Self {
            state: (*state).into(),
            endpoint_id: (*endpoint_id).into(),
            name: (*name).into(),
            bound_id: (*bound_id).into(),
            bound_name: (*bound_name).into(),
            registered: registered.eq_ignore_ascii_case("true"),
            role: (*role).into(),
            conflict_reason: (*conflict_reason).into(),
            runtime_effect: parse_status_bool(runtime_effect),
            runtime_error: (*runtime_error).into(),
            runtime_channels: runtime_channels.parse().ok(),
            communications_effect: parse_status_bool(communications_effect),
            communications_channels: communications_channels.parse().ok(),
            capture_slot_needs_update: parse_status_bool(capture_slot_needs_update) == Some(true),
            render_slot_needs_update: parse_status_bool(render_slot_needs_update) == Some(true),
            installed_dll_matches: parse_status_bool(installed_dll_matches),
            controller_active: parse_status_bool(controller_active),
            controller_writable: parse_status_bool(controller_writable) == Some(true),
        })
    }

    fn label(&self) -> &str {
        match self.state.as_str() {
            "Ready" if self.controller_active == Some(false) => t(
                "设备效果已安装，等待启用",
                "Effect installed. Ready to enable.",
            ),
            "Ready" => t("已注册到设备", "Registered on this device"),
            "NotInstalled" => t("未安装", "Not installed"),
            "DefaultChanged" => t(
                "默认设备已切换，APO 仍绑定在原设备",
                "Default changed. APO remains attached to the previous device.",
            ),
            "EnhancementsDisabled" => t(
                "该设备已关闭音频增强",
                "Audio enhancements are disabled for this device.",
            ),
            "Incomplete" => t(
                "安装不完整，可卸载后重装",
                "Installation incomplete. Remove it before reinstalling.",
            ),
            "NoEndpoint" => t("没有可用的默认设备", "No active default device."),
            "Conflict" => self.conflict_label(),
            "UnsupportedEndpoint" => t(
                "该设备不支持安装",
                "Installation is unavailable on this device.",
            ),
            _ => &self.state,
        }
    }

    fn can_enable_locally(&self) -> bool {
        self.state == "Ready"
            && self.controller_writable
            && self.installed_dll_matches != Some(false)
            && !self.endpoint_id.is_empty()
            && self.endpoint_id.eq_ignore_ascii_case(&self.bound_id)
    }

    fn can_start_render_locally(&self) -> bool {
        self.can_enable_locally()
            && !self.render_slot_needs_update
            && !(self.controller_active == Some(true) && self.runtime_effect == Some(false))
    }

    fn can_start_render(&self) -> bool {
        !self.endpoint_id.is_empty()
            && matches!(
                self.state.as_str(),
                "Ready" | "NotInstalled" | "DefaultChanged" | "Incomplete"
            )
    }

    fn capture_needs_update(&self) -> bool {
        self.capture_slot_needs_update || self.installed_dll_matches == Some(false)
    }

    fn conflict_label(&self) -> &str {
        match self.conflict_reason.as_str() {
            "UnsupportedWmMfx" => t(
                "此设备的音效链不兼容。使用蓝牙耳机时，请在 Windows 中选择立体声输出，再刷新状态。",
                "Incompatible effect chain. For Bluetooth headphones, select the stereo output in Windows and refresh.",
            ),
            "ExistingEfx" => t(
                "驱动已占用端点音效槽，也没有可用的模式音效槽。",
                "The driver uses the endpoint effect slot and no compatible mode effect slot is available.",
            ),
            "ExistingRegistration" => t(
                "检测到已有的 auto-asmr 注册或文件，无法安全覆盖。",
                "Existing auto-asmr registration or files cannot be safely overwritten.",
            ),
            "LegacyEffects" | "MixedMfx" | "ScalarMfx" => t(
                "此设备已有驱动音效，当前安装器无法把 3D 效果加入同一条音效链。",
                "The installer cannot add the 3D effect to this device's existing driver effect chain.",
            ),
            "MalformedMfx" | "MalformedEfx" | "MissingMfxModes" | "UnsupportedMfxModes" | "UnsupportedEfxModes" => t(
                "此设备的 Windows 音效配置不支持安装 3D 效果。",
                "This device's Windows audio effect configuration does not support installing the 3D effect.",
            ),
            _ => t(
                "当前设备或现有 APO 注册阻止了 3D 效果安装。",
                "The device or an existing APO registration prevents installing the 3D effect.",
            ),
        }
    }
}

fn parse_status_bool(field: &str) -> Option<bool> {
    field.to_ascii_lowercase().parse().ok()
}

struct Report {
    statuses: Result<[Result<Status, String>; 2], String>,
    change: Option<(Target, Action, Result<(), String>)>,
    refreshed: Option<Target>,
}

struct CaptureMonitor {
    endpoint: String,
    stop: Option<mpsc::Sender<()>>,
    errors: Receiver<String>,
    error: Option<String>,
    got_input: Arc<AtomicBool>,
    last_verified_at: Option<Instant>,
}

impl CaptureMonitor {
    fn start(ctx: &egui::Context, endpoint: String) -> Self {
        let ctx = ctx.clone();
        let (stop, stopped) = mpsc::channel();
        let (errors_tx, errors) = mpsc::channel();
        let worker_endpoint = endpoint.clone();
        let got_input = Arc::new(AtomicBool::new(false));
        let callback_input = got_input.clone();
        let thread = std::thread::Builder::new()
            .name("auto-asmr microphone monitor".into())
            .spawn(move || {
                if !matches!(stopped.try_recv(), Err(TryRecvError::Empty)) {
                    return;
                }
                let callback_errors = errors_tx.clone();
                let callback_ctx = ctx.clone();
                let result = crate::realtime::open_capture_monitor(
                    &worker_endpoint,
                    move || callback_input.store(true, Ordering::Relaxed),
                    move |error| {
                        let _ = callback_errors.send(error.to_string());
                        callback_ctx.request_repaint();
                    },
                );
                let stream = match result {
                    Ok(stream) => stream,
                    Err(error) => {
                        let _ = errors_tx.send(error);
                        ctx.request_repaint();
                        return;
                    }
                };
                if !matches!(stopped.try_recv(), Err(TryRecvError::Empty)) {
                    return;
                }
                if let Err(error) = stream.play() {
                    let _ = errors_tx.send(error.to_string());
                    ctx.request_repaint();
                    return;
                }
                let _ = stopped.recv();
                drop(stream);
            });
        Self {
            endpoint,
            stop: Some(stop),
            errors,
            error: thread.err().map(|e| e.to_string()),
            got_input,
            last_verified_at: None,
        }
    }

    fn poll(&mut self) {
        if let Ok(error) = self.errors.try_recv() {
            self.error = Some(error);
            self.stop = None;
        }
    }

    fn record_verification(&mut self, received_telemetry: bool) {
        if received_telemetry
            || (self.last_verified_at.is_none() && self.got_input.load(Ordering::Relaxed))
        {
            self.last_verified_at = Some(Instant::now());
        }
    }

    fn effect_missing(&self) -> bool {
        self.error.is_none()
            && self
                .last_verified_at
                .is_some_and(|time| time.elapsed() >= Duration::from_millis(1500))
    }
}

#[derive(Clone, PartialEq)]
struct EffectSettings {
    params: Params,
    dry: bool,
    in_channel: usize,
    duo_ms: f32,
    mix_follow: bool,
    mix_balance: f32,
    voices: Option<[Voice; 2]>,
}

impl EffectSettings {
    fn render(saved: &Saved) -> Self {
        Self {
            params: saved.params.clone(),
            dry: false,
            in_channel: 0,
            duo_ms: 0.0,
            mix_follow: false,
            mix_balance: 0.0,
            voices: None,
        }
    }

    fn capture(saved: &Saved, voices: &[Voice; 2]) -> Self {
        Self {
            params: saved.params.clone(),
            dry: saved.dry,
            in_channel: saved.in_channel,
            duo_ms: saved.rt_duo_ms,
            mix_follow: saved.mix_follow,
            mix_balance: saved.mix_balance,
            voices: Some(*voices),
        }
    }

    fn serialize(self) -> Result<String, String> {
        let snapshot = Saved {
            params: self.params,
            dry: self.dry,
            in_channel: self.in_channel,
            rt_duo_ms: self.duo_ms,
            mix_follow: self.mix_follow,
            mix_balance: self.mix_balance,
            apo_capture_voices: self.voices,
            ..Saved::default()
        };
        ron::to_string(&snapshot).map_err(|e| e.to_string())
    }
}

/// 拖动时只保留最新的参数。RON 序列化和进程间传输在后台完成。
#[derive(Default)]
struct LiveSettings {
    settings: Option<EffectSettings>,
    pending: bool,
    job: Option<Receiver<Result<(), String>>>,
    last_attempt: Option<Instant>,
    error: Option<String>,
}

impl LiveSettings {
    fn update(&mut self, ctx: &egui::Context, target: Target, settings: Option<EffectSettings>) {
        let active = settings.is_some();
        if let Some(job) = &self.job {
            let result = match job.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return self.record(settings),
                Err(TryRecvError::Disconnected) => Err(t(
                    "参数传输任务意外结束",
                    "The settings update worker stopped unexpectedly.",
                )
                .into()),
            };
            self.job = None;
            self.error = result.err();
            self.pending |= self.error.is_some();
        }
        self.record(settings);
        if !active || !self.pending {
            return;
        }
        let interval = Duration::from_millis(if self.error.is_some() { 500 } else { 60 });
        if let Some(delay) = self
            .last_attempt
            .and_then(|last| interval.checked_sub(last.elapsed()))
        {
            ctx.request_repaint_after(delay);
            return;
        }
        let Some(settings) = self.settings.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let task = std::thread::Builder::new().spawn(move || {
            let result = settings.serialize().and_then(|text| match target {
                Target::Capture if apo_live::capture_controller_owned() => {
                    apo_live::publish_capture_config(&text)
                }
                Target::Capture => Ok(()),
                Target::Render => apo_live::publish_render_config(&text),
            });
            let _ = tx.send(result);
            repaint.request_repaint();
        });
        self.last_attempt = Some(Instant::now());
        match task {
            Ok(_) => {
                self.job = Some(rx);
                self.pending = false;
            }
            Err(error) => {
                self.error = Some(error.to_string());
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
    }

    fn record(&mut self, settings: Option<EffectSettings>) {
        let Some(settings) = settings else {
            return;
        };
        if self.settings.as_ref() != Some(&settings) {
            self.pending = true;
            self.settings = Some(settings);
        }
    }

    fn before_change(&mut self) -> Option<Receiver<Result<(), String>>> {
        self.pending = false;
        self.error = None;
        self.last_attempt = None;
        self.job.take()
    }
}

#[derive(Default)]
pub(super) struct Controls {
    report: Option<Report>,
    job: Option<Receiver<Report>>,
    capture_change_pending: bool,
    error: Option<String>,
    live_render: LiveSettings,
    live_capture: LiveSettings,
    render_pose: Option<auto_asmr::apo_live::RenderPose>,
    render_telemetry: Option<auto_asmr::apo_live::RenderTelemetry>,
    render_pose_read_at: Option<Instant>,
    capture_telemetry: Option<CaptureTelemetry>,
    capture_telemetry_read_at: Option<Instant>,
    capture_monitor: Option<CaptureMonitor>,
}

impl Controls {
    pub(super) fn ensure_status(&mut self, ctx: &egui::Context) {
        if self.report.is_none() && self.job.is_none() && self.error.is_none() {
            self.start(ctx, None, None);
        }
    }

    fn capture_status(&self) -> Option<&Status> {
        self.report.as_ref()?.statuses.as_ref().ok()?[0]
            .as_ref()
            .ok()
    }

    pub(super) fn can_switch_listen(&self) -> bool {
        self.job.is_none() && !self.render_active()
    }

    pub(super) fn refresh_render_on_open(&mut self) {
        if let Some(report) = &mut self.report {
            report.refreshed = None;
        }
    }

    fn render_active(&self) -> bool {
        self.report
            .as_ref()
            .and_then(|report| report.statuses.as_ref().ok())
            .and_then(|statuses| statuses[1].as_ref().ok())
            .is_some_and(|status| {
                status.runtime_effect == Some(true) && status.controller_active != Some(false)
            })
    }

    /// 收听在用的播放端点（cpal 的设备 id：`wasapi:{端点 id}`）；没在收听时为 None。
    pub(super) fn render_endpoint(&self) -> Option<String> {
        if !self.render_active() {
            return None;
        }
        let status = self.report.as_ref()?.statuses.as_ref().ok()?[1]
            .as_ref()
            .ok()?;
        let id = if status.bound_id.is_empty() {
            &status.endpoint_id
        } else {
            &status.bound_id
        };
        (!id.is_empty()).then(|| format!("wasapi:{id}"))
    }

    pub(super) fn listen_pose(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<&auto_asmr::apo_live::RenderPose> {
        if !self.render_active() {
            self.render_pose = None;
            self.render_telemetry = None;
            self.render_pose_read_at = None;
            return None;
        }
        let interval = Duration::from_millis(40);
        if let Some(delay) = self
            .render_pose_read_at
            .and_then(|last| interval.checked_sub(last.elapsed()))
        {
            ctx.request_repaint_after(delay);
        } else {
            self.render_telemetry = apo_live::read_render_telemetry();
            self.render_pose = self
                .render_telemetry
                .map(|sample| apo_live::RenderPose {
                    az: sample.telemetry.az,
                    el: sample.telemetry.el,
                    r: sample.telemetry.r,
                    sources: sample.sources,
                })
                .or_else(apo_live::read_render_pose);
            self.render_pose_read_at = Some(Instant::now());
            ctx.request_repaint_after(interval);
        }
        self.render_pose.as_ref()
    }

    pub(super) fn listen_telemetry(&self) -> Option<apo_live::RenderTelemetry> {
        self.render_telemetry
    }

    pub(super) fn listen_monitor_hint(&self) -> &'static str {
        if !self.render_active() {
            t("未运行", "Stopped")
        } else if self.render_pose.is_some() {
            t("正在处理 Windows 播放", "Processing Windows playback")
        } else {
            t("等待播放声音。", "Waiting for playback.")
        }
    }

    pub(super) fn update_render_config(&mut self, ctx: &egui::Context, saved: Option<&Saved>) {
        let active = self.job.is_none() && self.render_active();
        let settings = saved.filter(|_| active).map(EffectSettings::render);
        self.live_render.update(ctx, Target::Render, settings);
    }

    pub(super) fn capture_registered(&self) -> Option<bool> {
        self.capture_status().map(|status| status.registered)
    }

    pub(super) fn capture_active(&self) -> bool {
        self.capture_status()
            .is_some_and(|status| status.state == "Ready" && status.controller_active == Some(true))
    }

    pub(super) fn update_capture_monitor(&mut self, ctx: &egui::Context, visible: bool) {
        let endpoint = self
            .capture_status()
            .filter(|status| {
                visible
                    && !self.capture_change_pending
                    && status.state == "Ready"
                    && status.controller_active == Some(true)
                    && !status.capture_needs_update()
                    && !status.bound_id.is_empty()
                    && apo_live::capture_controller_owned()
            })
            .map(|status| format!("wasapi:{}", status.bound_id));
        if self
            .capture_monitor
            .as_ref()
            .map(|monitor| &monitor.endpoint)
            != endpoint.as_ref()
        {
            self.capture_monitor = endpoint.map(|id| CaptureMonitor::start(ctx, id));
        }
        if let Some(monitor) = &mut self.capture_monitor {
            monitor.poll();
            monitor.record_verification(self.capture_telemetry.is_some());
        }
    }

    pub(super) fn capture_monitor_error(&self) -> Option<&str> {
        self.capture_monitor.as_ref()?.error.as_deref()
    }

    pub(super) fn capture_stream_hint(&self, dry: bool) -> &'static str {
        let Some(status) = self.capture_status() else {
            return t(
                "正在读取 Windows 麦克风状态。",
                "Checking Windows microphone status.",
            );
        };
        if status.state == "Ready" && status.capture_needs_update() {
            return t(
                "点击「开始」更新麦克风 APO，再重新打开录音。",
                "Click Start to update the microphone APO, then reopen the recording.",
            );
        }
        if status.state != "Ready" {
            return t(
                "请查看音频设备中的麦克风状态。",
                "Check the microphone status under Audio devices.",
            );
        }
        if status.controller_active != Some(true) {
            return t("未运行", "Stopped");
        }
        if dry {
            return t(
                "原声直通，点「输出效果」可查看声源移动。",
                "Passing through original audio. Select Effect to see source movement.",
            );
        }
        match (status.runtime_effect, status.communications_effect) {
            (Some(false), Some(false)) => t("Windows 未在普通或通信共享录音测试流中加载 APO。", "Windows did not load the APO in the standard or communications shared capture stream."),
            (Some(false), None) => t("Windows 未在普通共享录音测试流中加载 APO。", "Windows did not load the APO in the standard shared capture stream."),
            _ => t("正在等待麦克风监控数据。", "Waiting for microphone monitor data."),
        }
    }

    pub(super) fn capture_telemetry(&mut self, ctx: &egui::Context) -> Option<CaptureTelemetry> {
        if !self.capture_active() {
            self.capture_telemetry = None;
            self.capture_telemetry_read_at = None;
            return None;
        }
        let interval = Duration::from_millis(40);
        let delay = if let Some(delay) = self
            .capture_telemetry_read_at
            .and_then(|last| interval.checked_sub(last.elapsed()))
        {
            delay
        } else {
            self.capture_telemetry = apo_live::read_capture_telemetry();
            self.capture_telemetry_read_at = Some(Instant::now());
            interval
        };
        ctx.request_repaint_after(delay);
        self.capture_telemetry
    }

    pub(super) fn update_capture_config(
        &mut self,
        ctx: &egui::Context,
        saved: Option<&Saved>,
        voices: &[Voice; 2],
    ) {
        let active = self.job.is_none() && self.capture_active();
        let settings = saved
            .filter(|_| active)
            .map(|saved| EffectSettings::capture(saved, voices));
        self.live_capture.update(ctx, Target::Capture, settings);
    }

    pub(super) fn capture_busy(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn should_repair_capture(&self, dry: bool) -> bool {
        !dry && self.capture_telemetry.is_none()
            && self
                .capture_monitor
                .as_ref()
                .is_some_and(CaptureMonitor::effect_missing)
            && self.capture_status().is_some_and(|status| {
                status.state == "Ready"
                    && status.controller_active == Some(true)
                    && !status.capture_needs_update()
                    && status.runtime_effect == Some(false)
                    && status.communications_effect == Some(false)
            })
    }

    pub(super) fn can_start_capture(&self, dry: bool) -> bool {
        self.job.is_none()
            && self.capture_status().is_some_and(|status| {
                !status.endpoint_id.is_empty()
                    && (status.state == "NotInstalled"
                        || (status.state == "Ready"
                            && (status.controller_active != Some(true)
                                || status.capture_needs_update()
                                || self.should_repair_capture(dry))))
            })
    }

    pub(super) fn capture_start_hint(&self, dry: bool) -> &'static str {
        if self.should_repair_capture(dry) {
            return t(
                "重新加载 Windows 录音效果。需要管理员授权，Windows 音频服务会短暂重启。",
                "Reload the Windows capture effect. Requires administrator approval and briefly restarts Windows Audio.",
            );
        }
        let Some(status) = self.capture_status() else {
            return t(
                "等待 Windows 麦克风状态。",
                "Wait for Windows microphone status.",
            );
        };
        if status.state == "NotInstalled" {
            return t(
                "首次启动会安装麦克风 APO，需要管理员授权。",
                "The first start installs the microphone APO and requires administrator approval.",
            );
        }
        if status.state == "Ready" && (status.capture_needs_update() || !status.controller_writable)
        {
            return t(
                "更新麦克风 APO 需要管理员授权。",
                "Updating the microphone APO requires administrator approval.",
            );
        }
        if status.state == "Ready" {
            return t(
                "在 Windows 录音链路中启用效果。",
                "Enable effects in the Windows recording stream.",
            );
        }
        t(
            "请查看音频设备中的麦克风状态。",
            "Check the microphone status under Audio devices.",
        )
    }

    pub(super) fn can_stop_capture(&self) -> bool {
        self.job.is_none()
            && self.capture_status().is_some_and(|status| {
                status.controller_writable && status.controller_active == Some(true)
            })
    }

    pub(super) fn start_capture(
        &mut self,
        ctx: &egui::Context,
        saved: &Saved,
        voices: &[Voice; 2],
    ) {
        if !self.can_start_capture(saved.dry) {
            return;
        }
        let Some(status) = self.capture_status() else {
            return;
        };
        if self.should_repair_capture(saved.dry) {
            let expected_endpoint = Some(status.endpoint_id.clone());
            self.start(
                ctx,
                Some(Change {
                    action: Action::Repair,
                    target: Target::Capture,
                    expected_endpoint,
                    config: None,
                    local: false,
                }),
                Some(Target::Capture),
            );
            return;
        }
        let action = if status.state == "NotInstalled" {
            Action::Install
        } else {
            Action::Update
        };
        let expected_endpoint = Some(status.endpoint_id.clone());
        let local = status.can_enable_locally() && !status.capture_slot_needs_update;
        let settings = EffectSettings::capture(saved, voices);
        match settings.clone().serialize() {
            Ok(config) => {
                self.live_capture.settings = Some(settings);
                self.start(
                    ctx,
                    Some(Change {
                        action,
                        target: Target::Capture,
                        expected_endpoint,
                        config: Some(config),
                        local,
                    }),
                    Some(Target::Capture),
                );
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn stop_capture(&mut self, ctx: &egui::Context) {
        self.stop_capture_with(ctx, Action::Stop);
    }

    pub(super) fn stop_owned_capture(&mut self, ctx: &egui::Context) {
        self.stop_capture_with(ctx, Action::StopOwnedCapture);
    }

    fn stop_capture_with(&mut self, ctx: &egui::Context, action: Action) {
        if !self.can_stop_capture() {
            return;
        }
        self.start(
            ctx,
            Some(Change {
                action,
                target: Target::Capture,
                expected_endpoint: None,
                config: None,
                local: true,
            }),
            Some(Target::Capture),
        );
    }

    pub(super) fn capture_may_duplicate(&self, selected_input: Option<&str>) -> bool {
        let Some(status) = self.capture_status() else {
            return self.checking_status();
        };
        status.registered
            && (!status.controller_writable || status.controller_active != Some(false))
            && selected_input.is_none_or(|id| {
                id.strip_prefix("wasapi:")
                    .is_some_and(|id| id.eq_ignore_ascii_case(&status.bound_id))
            })
    }

    pub(super) fn checking_status(&self) -> bool {
        self.report.is_none() && self.job.is_some()
    }

    pub(super) fn poll(&mut self) {
        let Some(job) = self.job.as_ref() else { return };
        match job.try_recv() {
            Ok(report) => self.report = Some(report),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.error = Some(
                    t(
                        "APO 管理任务意外结束",
                        "The APO management task stopped unexpectedly.",
                    )
                    .into(),
                );
            }
        }
        self.job = None;
        self.capture_change_pending = false;
    }

    fn start(&mut self, ctx: &egui::Context, change: Option<Change>, refresh: Option<Target>) {
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        let capture_change = change
            .as_ref()
            .is_some_and(|change| change.target == Target::Capture);
        if capture_change {
            self.capture_monitor = None;
            self.capture_telemetry = None;
            self.capture_telemetry_read_at = None;
        }
        let live_job = change.as_ref().and_then(|change| match change.target {
            Target::Capture => self.live_capture.before_change(),
            Target::Render => self.live_render.before_change(),
        });
        let task = std::thread::Builder::new().spawn(move || {
            if let Some(live_job) = live_job {
                let _ = live_job.recv();
            }
            let files = find_apo_files();
            let change = change.map(|change| {
                let outcome = files
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|files| apply_change(files, &change));
                (change.target, change.action, outcome)
            });
            // 卸载后只查注册状态。保留本次刷新结果，避免下一帧又打开录音流，覆盖卸载提示。
            let probe = refresh.filter(|_| !matches!(change, Some((_, Action::Remove, _))));
            let statuses = files.map(|files| {
                Target::ALL.map(|target| read_status(&files, target, probe == Some(target)))
            });
            let _ = tx.send(Report {
                statuses,
                change,
                refreshed: refresh,
            });
            ctx.request_repaint();
        });
        match task {
            Ok(_) => {
                self.error = None;
                self.job = Some(rx);
                self.capture_change_pending = capture_change;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub(super) fn ui_capture_device(&mut self, ui: &mut egui::Ui) {
        self.ensure_refreshed(ui.ctx(), Target::Capture);
        let status = self.capture_status();
        let busy = self.capture_busy();
        let mut refresh = false;
        let mut uninstall = false;
        ui.horizontal_wrapped(|ui| {
            let name = status.map_or("", |status| status.name.as_str());
            ui.label(Target::Capture.label());
            if !name.is_empty() {
                ui.label(name);
            }
            refresh = ui
                .add_enabled(!busy, egui::Button::new(t("刷新状态", "Refresh status")))
                .clicked();
            uninstall = ui
                .add_enabled(
                    !busy && status.is_some_and(|status| status.registered),
                    egui::Button::new(t("卸载 APO", "Remove APO")),
                )
                .clicked();
            if busy {
                ui.spinner();
            }
        });
        if let Some(status) = status {
            if status.role == "Console" {
                ui.weak(t("未找到默认通信麦克风，使用系统默认录音设备。", "Using the default recording device because a communications microphone is unavailable."));
            }
            ui.weak(status.label());
            if let Some(channels) = status.runtime_channels {
                ui.weak(if channels == 1 {
                    t(
                        "共享录音格式为单声道，左右耳会合并。",
                        "The shared capture format is mono and combines both ears.",
                    )
                    .to_owned()
                } else {
                    format!(
                        "{} {channels}",
                        t("共享录音测试流声道数", "Shared capture test channels")
                    )
                });
            }
            if status.runtime_channels != status.communications_channels {
                if let Some(channels) = status.communications_channels {
                    ui.weak(format!(
                        "{} {channels}",
                        t(
                            "通信录音测试流声道数",
                            "Communications capture test channels"
                        )
                    ));
                }
            }
            if !status.runtime_error.is_empty() && status.registered {
                ui.weak(&status.runtime_error);
            }
            if status.state == "Ready" && status.capture_needs_update() {
                ui.weak(t(
                    "点击「开始」更新麦克风 APO。",
                    "Click Start to update the microphone APO.",
                ));
            }
            if !status.bound_id.is_empty()
                && !status.bound_id.eq_ignore_ascii_case(&status.endpoint_id)
            {
                let name = if status.bound_name.is_empty() {
                    &status.bound_id
                } else {
                    &status.bound_name
                };
                ui.label(format!("{} · {name}", t("已绑定设备", "Attached device")));
            }
        }
        let error_color = ui.visuals().error_fg_color;
        if let Some(error) = &self.error {
            ui.colored_label(error_color, error);
        }
        if let Some(error) = &self.live_capture.error {
            ui.colored_label(
                error_color,
                t("正在重试参数更新", "Retrying the settings update"),
            )
            .on_hover_text(error);
        }
        if let Some(report) = &self.report {
            if let Err(error) = report
                .statuses
                .as_ref()
                .and_then(|statuses| statuses[0].as_ref())
            {
                ui.colored_label(error_color, error);
            }
            if let Some((Target::Capture, action, result)) = &report.change {
                match result {
                    Ok(()) => ui.label(match action {
                        Action::Install => t("录音端点配置已写入，加载结果见下方监控。", "Capture endpoint configured. See the monitor for the Windows verification result."),
                        Action::Update => t("麦克风 APO 已启用，加载结果见下方监控。", "Microphone APO enabled. See the monitor for the Windows verification result."),
                        Action::Repair => t("Windows 录音效果已重新加载。", "Windows capture effect reloaded."),
                        Action::Remove => t("麦克风 APO 已卸载。", "Microphone APO removed."),
                        Action::Stop | Action::StopOwnedCapture => t("已停止处理麦克风", "Microphone processing stopped"),
                        Action::Start => unreachable!("capture either installs or updates"),
                    }),
                    Err(error) => ui.colored_label(error_color, error),
                };
            }
        }
        if uninstall {
            self.start(
                ui.ctx(),
                Some(Change {
                    action: Action::Remove,
                    target: Target::Capture,
                    expected_endpoint: None,
                    config: None,
                    local: false,
                }),
                Some(Target::Capture),
            );
        } else if refresh {
            self.start(ui.ctx(), None, Some(Target::Capture));
        }
    }

    fn ensure_refreshed(&mut self, ctx: &egui::Context, target: Target) {
        if self.job.is_none()
            && self.error.is_none()
            && self
                .report
                .as_ref()
                .is_none_or(|report| report.refreshed != Some(target))
        {
            self.start(ctx, None, Some(target));
        }
    }

    pub(super) fn ui_listen(&mut self, ui: &mut egui::Ui, saved: &Saved) {
        self.ensure_refreshed(ui.ctx(), Target::Render);
        let status = self.report.as_ref().map(|report| {
            report
                .statuses
                .as_ref()
                .map_err(String::as_str)
                .and_then(|statuses| statuses[1].as_ref().map_err(String::as_str))
        });
        let ready = status
            .as_ref()
            .and_then(|status| status.as_ref().ok())
            .copied();
        // The registered endpoint may not have the effect in its current playback graph.
        let active = self.render_active();
        let update = ready.is_some_and(|status| {
            status.state == "Ready"
                && (status.render_slot_needs_update
                    || status.installed_dll_matches == Some(false)
                    || !status.controller_writable)
        });
        let busy = self.job.is_some();
        let mut clicked = false;
        let mut refresh = false;
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let label = if update {
                    t("更新 APO", "Update APO")
                } else if active {
                    t("停止", "Stop")
                } else {
                    t("启动", "Start")
                };
                let local = ready.is_some_and(|status| {
                    if active && !update { status.controller_writable } else { status.can_start_render_locally() }
                });
                clicked = ui
                    .add_enabled(
                        !busy && (active || ready.is_some_and(Status::can_start_render)),
                        egui::Button::new(label).min_size(egui::vec2(96.0, 30.0)),
                    )
                    .on_hover_text(if local {
                        t("使用当前设备上已安装的效果。", "Use the effect installed on this device.")
                    } else {
                        t("安装或更新需要管理员授权，Windows 音频服务可能短暂重启。", "Installing or updating requires administrator approval and may briefly restart Windows Audio.")
                    })
                    .clicked();
                refresh = ui
                    .add_enabled(!busy, egui::Button::new(t("刷新状态", "Refresh status")))
                    .clicked();
                if busy { ui.spinner(); }
                if let Some(status) = ready.filter(|status| !status.name.is_empty()) {
                    let name = if active && !update && !status.bound_name.is_empty() { &status.bound_name } else { &status.name };
                    ui.label(name);
                }
            });
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            match status {
                Some(Ok(status)) => {
                    if update {
                        ui.label(t("播放 APO 需要更新。", "The playback APO needs an update."));
                    } else if active {
                        ui.label(t("正在处理 Windows 播放", "Processing Windows playback"));
                        if !status.bound_id.is_empty() && !status.bound_id.eq_ignore_ascii_case(&status.endpoint_id) {
                            ui.weak(t(
                                "仍在处理原播放设备。要切换设备，请先停止收听，再刷新状态。",
                                "Still processing the previous output. Stop listening and refresh to switch devices.",
                            ));
                        }
                    } else if status.state == "Ready" && status.controller_active != Some(false) {
                        ui.weak(t(
                            "Windows 尚未确认播放效果。点「启动」重新检查音频链路。",
                            "Windows has not confirmed the playback effect. Press Start to recheck the audio graph.",
                        ));
                    } else if status.state == "Conflict" && !status.conflict_reason.is_empty() {
                        ui.label(format!("{} ({})", status.conflict_label(), status.conflict_reason));
                    } else if status.state == "EnhancementsDisabled" {
                        ui.label(t(
                            "请在 Windows 中打开此设备的音频增强，再刷新状态。",
                            "Enable audio enhancements for this device in Windows and refresh.",
                        ));
                    } else if status.state == "Incomplete" {
                        ui.weak(t(
                            "播放 APO 安装不完整，点「启动」重新安装。",
                            "Playback APO installation is incomplete. Press Start to reinstall.",
                        ));
                    } else {
                        ui.weak(status.label());
                    }
                    if !status.runtime_error.is_empty() && status.registered {
                        ui.weak(&status.runtime_error);
                    }
                    if !active && matches!(status.state.as_str(), "Conflict" | "UnsupportedEndpoint") {
                        ui.weak(t("可在上方切换到「兼容收听（虚拟声卡）」。", "Try Compatibility (virtual cable) above."));
                    }
                }
                Some(Err(error)) => { ui.colored_label(ui.visuals().error_fg_color, error); }
                None if busy => { ui.weak(t("正在检测播放效果", "Checking playback effect")); }
                None => {}
            }
            if let Some(error) = &self.live_render.error {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    t("正在重试参数更新", "Retrying the settings update"),
                )
                .on_hover_text(error);
            }
            let outcome = self.report.as_ref().and_then(|report| report.change.as_ref());
            if let Some((Target::Render, action, result)) = outcome {
                match result {
                    Err(error) => { ui.colored_label(ui.visuals().error_fg_color, error); }
                    Ok(()) if matches!(action, Action::Stop) && !active => { ui.weak(t("已停止", "Stopped")); }
                    _ => {}
                }
            }
        });
        if refresh {
            self.start(ui.ctx(), None, Some(Target::Render));
        } else if clicked {
            let change = if active && !update {
                Ok(Change {
                    action: Action::Stop,
                    target: Target::Render,
                    expected_endpoint: None,
                    config: None,
                    local: ready.is_some_and(|status| status.controller_writable),
                })
            } else {
                let expected_endpoint = ready
                    .filter(|status| !status.endpoint_id.is_empty())
                    .map(|status| status.endpoint_id.clone());
                EffectSettings::render(saved)
                    .serialize()
                    .map(|config| Change {
                        action: Action::Start,
                        target: Target::Render,
                        expected_endpoint,
                        config: Some(config),
                        local: ready.is_some_and(Status::can_start_render_locally),
                    })
            };
            match change {
                Ok(change) => {
                    if matches!(change.action, Action::Start) {
                        self.live_render.settings = Some(EffectSettings::render(saved));
                    }
                    self.start(ui.ctx(), Some(change), Some(Target::Render));
                }
                Err(error) => self.error = Some(error),
            }
        }
    }
}

struct ApoFiles {
    script: PathBuf,
    dev_project: Option<PathBuf>,
}

impl ApoFiles {
    fn install_dll(&self) -> Result<PathBuf, String> {
        if let Some(project) = &self.dev_project {
            for output in ["target/x86_64-pc-windows-msvc/release", "target/release"] {
                let dll = project.join(output).join(DLL);
                if dll.is_file() {
                    return Ok(dll);
                }
            }
            return Err(format!(
                "{}\ncargo build --manifest-path \"{}\" --locked --release --target x86_64-pc-windows-msvc",
                t("尚未构建 Windows APO DLL。请运行下列命令，再点安装。", "Build the Windows APO DLL with this command, then retry installation."),
                project.join("Cargo.toml").display()
            ));
        }
        let beside_script = self.script.with_file_name(DLL);
        if beside_script.is_file() {
            return Ok(beside_script);
        }
        Err(format!(
            "{} ({})",
            t(
                "找不到 Windows APO 组件",
                "Windows APO component unavailable"
            ),
            beside_script.display()
        ))
    }
}

fn find_apo_files() -> Result<ApoFiles, String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let override_dir = std::env::var_os("AUTO_ASMR_APO_DIR");
    let script = override_dir.as_ref().map_or_else(
        || executable.with_file_name("apo").join(SCRIPT),
        |directory| PathBuf::from(directory).join(SCRIPT),
    );
    if override_dir.is_none() {
        // A workspace build uses the repository's APO pair ahead of an older copy staged by the EXE.
        let source_checkout = executable.ancestors().find(|root| {
            executable.starts_with(root.join("auto-asmr/target"))
                && root.join("auto-asmr-apo/Cargo.toml").is_file()
        });
        // Debug builds can also use an external CARGO_TARGET_DIR.
        let build_checkout = Path::new(env!("CARGO_MANIFEST_DIR")).parent();
        if let Some(root) = source_checkout.or(if cfg!(debug_assertions) {
            build_checkout
        } else {
            None
        }) {
            let project = root.join("auto-asmr-apo");
            let source_script = project.join("tools").join(SCRIPT);
            if source_script.is_file() {
                return Ok(ApoFiles {
                    script: source_script,
                    dev_project: Some(project),
                });
            }
        }
    }
    if script.is_absolute() && script.is_file() {
        return Ok(ApoFiles {
            script,
            dev_project: None,
        });
    }
    Err(format!(
        "{} ({})",
        t(
            "找不到 Windows APO 管理脚本",
            "Windows APO management script unavailable"
        ),
        script.display()
    ))
}

fn command(script: &Path, target: Target, body: &str) -> Command {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut command = Command::new(root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    command
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            body,
        ])
        .env("AUTO_ASMR_APO_TOOL", script)
        .env("AUTO_ASMR_APO_TARGET", target.arg());
    command
}

fn read_status(files: &ApoFiles, target: Target, probe: bool) -> Result<Status, String> {
    let mut command = command(&files.script, target, READ_STATUS);
    command
        .env(
            "AUTO_ASMR_APO_STATUS_ACTION",
            if probe { "Probe" } else { "Status" },
        )
        .env_remove("AUTO_ASMR_APO_DLL");
    if probe || target == Target::Capture {
        if let Ok(dll) = files.install_dll() {
            command.env("AUTO_ASMR_APO_DLL", dll);
        }
    }
    let result = if let Some(result) = status_output(&mut command)? {
        result
    } else if probe {
        let mut status = read_status(files, target, false)?;
        status.runtime_error = t(
            "Windows 共享音频测试流超时，可以刷新状态重新检测。",
            "The Windows shared audio test stream timed out. Refresh the status to check again.",
        )
        .into();
        return Ok(status);
    } else {
        return Err(t("读取 APO 状态超时", "Reading APO status timed out").into());
    };
    if !result.status.success() {
        let detail = String::from_utf8_lossy(&result.stderr);
        return Err(if detail.trim().is_empty() {
            format!(
                "{} ({})",
                t("读取 APO 状态失败", "Could not read APO status"),
                result.status
            )
        } else {
            detail.trim().to_owned()
        });
    }
    Status::parse(result.stdout)
}

fn status_output(command: &mut Command) -> Result<Option<Output>, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(12);
    // Status responses are compact. Leave administrator prompts on their separate path.
    loop {
        if child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return child
                .wait_with_output()
                .map(Some)
                .map_err(|error| error.to_string());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn apply_change(files: &ApoFiles, change: &Change) -> Result<(), String> {
    if change.local {
        let capture = change.target == Target::Capture;
        if matches!(change.action, Action::StopOwnedCapture)
            && !apo_live::capture_controller_owned()
        {
            return Ok(());
        }
        if let Some(config) = &change.config {
            let current = read_status(files, change.target, false)?;
            if !current.can_enable_locally()
                || change
                    .expected_endpoint
                    .as_ref()
                    .is_some_and(|expected| !expected.eq_ignore_ascii_case(&current.endpoint_id))
            {
                return Err(t(
                    "设备或 APO 配置已改变，请根据新状态重试。",
                    "The device or its APO settings changed. Retry from the updated status.",
                )
                .into());
            }
            if capture {
                auto_asmr::apo_live::publish_capture_config(config)?;
            } else {
                auto_asmr::apo_live::publish_render_config(config)?;
            }
        }
        return auto_asmr::apo_live::set_controller_enabled(
            capture,
            !matches!(change.action, Action::Stop | Action::StopOwnedCapture),
        );
    }
    let mut command = command(&files.script, change.target, RUN_ELEVATED);
    command.env("AUTO_ASMR_APO_ACTION", change.action.arg());
    command
        .env_remove("AUTO_ASMR_APO_CONFIG")
        .env_remove("AUTO_ASMR_APO_EXPECTED_ENDPOINT")
        .env_remove("AUTO_ASMR_APO_DLL")
        .env_remove("AUTO_ASMR_APO_PID")
        .env_remove("AUTO_ASMR_APO_CREATION");
    if matches!(
        change.action,
        Action::Start | Action::Install | Action::Update | Action::Repair
    ) {
        let (pid, creation) = auto_asmr::apo_live::current_controller()?;
        command
            .env("AUTO_ASMR_APO_PID", pid.to_string())
            .env("AUTO_ASMR_APO_CREATION", creation.to_string());
    }
    if matches!(change.action, Action::Install | Action::Start)
        || (change.target == Target::Capture && matches!(change.action, Action::Update))
    {
        command.env("AUTO_ASMR_APO_DLL", files.install_dll()?);
    }
    if let Some(config) = &change.config {
        command.env("AUTO_ASMR_APO_CONFIG", config);
    }
    if let Some(endpoint) = &change.expected_endpoint {
        // MMDevice 默认端点 ID 由两组括号、句点、连字符和十六进制字符组成。
        if !endpoint
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || matches!(b, b'{' | b'}' | b'.' | b'-'))
        {
            return Err(t("无法识别默认设备 ID", "Unrecognized default device ID").into());
        }
        command.env("AUTO_ASMR_APO_EXPECTED_ENDPOINT", endpoint);
    }
    let result = command.output().map_err(|e| e.to_string())?;
    if result.status.success() {
        if matches!(
            change.action,
            Action::Start | Action::Install | Action::Update | Action::Repair
        ) {
            return auto_asmr::apo_live::set_controller_enabled(
                change.target == Target::Capture,
                true,
            );
        }
        return Ok(());
    }
    let message = match result.status.code() {
        Some(2) => t(
            "此系统不受支持或操作缺少管理员权限",
            "Unsupported system or administrator access unavailable",
        ),
        Some(3) => t(
            "没有可用的默认设备，或该设备不支持安装",
            "No supported default device is available",
        ),
        Some(4) => t(
            "APO 配置冲突，操作未完成。请查看最新设备状态。",
            "APO configuration conflict. Check the updated device status.",
        ),
        Some(5) => t(
            "请先在 Windows 中打开此设备的音频增强",
            "Enable audio enhancements for this device in Windows",
        ),
        Some(6) => t(
            "系统拒绝修改此设备的效果配置",
            "Windows denied changes to this device's effects",
        ),
        Some(7) => t(
            "无法启动管理员 PowerShell",
            "Could not launch elevated PowerShell",
        ),
        Some(8) => t(
            "Windows 未在共享播放测试流中加载 APO。请查看当前播放设备的状态。",
            "Windows did not load the APO in the shared playback test stream. Check the playback device status.",
        ),
        Some(9) => t(
            "无法验证当前 auto-asmr 进程。请重新打开程序后重试。",
            "Could not verify the auto-asmr process. Reopen the app and try again.",
        ),
        Some(10) => t(
            "端点配置已移除，但 Windows 仍无法删除 APO 文件。请重启 Windows 后再次卸载。",
            "Endpoint settings removed, but Windows could not delete the APO file. Restart Windows and retry removal.",
        ),
        Some(11) => t(
            "默认设备已切换。请确认当前设备后重试。",
            "The default device changed. Check the current device and try again.",
        ),
        Some(12) => t(
            "另一项操作正在配置 Windows 音效，请稍后重试。",
            "Another operation is configuring Windows audio effects. Try again shortly.",
        ),
        Some(13) => t(
            "安装期间驱动音效配置发生变化，请确认设备状态后重试。",
            "The driver effect configuration changed during installation. Check the device status and try again.",
        ),
        Some(14) => t(
            "APO 安装目录包含重解析点，无法安全安装。请检查安装目录。",
            "The APO installation directory contains a reparse point. Check the installation path.",
        ),
        Some(1223) => t("已取消管理员授权", "Administrator approval was canceled"),
        _ => t(
            "操作失败。可在管理员 PowerShell 中运行管理脚本查看具体原因。",
            "The operation failed. Run the management script in elevated PowerShell for details.",
        ),
    };
    let detail = String::from_utf8_lossy(&result.stderr);
    if detail.trim().is_empty() {
        Err(format!("{message} ({})", result.status))
    } else {
        Err(format!("{message}\n{}", detail.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_start_requires_a_supported_default_endpoint() {
        let mut fields = [""; 18];
        fields[1] = "endpoint";
        for state in ["NotInstalled", "Ready", "DefaultChanged", "Incomplete"] {
            fields[0] = state;
            let status = Status::parse(fields.join("\0").into_bytes()).unwrap();
            assert!(status.can_start_render(), "{state}");
        }
        for state in [
            "NoEndpoint",
            "UnsupportedEndpoint",
            "EnhancementsDisabled",
            "Conflict",
            "Unknown",
        ] {
            fields[0] = state;
            let status = Status::parse(fields.join("\0").into_bytes()).unwrap();
            assert!(!status.can_start_render(), "{state}");
        }
        fields[0] = "Incomplete";
        fields[1] = "";
        assert!(!Status::parse(fields.join("\0").into_bytes())
            .unwrap()
            .can_start_render());
    }
}
