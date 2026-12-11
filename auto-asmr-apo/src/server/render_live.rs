//! 在非音频线程准备录音和播放效果，用原子指针把引擎交给音频线程。

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use auto_asmr::apo_live::{ApoTelemetryExchange, CaptureTelemetryWriter, RenderTelemetryWriter};
use auto_asmr::config::{self, Saved};
use auto_asmr::dsp::lin_to_db;

use crate::processor::{update_peak, Direction, Format, StreamProcessor, BLOCK};

const POLL_INTERVAL: Duration = Duration::from_millis(60);
const FADE_MS: usize = 20;

#[derive(Default)]
struct Exchange {
    /// 工作线程只发布最后一个准备好的引擎。
    pending: AtomicPtr<StreamProcessor>,
    /// 旧引擎由音频线程交给工作线程释放。
    retired: AtomicPtr<StreamProcessor>,
    stopped: AtomicBool,
    telemetry: ApoTelemetryExchange,
}

impl Exchange {
    fn drop_pointer(ptr: *mut StreamProcessor) {
        if !ptr.is_null() {
            // Only the thread that removed the pointer from the slot owns it.
            drop(unsafe { Box::from_raw(ptr) });
        }
    }
}

impl Drop for Exchange {
    fn drop(&mut self) {
        Self::drop_pointer(*self.pending.get_mut());
        Self::drop_pointer(*self.retired.get_mut());
    }
}

pub(super) struct LiveAudio {
    current: Box<StreamProcessor>,
    next: Option<Box<StreamProcessor>>,
    scratch: [f32; BLOCK * 2],
    warm_frames: usize,
    fade_pos: usize,
    fade_frames: usize,
    channels: usize,
    direction: Direction,
    render_peaks: [f32; 2],
    exchange: Arc<Exchange>,
    worker: Option<JoinHandle<()>>,
}

fn read_config(_direction: Direction) -> Option<String> {
    #[cfg(not(test))]
    {
        match _direction {
            Direction::Capture => auto_asmr::apo_live::read_capture_config(),
            Direction::Render => auto_asmr::apo_live::read_render_config(),
        }
    }
    #[cfg(test)]
    {
        None
    }
}

fn prepare(
    direction: Direction,
    format: Format,
    max_frames: usize,
    config: Option<Saved>,
) -> Option<Box<StreamProcessor>> {
    catch_unwind(AssertUnwindSafe(|| {
        StreamProcessor::new(direction, format, max_frames, config).map(Box::new)
    }))
    .unwrap_or(None)
}

impl LiveAudio {
    pub(super) fn new(
        direction: Direction,
        format: Format,
        max_frames: usize,
        baseline: Option<Saved>,
    ) -> Option<Self> {
        Self::with_config_reader(direction, format, max_frames, baseline, move || {
            read_config(direction)
        })
    }

    fn with_config_reader(
        direction: Direction,
        format: Format,
        max_frames: usize,
        baseline: Option<Saved>,
        read: impl Fn() -> Option<String> + Send + 'static,
    ) -> Option<Self> {
        let mut last = read();
        let initial_config = last.as_deref().and_then(|text| config::parse(text).ok());
        let current = initial_config
            .and_then(|saved| prepare(direction, format, max_frames, Some(saved)))
            .or_else(|| prepare(direction, format, max_frames, baseline))?;
        let exchange = Arc::new(Exchange::default());
        let background = exchange.clone();
        let worker = thread::Builder::new()
            .name("auto-asmr APO settings".into())
            .spawn(move || {
                let mut capture_display = CaptureTelemetryWriter::default();
                let mut render_display = RenderTelemetryWriter::default();
                let mut displayed = 0;
                while !background.stopped.load(Ordering::Acquire) {
                    Exchange::drop_pointer(background.retired.swap(null_mut(), Ordering::AcqRel));
                    if let Some(telemetry) = background.telemetry.load(&mut displayed) {
                        match direction {
                            Direction::Capture => capture_display.publish(telemetry),
                            Direction::Render => render_display.publish(telemetry),
                        }
                    }
                    if let Some(text) = read() {
                        if last.as_deref() != Some(text.as_str()) {
                            if let Ok(saved) = config::parse(&text) {
                                if let Some(next) =
                                    prepare(direction, format, max_frames, Some(saved))
                                {
                                    let previous = background
                                        .pending
                                        .swap(Box::into_raw(next), Ordering::AcqRel);
                                    Exchange::drop_pointer(previous);
                                }
                            }
                            // A failed/partial registry read leaves the last active
                            // settings in place. An invalid payload needn't be re-parsed.
                            last = Some(text);
                        }
                    }
                    thread::park_timeout(POLL_INTERVAL);
                }
            })
            .ok();
        Some(Self {
            current,
            next: None,
            scratch: [0.0; BLOCK * 2],
            warm_frames: 0,
            fade_pos: 0,
            fade_frames: (format.sample_rate as usize * FADE_MS).div_ceil(1_000),
            channels: format.channels,
            direction,
            render_peaks: [0.0; 2],
            exchange,
            worker,
        })
    }

    pub(super) fn latency_hns(&self) -> i64 {
        self.current.latency_hns()
    }

    pub(super) fn effect_active(&self) -> bool {
        self.current.effect_active()
    }

    pub(super) fn process(&mut self, samples: &mut [f32], silent: bool) -> bool {
        if self.direction == Direction::Render {
            let input = if silent { &[] } else { &*samples };
            self.render_peaks[0] = update_peak(self.render_peaks[0], input);
        }
        let quiet = self.process_transition(samples, silent);
        let mut snapshot = self.current.telemetry();
        if self.direction == Direction::Render {
            // 读取实际输出，包括 Windows 音频图要求的固定延迟及引擎间淡变。
            self.render_peaks[1] = update_peak(self.render_peaks[1], samples);
            snapshot.telemetry.in_db = lin_to_db(self.render_peaks[0]);
            snapshot.telemetry.out_db = lin_to_db(self.render_peaks[1]);
        }
        self.exchange.telemetry.store(snapshot);
        quiet
    }

    fn process_transition(&mut self, samples: &mut [f32], silent: bool) -> bool {
        if self.next.is_none() && self.exchange.retired.load(Ordering::Acquire).is_null() {
            let pending = self.exchange.pending.swap(null_mut(), Ordering::AcqRel);
            if !pending.is_null() {
                let mut next = unsafe { Box::from_raw(pending) };
                next.continue_motion_from(&self.current);
                self.next = Some(next);
                self.warm_frames = self.current.latency_frames();
                self.fade_pos = 0;
            }
        }
        let Some(next) = &mut self.next else {
            return self.current.process(samples, silent);
        };
        let mut quiet = true;
        for block in samples.chunks_mut(BLOCK * self.channels) {
            let fresh = &mut self.scratch[..block.len()];
            fresh.copy_from_slice(block);
            self.current.process(block, silent);
            next.process(fresh, silent);
            for (frame, new_frame) in block
                .chunks_exact_mut(self.channels)
                .zip(fresh.chunks_exact(self.channels))
            {
                if self.warm_frames != 0 {
                    self.warm_frames -= 1;
                } else {
                    self.fade_pos = (self.fade_pos + 1).min(self.fade_frames);
                    let gain = self.fade_pos as f32 / self.fade_frames as f32;
                    for (sample, &new_sample) in frame.iter_mut().zip(new_frame) {
                        *sample = (1.0 - gain) * *sample + gain * new_sample;
                    }
                }
                quiet &= frame.iter().all(|&sample| sample == 0.0);
            }
        }
        if self.fade_pos == self.fade_frames {
            if let Some(next) = self.next.take() {
                let retired = std::mem::replace(&mut self.current, next);
                // The retired slot was empty when this transition started and only
                // this callback writes it. The worker will free the old engine.
                self.exchange
                    .retired
                    .store(Box::into_raw(retired), Ordering::Release);
            }
        }
        quiet
    }
}

impl Drop for LiveAudio {
    fn drop(&mut self) {
        self.exchange.stopped.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Instant;

    use auto_asmr::dsp::params::{MotionMode, Params};

    #[test]
    fn live_render_switches_a_running_graph_to_new_settings_and_dry_at_fixed_latency() {
        let rate = 48_000;
        let format = Format {
            channels: 2,
            sample_rate: rate,
        };
        let fixed = |azimuth| Saved {
            params: Params {
                mode: MotionMode::Manual,
                manual_az: azimuth,
                manual_dist: 0.20,
                auto_level: false,
                room: false,
                ..Params::default()
            },
            ..Saved::default()
        };
        let left = fixed(270.0);
        let right = fixed(90.0);
        let tail = Saved {
            params: Params {
                denoise: true,
                static_ambience: true,
                ..left.params.clone()
            },
            ..left.clone()
        };
        let dry = Saved {
            dry: true,
            ..Saved::default()
        };
        let read = Arc::new(Mutex::new(None));
        let inject = read.clone();
        let mut graph = LiveAudio::with_config_reader(
            Direction::Render,
            format,
            BLOCK,
            Some(left),
            move || inject.lock().unwrap().clone(),
        )
        .unwrap();
        let latency = graph.latency_hns();
        assert_eq!(
            StreamProcessor::new(Direction::Render, format, BLOCK, Some(tail))
                .unwrap()
                .latency_hns(),
            latency
        );
        let mut cursor = 0;
        let mut run = |graph: &mut LiveAudio| {
            let mut waveform = [0.0; BLOCK * 2];
            for frame in waveform.chunks_exact_mut(2) {
                let sample = 0.15 * (cursor as f32 * 0.25).sin();
                frame.fill(sample);
                cursor += 1;
            }
            graph.process(&mut waveform, false);
            let (left, right) = waveform
                .chunks_exact(2)
                .fold((0.0, 0.0), |(left, right), f| {
                    (left + f[0] * f[0], right + f[1] * f[1])
                });
            left / right
        };
        let mut ratio = 0.0;
        for _ in 0..30 {
            ratio = run(&mut graph);
        }
        assert!(ratio > 2.0, "left ratio {ratio}");
        *read.lock().unwrap() = Some(config::to_text(&right).unwrap());
        wait_for_update(&graph);
        for _ in 0..90 {
            ratio = run(&mut graph);
        }
        assert!(ratio < 0.5, "right ratio {ratio}");
        assert_eq!(graph.latency_hns(), latency);
        *read.lock().unwrap() = Some(config::to_text(&dry).unwrap());
        wait_for_update(&graph);
        for _ in 0..18 {
            ratio = run(&mut graph);
        }
        assert_eq!(ratio, 1.0);
        assert_eq!(graph.latency_hns(), latency);
        assert!(!graph.effect_active());
    }

    #[test]
    fn automatic_motion_resumes_from_manual_and_keeps_time_after_other_edits() {
        let rate = 48_000;
        let format = Format {
            channels: 2,
            sample_rate: rate,
        };
        let settings = Saved {
            params: Params {
                mode: MotionMode::Manual,
                manual_az: 270.0,
                manual_dist: 0.20,
                orbit_radius: 0.20,
                orbit_period: 2.0,
                room: false,
                auto_level: false,
                micro: 0.0,
                height: 0.0,
                updown: 0.0,
                pause_motion: 1.0,
                ..Params::default()
            },
            ..Saved::default()
        };
        let read = Arc::new(Mutex::new(None));
        let inject = read.clone();
        let mut graph = LiveAudio::with_config_reader(
            Direction::Render,
            format,
            BLOCK,
            Some(settings.clone()),
            move || inject.lock().unwrap().clone(),
        )
        .unwrap();
        let mut cursor = 0;
        let mut render = |graph: &mut LiveAudio| {
            let mut input = [0.0; BLOCK * 2];
            for frame in input.chunks_exact_mut(2) {
                let time = cursor as f32 * std::f32::consts::TAU / rate as f32;
                frame.fill(
                    0.05 * ((330.0 * time).sin() + (1175.0 * time).sin() + (3373.0 * time).sin()),
                );
                cursor += 1;
            }
            graph.process(&mut input, false);
            let (left, right) = input
                .chunks_exact(2)
                .fold((0.0, 0.0), |(left, right), frame| {
                    (left + frame[0].powi(2), right + frame[1].powi(2))
                });
            (
                graph.current.pose().unwrap().az,
                10.0 * (left / right).log10(),
            )
        };
        for _ in 0..30 {
            render(&mut graph);
        }
        let mut automatic = settings;
        automatic.params.mode = MotionMode::Orbit;
        *read.lock().unwrap() = Some(config::to_text(&automatic).unwrap());
        wait_for_update(&graph);
        let (mut angle, mut variation) = (270.0, (f32::MAX, f32::MIN));
        for step in 0..265 {
            let (azimuth, difference) = render(&mut graph);
            if step == 8 {
                assert!(
                    azimuth > 240.0 && difference > 3.0,
                    "transition began at {azimuth}°, {difference} dB"
                );
            }
            angle = azimuth;
            variation = (variation.0.min(difference), variation.1.max(difference));
        }
        assert!(
            variation.0 < -3.0 && variation.1 > 3.0,
            "both ears must take turns dominating {variation:?}"
        );

        automatic.params.out_gain_db = -1.0;
        *read.lock().unwrap() = Some(config::to_text(&automatic).unwrap());
        wait_for_update(&graph);
        let mut next = angle;
        for _ in 0..13 {
            next = render(&mut graph).0;
        }
        let moved = (next - angle).rem_euclid(360.0);
        assert!(
            (22.0..28.0).contains(&moved),
            "gain edit displaced orbit {angle}° → {next}°"
        );
    }

    #[test]
    fn live_capture_publishes_both_dragged_sources_and_bypass_in_the_same_graph() {
        use auto_asmr::dsp::mix::Voice;

        let format = Format {
            channels: 2,
            sample_rate: 44_100,
        };
        let settings = Saved {
            params: Params {
                mode: MotionMode::Manual,
                manual_az: 270.0,
                auto_level: false,
                room: false,
                micro: 0.0,
                sway: 0.0,
                sway_follow: 0.0,
                ..Params::default()
            },
            ..Saved::default()
        };
        let config = Arc::new(Mutex::new(None));
        let reader = config.clone();
        let mut graph = LiveAudio::with_config_reader(
            Direction::Capture,
            format,
            BLOCK,
            Some(settings.clone()),
            move || reader.lock().unwrap().clone(),
        )
        .unwrap();
        let latency = graph.latency_hns();
        let mut serial = 0;
        let mut read = |graph: &mut LiveAudio| {
            for _ in 0..30 {
                let mut audio = [0.125; BLOCK * 2];
                graph.process(&mut audio, false);
            }
            graph.exchange.telemetry.load(&mut serial).unwrap()
        };
        let mono = read(&mut graph);
        assert!(!mono.dry && mono.voices.is_none());
        assert!((mono.telemetry.az - 270.0).abs() < 1.0);
        assert!(mono.telemetry.in_db > -30.0);
        let duo = Saved {
            rt_duo_ms: 80.0,
            apo_capture_voices: Some([
                Voice {
                    az: 220.0,
                    dist: Some(0.09),
                    gain_db: 0.0,
                },
                Voice {
                    az: 120.0,
                    dist: Some(0.13),
                    gain_db: 0.0,
                },
            ]),
            ..settings
        };
        *config.lock().unwrap() = Some(config::to_text(&duo).unwrap());
        wait_for_update(&graph);
        let measurement = read(&mut graph);
        let [left, right] = measurement.voices.unwrap();
        assert!(
            (left[0] - 220.0).abs() < 1.0 && (right[0] - 120.0).abs() < 1.0,
            "updated sources {left:?} and {right:?}"
        );
        assert_eq!(graph.latency_hns(), latency);
        let dry = Saved { dry: true, ..duo };
        *config.lock().unwrap() = Some(config::to_text(&dry).unwrap());
        wait_for_update(&graph);
        let measurement = read(&mut graph);
        assert!(measurement.dry && !graph.effect_active());
        assert!((measurement.telemetry.out_db - 20.0 * 0.125_f32.log10()).abs() < 0.1);
        assert_eq!(graph.latency_hns(), latency);
        assert_eq!(measurement.latency_ms, latency as f32 / 10_000.0);
    }

    #[test]
    fn live_render_meters_track_the_received_and_delayed_output_samples() {
        let format = Format {
            channels: 2,
            sample_rate: 48_000,
        };
        let settings = Saved {
            params: Params {
                room: false,
                auto_level: false,
                ..Params::default().style_music()
            },
            ..Saved::default()
        };
        let mut graph =
            LiveAudio::with_config_reader(Direction::Render, format, BLOCK, Some(settings), || {
                None
            })
            .unwrap();
        let mut serial = 0;
        let mut block = [0.25; BLOCK * 2];
        assert!(
            graph.process(&mut block, false),
            "the first block is delayed"
        );
        let snapshot = graph.exchange.telemetry.load(&mut serial).unwrap();
        assert_eq!(snapshot.telemetry.in_db, lin_to_db(0.25));
        assert_eq!(snapshot.telemetry.out_db, lin_to_db(0.0));
        assert_eq!(snapshot.latency_ms, graph.latency_hns() as f32 / 10_000.0);

        let mut expected_peak = 0.0;
        for callback in 0..20 {
            for (sample, frame) in block.chunks_exact_mut(2).enumerate() {
                let phase = 0.164 * (callback * BLOCK + sample) as f32;
                frame.copy_from_slice(&[0.25 * phase.sin(), 0.5 * phase.cos()]);
            }
            graph.process(&mut block, false);
            expected_peak = update_peak(expected_peak, &block);
        }
        let snapshot = graph.exchange.telemetry.load(&mut serial).unwrap();
        assert_eq!(snapshot.telemetry.out_db, lin_to_db(expected_peak));
        assert!(snapshot.telemetry.out_db > -100.0);
        let [[left, _, _, _], [right, _, _, _]] = snapshot.voices.unwrap();
        assert!((left - 315.0).abs() < 1.0 && (right - 45.0).abs() < 1.0);
    }

    fn wait_for_update(graph: &LiveAudio) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while graph.exchange.pending.load(Ordering::Acquire).is_null() {
            assert!(
                Instant::now() < deadline,
                "settings thread did not publish an update"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}
