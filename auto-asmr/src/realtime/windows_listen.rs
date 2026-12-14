//! WASAPI 对播放端点调用 build_input_stream 会开启 LOOPBACK。两端都用具体的播放设备，
//! 绝不使用会跟随系统默认输出变化的句柄，否则切换默认设备时可能把自己的输出重新录进去。

use super::{
    build_in_stereo, build_out, device_name, err_text, pick_config, windows_route, Realtime, RtInfo, StreamError,
};
use crate::dsp::engine::{EngineConfig, PostMode};
use crate::dsp::solo::Solo;
use crate::dsp::FS_USIZE;
use crate::live::{stereo_sink, Proc, Pump, Shared, Source};
use crate::spsc;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{HostId, SampleFormat};
use std::sync::Arc;

fn endpoints(source: &str, output: &str) -> Result<(cpal::Device, cpal::Device), String> {
    if source.eq_ignore_ascii_case(output) {
        return Err("虚拟播放设备和实际输出不能相同，否则会产生音频回环".into());
    }
    let host = cpal::host_from_id(HostId::Wasapi).map_err(|e| e.to_string())?;
    let mut input_dev = None;
    let mut output_dev = None;
    for dev in host.output_devices().map_err(|e| e.to_string())? {
        let Ok(id) = dev.id() else { continue };
        let id = id.to_string();
        if id == source {
            input_dev = Some(dev);
        } else if id == output {
            output_dev = Some(dev);
        }
    }
    Ok((
        input_dev.ok_or("虚拟播放设备不可用，请刷新设备列表")?,
        output_dev.ok_or("实际输出设备不可用，请重新连接后刷新设备列表")?,
    ))
}

impl Realtime {
    pub fn start_virtual_listen(
        source: &str,
        output: &str,
        auto_switch: bool,
        buffer: u32,
        cfg: Arc<EngineConfig>,
    ) -> Result<Self, String> {
        let (src, dst) = endpoints(source, output)?;
        // 回环的格式来自播放端点的共享混音格式。环形缓冲始终为 48 kHz、双声道 f32。
        let format = src
            .default_output_config()
            .map_err(|e| err_text("读取虚拟播放设备格式失败", e))?;
        let mut capture = format.config();
        let input_format = format.sample_format();
        if capture.channels != 2 {
            return Err("请在 Windows 声音设置中把虚拟播放设备设为双声道（建议 48000 Hz）".into());
        }
        capture.buffer_size = super::buffer_size(buffer, format.buffer_size(), true, capture.sample_rate, true);
        let (playback, output_format) = pick_config(&dst, false, buffer)?;
        if playback.channels < 2 {
            return Err("请选择立体声输出设备，蓝牙耳机请使用 Stereo 模式".into());
        }
        let info = RtInfo {
            input_name: device_name(&src).unwrap_or_default(),
            output_name: device_name(&dst).unwrap_or_default(),
            in_rate: capture.sample_rate,
            out_rate: playback.sample_rate,
            in_channels: capture.channels,
            out_channels: playback.channels,
            ..RtInfo::default()
        };
        let shared = Arc::new(Shared::new(cfg.clone()));
        let (tx_l, rx_l) = spsc::channel(FS_USIZE);
        let (tx_r, rx_r) = spsc::channel(FS_USIZE);
        let sink = stereo_sink(capture.sample_rate, tx_l, tx_r, shared.clone());
        let errors = shared.clone();
        let input = by_format!(input_format, build_in_stereo, &src, capture, sink, move |e| errors
            .stream_error("输入", e))
        .map_err(|e| err_text("无法打开 WASAPI 回环采集", e))?;

        let proc = Proc::Solo(Solo::new(cfg, PostMode::Realtime, 0.0).with_pair());
        let mut pump = Box::new(Pump::with_proc(
            Source::StereoRing(rx_l, rx_r),
            proc,
            shared.clone(),
            playback.sample_rate as f64,
        ));
        let fill = move |l: &mut [f32], r: &mut [f32]| pump.fill(l, r);
        let errors = shared.clone();
        let out = by_format!(
            output_format,
            build_out,
            &dst,
            playback,
            false,
            fill,
            shared.clone(),
            move |e| errors.stream_error("输出", e)
        )
        .map_err(|e| err_text("打开收听输出失败", e))?;
        input.play().map_err(|e| err_text("启动回环采集失败", e))?;
        out.play().map_err(|e| err_text("启动收听输出失败", e))?;

        // 先开好两条流，再交给守护进程切换。按应用手动路由时不会启动守护进程。
        let route = if auto_switch {
            let id = src.id().map_err(|e| e.to_string())?;
            Some(windows_route::Guard::start(id.id())?)
        } else {
            None
        };
        Ok(Self {
            route,
            _input: Some(input),
            _output: Some(out),
            shared,
            info,
        })
    }

    pub fn restore_route(&mut self) -> Result<(), String> {
        self.route.take().map_or(Ok(()), windows_route::Guard::restore)
    }

    pub fn check_virtual_route(&mut self, source: &str, output: &str) -> Result<(), String> {
        if self.route.as_mut().is_some_and(windows_route::Guard::exited) {
            return Err("守护进程已退出，请检查 Windows 默认播放设备".into());
        }
        // 没有应用在播放时，WASAPI 回环可能没有回调，也不会及时报告设备已拔出。
        endpoints(source, output).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_is_rejected_even_if_id_case_differs() {
        let err = endpoints("wasapi:Same", "wasapi:SAME").err().unwrap();
        assert!(err.contains("回环"));
    }

    /// 手动指定两台空闲的测试播放设备。只送静音，不改变系统默认值。
    #[test]
    #[ignore = "需要两台空闲的 WASAPI 播放设备"]
    fn wasapi_loopback_on_test_devices() {
        use crate::dsp::params::Params;
        use std::sync::atomic::Ordering;
        let source = std::env::var("AUTO_ASMR_TEST_SOURCE").unwrap();
        let output = std::env::var("AUTO_ASMR_TEST_OUTPUT").unwrap();
        let cfg = Arc::new(EngineConfig::new(
            Params {
                out_gain_db: -60.0,
                auto_level: false,
                ..Params::default()
            },
            None,
        ));
        let mut rt = Realtime::start_virtual_listen(&source, &output, false, 256, cfg).unwrap();
        let _silence = super::super::silent_output(Some(&source)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(750));
        assert!(rt.route.is_none());
        rt.check_virtual_route(&source, &output).unwrap();
        assert_eq!(rt.shared.take_error(), None);
        assert_eq!(rt.info.in_channels, 2);
        assert!(rt.shared.in_frames.load(Ordering::Relaxed) > 0);
        assert!(rt.shared.out_frames.load(Ordering::Relaxed) > 0);
        println!(
            "{} Hz → {} Hz，软件延迟估计 {:.1} ms",
            rt.info.in_rate,
            rt.info.out_rate,
            rt.latency_ms()
        );
    }
}
