//! Windows 收听方式和端点只记在本机，不随效果配置导出到别的电脑。

use super::{t, App, DeviceInfo, Realtime, Telemetry};
use eframe::egui;
use std::time::{Duration, Instant};

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(super) struct Options {
    pub enabled: bool,
    source: String,
    output: String,
    auto_switch: bool,
    #[serde(skip)]
    last_check: Option<Instant>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: false,
            source: String::new(),
            output: String::new(),
            auto_switch: true,
            last_check: None,
        }
    }
}

fn looks_virtual(device: &DeviceInfo) -> bool {
    let name = device.name.to_lowercase();
    [
        "audiorelay",
        "vb-audio",
        "voicemeeter",
        "virtual audio",
        "virtual cable",
        "虚拟声卡",
    ]
    .iter()
    .any(|marker| name.contains(marker))
}

impl Options {
    fn suggest(&mut self, list: &[DeviceInfo]) {
        if self.source.is_empty() {
            if let Some(d) = list.iter().find(|d| looks_virtual(d)) {
                self.source.clone_from(&d.id);
            }
        }
        // 不用别的设备顶替已经断开的耳机，防止声音意外外放。
        if self.output.is_empty() {
            if let Some(d) = list
                .iter()
                .find(|d| d.is_default && !looks_virtual(d) && d.id != self.source)
            {
                self.output.clone_from(&d.id);
            }
        }
    }

    pub fn check(&mut self, rt: &mut Realtime) {
        if self.last_check.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
            self.last_check = Some(Instant::now());
            if let Err(e) = rt.check_virtual_route(&self.source, &self.output) {
                rt.shared.record_error(e);
            }
        }
    }
}

fn device_picker(ui: &mut egui::Ui, label: &str, id: &str, list: &[DeviceInfo], selection: &mut String) {
    ui.horizontal(|ui| {
        ui.label(label);
        let text = list
            .iter()
            .find(|d| d.id == *selection)
            .map(|d| d.name.as_str())
            .unwrap_or_else(|| {
                if selection.is_empty() {
                    t("请选择播放设备", "Select playback device")
                } else {
                    t("设备未找到，请刷新", "Device missing, refresh list")
                }
            });
        egui::ComboBox::from_id_salt(id)
            .width(290.0)
            .truncate()
            .selected_text(text)
            .show_ui(ui, |ui| {
                for d in list {
                    ui.selectable_value(selection, d.id.clone(), &d.name);
                }
            });
    });
}

impl App {
    pub(super) fn ui_listen(&mut self, ui: &mut egui::Ui) {
        let before = self.virtual_listen.enabled;
        let can_switch = self.rt.is_none() && (before || self.apo.can_switch_listen());
        ui.horizontal_wrapped(|ui| {
            ui.label(t("收听方式", "Listen mode"));
            ui.add_enabled_ui(can_switch, |ui| {
                let apo = t("系统音效（Windows APO）", "System effect (Windows APO)");
                let cable = t("兼容收听（虚拟声卡）", "Compatibility (virtual cable)");
                egui::ComboBox::from_id_salt("listen_mode")
                    .selected_text(if before { cable } else { apo })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.virtual_listen.enabled, false, apo);
                        ui.selectable_value(&mut self.virtual_listen.enabled, true, cable);
                    });
            })
            .response
            .on_disabled_hover_text(t(
                "请先停止收听或等待检测完成",
                "Stop listening or wait for detection to finish",
            ));
        });
        if before != self.virtual_listen.enabled {
            self.listen_has_pose = false;
            self.pair_tele.clear();
            self.trail.clear();
            self.view3d.clear_trail();
            self.status.clear();
            if before {
                self.apo.refresh_render_on_open();
            } else {
                self.reload_devices();
            }
        }
        if self.virtual_listen.enabled {
            self.ui_virtual_listen(ui);
        } else {
            self.ui_apo_listen(ui);
        }
    }

    fn ui_virtual_listen(&mut self, ui: &mut egui::Ui) {
        let running = self.rt.is_some();
        let mut clicked = false;
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(!running, |ui| {
                let list = &self.devices.outputs;
                let opts = &mut self.virtual_listen;
                opts.suggest(list);
                device_picker(
                    ui,
                    t("虚拟播放设备", "Virtual playback"),
                    "loopback_src",
                    list,
                    &mut opts.source,
                );
                device_picker(
                    ui,
                    t("实际输出设备", "Output device"),
                    "loopback_dst",
                    list,
                    &mut opts.output,
                );
                ui.checkbox(
                    &mut opts.auto_switch,
                    t(
                        "启动时自动切换默认播放设备，停止后恢复",
                        "Switch default playback on start and restore on stop",
                    ),
                );
            });
            let opts = &self.virtual_listen;
            let list = &self.devices.outputs;
            let source = list.iter().find(|d| d.id == opts.source);
            let same = source.is_some() && opts.source == opts.output;
            let ready = source.is_some() && !same && list.iter().any(|d| d.id == opts.output);
            if same {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    t(
                        "请为采集和输出选择不同的设备，避免音频回环。",
                        "Choose different devices for capture and output to prevent feedback.",
                    ),
                );
            } else if source.is_none() {
                ui.label(t(
                    "请选择 AudioRelay 或 VB-CABLE 等虚拟声卡的播放端，安装后点「刷新」。",
                    "Select a virtual playback device such as AudioRelay or VB-CABLE. Refresh after installation.",
                ));
            } else if !source.is_some_and(looks_virtual) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    t(
                        "请确认选中的是虚拟声卡。实体扬声器会同时放出原声。",
                        "Check that this is a virtual cable. Physical speakers also play the original audio.",
                    ),
                );
            }
            if !opts.auto_switch {
                ui.weak(t(
                    "仅处理发往虚拟声卡的声音。可在 Windows 音量合成器中单独设置播放器的输出。",
                    "Only audio sent to the virtual cable is processed. Route individual apps in Windows Volume Mixer.",
                ));
            }
            ui.horizontal_wrapped(|ui| {
                let label = if running {
                    t("停止", "Stop")
                } else {
                    t("启动", "Start")
                };
                clicked = ui
                    .add_enabled(
                        running || ready,
                        egui::Button::new(label).min_size(egui::vec2(96.0, 30.0)),
                    )
                    .clicked();
                if let Some(rt) = &self.rt {
                    ui.label(format!(
                        "WASAPI · {} Hz → 48000 Hz → {} Hz",
                        rt.info.in_rate, rt.info.out_rate
                    ));
                } else if ui.button(t("刷新", "Refresh")).clicked() {
                    self.reload_devices();
                }
            });
            if let Some(error) = &self.listen_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        });
        if clicked {
            if running {
                self.status = t("已停止收听", "Listening stopped").into();
                self.stop();
            } else {
                self.sync_params();
                let opts = &self.virtual_listen;
                self.listen_error = None;
                match Realtime::start_virtual_listen(
                    &opts.source,
                    &opts.output,
                    opts.auto_switch,
                    self.s.buffer,
                    self.cfg.clone(),
                ) {
                    Ok(rt) => {
                        self.status = format!("{} → {}", rt.info.input_name, rt.info.output_name);
                        self.rt = Some(rt);
                    }
                    Err(e) => {
                        self.status = e.clone();
                        self.listen_error = Some(e);
                    }
                }
            }
        }
        if self.rt.is_none() {
            let (az, el, r) = crate::dsp::tone::rest_pose(&self.s.params).0;
            self.tele = Telemetry {
                az,
                el,
                r,
                in_db: -120.0,
                out_db: -120.0,
                ..Default::default()
            };
        }
        self.ui_status(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_virtual_source_but_never_replaces_disconnected_headphones() {
        let device = |name: &str, is_default| DeviceInfo {
            name: name.into(),
            id: name.into(),
            is_default,
        };
        let mut opts = Options::default();
        opts.suggest(&[device("Headphones", true), device("Monitor", false)]);
        assert!(opts.source.is_empty());
        opts.suggest(&[device("Speakers", true), device("AudioRelay", false)]);
        assert_eq!(opts.source, "AudioRelay");
        assert_eq!(opts.output, "Headphones");
    }
}
