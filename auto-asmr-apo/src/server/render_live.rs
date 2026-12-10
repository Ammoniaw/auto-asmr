//! 在非音频线程准备播放效果，用原子指针把引擎交给音频线程。

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::sync::atomic::{fence, AtomicBool, AtomicPtr, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use auto_asmr::apo_live::{RenderPose, RenderPoseWriter};
use auto_asmr::config::{self, Saved};

use crate::processor::{Format, RenderProcessor, BLOCK};

const POLL_INTERVAL: Duration = Duration::from_millis(60);
const FADE_MS: usize = 20;

#[derive(Default)]
struct Exchange {
    /// 工作线程只发布最后一个准备好的引擎。
    pending: AtomicPtr<RenderProcessor>,
    /// 旧引擎由音频线程交给工作线程释放。
    retired: AtomicPtr<RenderProcessor>,
    stopped: AtomicBool,
    pose: PoseExchange,
}

/// 只有声音回调写入，后台读取时检测是否碰上跨字段更新。
#[derive(Default)]
struct PoseExchange {
    serial: AtomicUsize,
    values: [AtomicU32; 9],
    stereo: AtomicBool,
}

impl PoseExchange {
    fn store(&self, pose: RenderPose) {
        self.serial.fetch_add(1, Ordering::AcqRel);
        self.stereo.store(pose.sources.is_some(), Ordering::Relaxed);
        let [left, right] = pose.sources.unwrap_or_default();
        let values = [pose.az, pose.el, pose.r]
            .into_iter()
            .chain(left)
            .chain(right);
        for (slot, value) in self.values.iter().zip(values) {
            slot.store(value.to_bits(), Ordering::Relaxed);
        }
        self.serial.fetch_add(1, Ordering::Release);
    }

    fn load(&self, previous: &mut usize) -> Option<RenderPose> {
        let serial = self.serial.load(Ordering::Acquire);
        if serial == *previous || serial % 2 != 0 {
            return None;
        }
        let stereo = self.stereo.load(Ordering::Relaxed);
        let [az, el, r, a, b, c, d, e, f] =
            std::array::from_fn(|i| f32::from_bits(self.values[i].load(Ordering::Relaxed)));
        fence(Ordering::Acquire);
        if self.serial.load(Ordering::Relaxed) != serial {
            return None;
        }
        *previous = serial;
        Some(RenderPose {
            az,
            el,
            r,
            sources: stereo.then_some([[a, b, c], [d, e, f]]),
        })
    }
}

impl Exchange {
    fn drop_pointer(ptr: *mut RenderProcessor) {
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

pub(super) struct LiveRender {
    current: Box<RenderProcessor>,
    next: Option<Box<RenderProcessor>>,
    scratch: [f32; BLOCK * 2],
    warm_frames: usize,
    fade_pos: usize,
    fade_frames: usize,
    channels: usize,
    exchange: Arc<Exchange>,
    worker: Option<JoinHandle<()>>,
}

fn read_config() -> Option<String> {
    #[cfg(not(test))]
    {
        auto_asmr::apo_live::read_render_config()
    }
    #[cfg(test)]
    {
        None
    }
}

fn prepare(
    format: Format,
    max_frames: usize,
    config: Option<Saved>,
) -> Option<Box<RenderProcessor>> {
    catch_unwind(AssertUnwindSafe(|| {
        RenderProcessor::new(format, max_frames, config).map(Box::new)
    }))
    .unwrap_or(None)
}

impl LiveRender {
    pub(super) fn new(format: Format, max_frames: usize, baseline: Option<Saved>) -> Option<Self> {
        Self::with_config_reader(format, max_frames, baseline, read_config)
    }

    fn with_config_reader(
        format: Format,
        max_frames: usize,
        baseline: Option<Saved>,
        read: impl Fn() -> Option<String> + Send + 'static,
    ) -> Option<Self> {
        let mut last = read();
        let initial_config = last.as_deref().and_then(|text| config::parse(text).ok());
        let current = initial_config
            .and_then(|saved| prepare(format, max_frames, Some(saved)))
            .or_else(|| prepare(format, max_frames, baseline))?;
        let exchange = Arc::new(Exchange::default());
        let background = exchange.clone();
        let worker = thread::Builder::new()
            .name("auto-asmr APO settings".into())
            .spawn(move || {
                let mut display = None;
                let mut displayed_pose = 0;
                while !background.stopped.load(Ordering::Acquire) {
                    Exchange::drop_pointer(background.retired.swap(null_mut(), Ordering::AcqRel));
                    if let Some(pose) = background.pose.load(&mut displayed_pose) {
                        if display.is_none() {
                            display = RenderPoseWriter::open();
                        }
                        if let Some(display) = &mut display {
                            display.publish(pose);
                        }
                    }
                    if let Some(text) = read() {
                        if last.as_deref() != Some(text.as_str()) {
                            if let Ok(saved) = config::parse(&text) {
                                if let Some(next) = prepare(format, max_frames, Some(saved)) {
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
        let quiet = self.render(samples, silent);
        if let Some(pose) = self.current.pose() {
            self.exchange.pose.store(pose);
        }
        quiet
    }

    fn render(&mut self, samples: &mut [f32], silent: bool) -> bool {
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

impl Drop for LiveRender {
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
        let mut graph = LiveRender::with_config_reader(format, BLOCK, Some(left), move || {
            inject.lock().unwrap().clone()
        })
        .unwrap();
        let latency = graph.latency_hns();
        assert_eq!(
            RenderProcessor::new(format, BLOCK, Some(tail))
                .unwrap()
                .latency_hns(),
            latency
        );
        let mut cursor = 0;
        let mut run = |graph: &mut LiveRender| {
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
        let mut graph =
            LiveRender::with_config_reader(format, BLOCK, Some(settings.clone()), move || {
                inject.lock().unwrap().clone()
            })
            .unwrap();
        let mut cursor = 0;
        let mut render = |graph: &mut LiveRender| {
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

    fn wait_for_update(graph: &LiveRender) {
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
