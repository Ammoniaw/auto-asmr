//! Windows 音频端点 APO 控制。放在后台运行 PowerShell，只有修改配置时才请求管理员权限。

use super::t;
use crate::config::Saved;
use crate::dsp::params::Params;
use eframe::egui;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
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
        $status.InstalledDllMatches, $status.ControllerActive, $status.ControllerWritable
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
    if ($env:AUTO_ASMR_APO_ACTION -in @('Start', 'Install', 'Update')) {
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
pub(super) enum Target {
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
    Remove,
    Start,
    Stop,
}

impl Action {
    fn arg(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Update => "Update",
            Self::Remove => "Remove",
            Self::Start => "Start",
            Self::Stop => "Stop",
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
    installed_dll_matches: Option<bool>,
    controller_active: Option<bool>,
    controller_writable: bool,
}

impl Status {
    fn parse(stdout: Vec<u8>) -> Result<Self, String> {
        let data = String::from_utf8(stdout).map_err(|e| e.to_string())?;
        let fields: Vec<_> = data.split('\0').collect();
        let [state, endpoint_id, name, bound_id, bound_name, registered, role, conflict_reason, runtime_effect, runtime_error, installed_dll_matches, controller_active, controller_writable] =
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

    fn conflict_label(&self) -> &str {
        match self.conflict_reason.as_str() {
            "LegacyEffects" | "MixedMfx" | "ScalarMfx" => t(
                "此设备已有驱动音效，当前安装器无法把 3D 效果加入同一条音效链。",
                "The installer cannot add the 3D effect to this device's existing driver effect chain.",
            ),
            "MalformedMfx" | "MissingMfxModes" | "UnsupportedMfxModes" => t(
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
    probed_render: bool,
}

/// 拖动时只保留最新的参数。RON 序列化和进程间传输在后台完成。
#[derive(Default)]
struct LiveRender {
    params: Option<Params>,
    pending: bool,
    job: Option<Receiver<Result<(), String>>>,
    last_attempt: Option<Instant>,
    error: Option<String>,
}

impl LiveRender {
    fn update(&mut self, ctx: &egui::Context, active: bool, params: Option<&Params>) {
        if let Some(job) = &self.job {
            let result = match job.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return self.record(active, params),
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
        self.record(active, params);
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
        let Some(params) = self.params.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let task = std::thread::Builder::new().spawn(move || {
            let config = Saved {
                params,
                ..Saved::default()
            };
            let result = ron::to_string(&config)
                .map_err(|e| e.to_string())
                .and_then(|text| auto_asmr::apo_live::publish_render_config(&text));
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

    fn record(&mut self, active: bool, params: Option<&Params>) {
        let Some(params) = params.filter(|_| active) else {
            return;
        };
        if self.params.as_ref() != Some(params) {
            self.pending |= self.params.is_some();
            self.params = Some(params.clone());
        }
    }
}

#[derive(Default)]
pub(super) struct Controls {
    report: Option<Report>,
    job: Option<Receiver<Report>>,
    error: Option<String>,
    live_render: LiveRender,
    render_pose: Option<auto_asmr::apo_live::RenderPose>,
    render_pose_read_at: Option<Instant>,
}

impl Controls {
    pub(super) fn ensure_status(&mut self, ctx: &egui::Context) {
        if self.report.is_none() && self.job.is_none() && self.error.is_none() {
            self.start(ctx, None, false);
        }
    }

    fn capture_status(&self) -> Option<&Status> {
        self.report.as_ref()?.statuses.as_ref().ok()?[0]
            .as_ref()
            .ok()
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
        let status = self.report.as_ref()?.statuses.as_ref().ok()?[1].as_ref().ok()?;
        let id = if status.bound_id.is_empty() { &status.endpoint_id } else { &status.bound_id };
        (!id.is_empty()).then(|| format!("wasapi:{id}"))
    }

    pub(super) fn listen_pose(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<&auto_asmr::apo_live::RenderPose> {
        if !self.render_active() {
            self.render_pose = None;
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
            self.render_pose = auto_asmr::apo_live::read_render_pose();
            self.render_pose_read_at = Some(Instant::now());
            ctx.request_repaint_after(interval);
        }
        self.render_pose.as_ref()
    }

    pub(super) fn update_render_config(&mut self, ctx: &egui::Context, saved: Option<&Saved>) {
        let active = self.job.is_none() && self.render_active();
        self.live_render
            .update(ctx, active, saved.map(|saved| &saved.params));
    }

    pub(super) fn capture_registered(&self) -> Option<bool> {
        self.capture_status().map(|status| status.registered)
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
    }

    fn start(&mut self, ctx: &egui::Context, change: Option<Change>, probe_render: bool) {
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        let live_job = if change
            .as_ref()
            .is_some_and(|change| change.target == Target::Render)
        {
            self.live_render.pending = false;
            self.live_render.error = None;
            self.live_render.last_attempt = None;
            self.live_render.job.take()
        } else {
            None
        };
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
            let statuses = files.map(|files| {
                Target::ALL.map(|target| {
                    read_status(&files, target, probe_render && target == Target::Render)
                })
            });
            let _ = tx.send(Report {
                statuses,
                change,
                probed_render: probe_render,
            });
            ctx.request_repaint();
        });
        match task {
            Ok(_) => {
                self.error = None;
                self.job = Some(rx);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub(super) fn ui(&mut self, ui: &mut egui::Ui, saved: &Saved, target: Target) {
        self.ensure_status(ui.ctx());
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.strong(target.label());
            ui.label(t(
                "在 Windows 录音链路中处理。直播软件可以直接选同一支麦克风，双耳效果需要录音链路保留左右声道。",
                "Processes the Windows capture stream. Streaming apps can use the same microphone. Binaural audio requires both channels to reach the app.",
            ));
            let busy = self.job.is_some();
            let mut selected = None;
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy, egui::Button::new(t("刷新状态", "Refresh status"))).clicked() {
                    selected = Some(None);
                }
                if busy {
                    ui.spinner();
                }
            });
            let error_color = ui.visuals().error_fg_color;
            if let Some(error) = &self.error {
                ui.colored_label(error_color, error);
            }
            if let Some(report) = &self.report {
                match &report.statuses {
                    Ok(statuses) => {
                        let index = usize::from(target == Target::Render);
                        match &statuses[index] {
                            Ok(status) => {
                                if let Some(change) = status_row(ui, target, status, saved, busy) {
                                    match change {
                                        Ok(change) => selected = Some(Some(change)),
                                        Err(error) => self.error = Some(error),
                                    }
                                }
                            }
                            Err(error) => { ui.colored_label(error_color, error); }
                        }
                    }
                    Err(error) => { ui.colored_label(error_color, error); }
                }
                if let Some((_, action, result)) =
                    report.change.as_ref().filter(|(changed, _, _)| *changed == target)
                {
                    match result {
                        Ok(()) => {
                            let message = match action {
                                Action::Install => t(
                                    "端点配置已写入。请重启 Windows，再打开录音或播放应用验证效果。",
                                    "Endpoint settings saved. Restart Windows, then open a capture or playback app to verify the effect.",
                                ),
                                Action::Update => t(
                                    "配置已写入。请关闭并重新打开使用此设备的录音或播放，验证效果。",
                                    "Settings saved. Close and reopen apps using this device to verify the effect.",
                                ),
                                Action::Remove => t(
                                    "端点配置已移除。请重启 Windows 让卸载生效。",
                                    "Endpoint settings removed. Restart Windows to complete removal.",
                                ),
                                Action::Stop => t("已停止处理麦克风", "Microphone processing stopped"),
                                Action::Start => unreachable!("render uses its own start control"),
                            };
                            ui.label(format!("{} · {message}", target.label()));
                        }
                        Err(error) => { ui.colored_label(error_color, format!("{} · {error}", target.label())); }
                    }
                }
            }
            if let Some(change) = selected {
                self.start(ui.ctx(), change, false);
            }
        });
    }

    pub(super) fn ui_listen(&mut self, ui: &mut egui::Ui, saved: &Saved) {
        if self.job.is_none()
            && self.error.is_none()
            && self
                .report
                .as_ref()
                .is_none_or(|report| !report.probed_render)
        {
            self.start(ui.ctx(), None, true);
        }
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
                && (status.installed_dll_matches == Some(false) || !status.controller_writable)
        });
        let busy = self.job.is_some();
        let mut clicked = false;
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
                    if active && !update { status.controller_writable } else { status.can_enable_locally() }
                });
                clicked = ui
                    .add_enabled(!busy, egui::Button::new(label).min_size(egui::vec2(96.0, 30.0)))
                    .on_hover_text(if local {
                        t("使用当前设备上已安装的效果。", "Use the effect installed on this device.")
                    } else {
                        t("安装或更新需要管理员授权，Windows 音频服务可能短暂重启。", "Installing or updating requires administrator approval and may briefly restart Windows Audio.")
                    })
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
                    } else if status.state == "Ready" && status.controller_active != Some(false) {
                        ui.weak(t(
                            "已注册，等待 Windows 播放链路加载效果。",
                            "Registered. Waiting for the Windows playback graph to load the effect.",
                        ));
                    } else {
                        ui.weak(status.label());
                    }
                    if !status.runtime_error.is_empty() && status.registered {
                        ui.weak(&status.runtime_error);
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
        if clicked {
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
                effect_settings(saved, Target::Render).map(|config| Change {
                    action: Action::Start,
                    target: Target::Render,
                    expected_endpoint,
                    config: Some(config),
                    local: ready.is_some_and(Status::can_enable_locally),
                })
            };
            match change {
                Ok(change) => {
                    if matches!(change.action, Action::Start) {
                        self.live_render.params = Some(saved.params.clone());
                    }
                    self.start(ui.ctx(), Some(change), true);
                }
                Err(error) => self.error = Some(error),
            }
        }
    }
}

fn status_row(
    ui: &mut egui::Ui,
    target: Target,
    status: &Status,
    saved: &Saved,
    busy: bool,
) -> Option<Result<Change, String>> {
    if matches!(target, Target::Capture) && status.role == "Console" {
        ui.weak(t(
            "未找到默认通信麦克风，使用系统默认录音设备。",
            "Using the default recording device because a communications microphone is unavailable.",
        ));
    }
    if !status.name.is_empty() {
        ui.label(&status.name);
    }
    ui.label(status.label());
    if !status.bound_id.is_empty() && !status.bound_id.eq_ignore_ascii_case(&status.endpoint_id) {
        let device = if status.bound_name.is_empty() {
            &status.bound_id
        } else {
            &status.bound_name
        };
        ui.label(format!("{} · {device}", t("已绑定设备", "Attached device")));
    }
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        let install = !busy && status.state == "NotInstalled" && !status.endpoint_id.is_empty();
        let update = !busy && status.registered && status.state == "Ready";
        if ui
            .add_enabled(
                install,
                egui::Button::new(t("安装并启用", "Install and enable")),
            )
            .clicked()
        {
            action = Some(Action::Install);
        }
        let update_label = if status.controller_active == Some(false) {
            t("启用麦克风效果", "Enable microphone effect")
        } else {
            t("应用当前参数", "Apply current settings")
        };
        if ui
            .add_enabled(update, egui::Button::new(update_label))
            .clicked()
        {
            action = Some(Action::Update);
        }
        if ui
            .add_enabled(
                !busy && status.controller_writable && status.controller_active == Some(true),
                egui::Button::new(t("停止处理", "Stop processing")),
            )
            .clicked()
        {
            action = Some(Action::Stop);
        }
        if ui
            .add_enabled(
                !busy && status.registered,
                egui::Button::new(t("卸载", "Remove")),
            )
            .clicked()
        {
            action = Some(Action::Remove);
        }
    });
    action.map(|action| {
        let expected_endpoint =
            matches!(action, Action::Install | Action::Update).then(|| status.endpoint_id.clone());
        let config = match action {
            Action::Install | Action::Update => Some(effect_settings(saved, target)?),
            Action::Remove | Action::Stop => None,
            Action::Start => unreachable!("render uses its own start control"),
        };
        Ok(Change {
            action,
            target,
            expected_endpoint,
            config,
            local: matches!(action, Action::Stop)
                || (matches!(action, Action::Update) && status.can_enable_locally()),
        })
    })
}

fn effect_settings(saved: &Saved, target: Target) -> Result<String, String> {
    let snapshot = Saved {
        params: saved.params.clone(),
        dry: target == Target::Capture && saved.dry,
        in_channel: saved.in_channel,
        rt_duo_ms: saved.rt_duo_ms,
        mix_follow: saved.mix_follow,
        mix_balance: saved.mix_balance,
        ..Saved::default()
    };
    ron::to_string(&snapshot).map_err(|e| e.to_string())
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
    let result = command.output().map_err(|e| e.to_string())?;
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

fn apply_change(files: &ApoFiles, change: &Change) -> Result<(), String> {
    if change.local {
        let capture = change.target == Target::Capture;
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
            !matches!(change.action, Action::Stop),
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
        Action::Start | Action::Install | Action::Update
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
            Action::Start | Action::Install | Action::Update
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
            "默认设备已切换，或有驱动效果冲突。请刷新状态。",
            "The default changed or driver effects conflict. Refresh the status.",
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
            "Windows 未确认播放效果。请再次启动重试。",
            "Windows did not confirm the playback effect. Press Start to retry.",
        ),
        Some(9) => t(
            "无法验证当前 auto-asmr 进程。请重新打开程序后重试。",
            "Could not verify the auto-asmr process. Reopen the app and try again.",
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
