//! 在 Windows 音频引擎的同一条流内复用实时 KU100 引擎。

use auto_asmr::apo_live::ApoTelemetry;
#[cfg(test)]
use auto_asmr::apo_live::{RenderPose, RenderTelemetry};
use auto_asmr::config::Saved;
use auto_asmr::dsp::ambience::AMBIENCE_DELAY;
use auto_asmr::dsp::engine::{EngineConfig, PostMode, Telemetry};
use auto_asmr::dsp::mix::{duo_setup, LiveMix, DUO_VOICES};
use auto_asmr::dsp::resample::Resampler;
use auto_asmr::dsp::voice::DENOISE_DELAY;
use auto_asmr::dsp::{lin_to_db, solo::Solo, FS_USIZE};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Capture,
    Render,
}

#[derive(Clone, Copy)]
pub(crate) struct Format {
    pub channels: usize,
    pub sample_rate: u32,
}

pub(crate) const BLOCK: usize = 512;
const HNS_PER_SECOND: usize = 10_000_000;

enum Spatializer {
    Mono(Box<Solo>),
    Duo(Box<LiveMix>),
    Playback(Box<Solo>),
}

impl Spatializer {
    fn new(direction: Direction, channels: usize, saved: Saved) -> Self {
        let config = Arc::new(EngineConfig::new(saved.params, None));
        if direction == Direction::Capture && saved.rt_duo_ms > 0.0 {
            let setup = duo_setup(
                &config,
                &saved.apo_capture_voices.unwrap_or(DUO_VOICES),
                saved.rt_duo_ms,
                saved.mix_follow,
                saved.mix_balance / 100.0,
                None,
            );
            let mut duo = LiveMix::new(&setup, true);
            if channels == 1 {
                duo.set_mono_output();
            }
            return Self::Duo(Box::new(duo));
        }

        let stereo = channels == 2 && config.params.stereo_width > 0.0;
        let mut solo = Solo::new(config, PostMode::Realtime, 0.0);
        if channels == 1 {
            solo.set_mono_output();
        }
        match direction {
            Direction::Capture => {
                solo.set_live(true);
                Self::Mono(Box::new(solo))
            }
            Direction::Render if channels == 1 => Self::Mono(Box::new(solo)),
            Direction::Render if stereo => Self::Playback(Box::new(solo.with_pair())),
            Direction::Render => Self::Playback(Box::new(solo)),
        }
    }

    fn latency(&self) -> usize {
        match self {
            Self::Mono(solo) | Self::Playback(solo) => solo.latency_samples(),
            Self::Duo(duo) => duo.latency_samples(),
        }
    }

    fn render(&mut self, input: [&[f32]; 2], left: &mut [f32], right: &mut [f32]) {
        match self {
            Self::Mono(solo) => solo.process_mono(input[0], left, right),
            Self::Duo(duo) => duo.process(input[0], left, right),
            Self::Playback(solo) => solo.process(input[0], input[1], left, right),
        }
    }
}

struct RateConversion {
    to_engine: [Resampler; 2],
    from_engine: [Resampler; 2],
    engine_input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
    padding: usize,
}

impl RateConversion {
    fn new(rate: usize, engine_capacity: usize) -> Self {
        let to_engine = std::array::from_fn(|_| Resampler::new(rate as f64, FS_USIZE as f64));
        let from_engine = std::array::from_fn(|_| Resampler::new(FS_USIZE as f64, rate as f64));
        // 两次插值需要的前视量统一算在端点采样率下，多留几个样本覆盖取整误差。
        let padding = to_engine[0].lookahead()
            + ((from_engine[0].lookahead() + 1) * rate).div_ceil(FS_USIZE)
            + 8;
        let output = std::array::from_fn(|_| {
            let mut queue = Vec::with_capacity(padding + BLOCK + 64);
            queue.resize(padding, 0.0);
            queue
        });
        Self {
            to_engine,
            from_engine,
            engine_input: std::array::from_fn(|_| Vec::with_capacity(engine_capacity)),
            output,
            padding,
        }
    }

    fn process(&mut self, engine: &mut Spatializer, input: [&[f32]; 2], output: [&mut [f32]; 2]) {
        for (channel, samples) in input.into_iter().enumerate() {
            self.engine_input[channel].clear();
            self.to_engine[channel].process(samples, &mut self.engine_input[channel]);
        }
        let frames = self.engine_input[0].len();
        let [left, right] = output;
        let engine_input = self.engine_input.each_ref().map(Vec::as_slice);
        engine.render(engine_input, &mut left[..frames], &mut right[..frames]);

        for (channel, samples) in [left, right].into_iter().enumerate() {
            let queue = &mut self.output[channel];
            self.from_engine[channel].process(&samples[..frames], queue);
            let available = queue.len().min(input[0].len());
            samples[..available].copy_from_slice(&queue[..available]);
            samples[available..input[0].len()].fill(0.0);
            queue.copy_within(available.., 0);
            queue.truncate(queue.len() - available);
        }
    }
}

pub(crate) struct Processor {
    format: Format,
    capture_channel: Option<usize>,
    engine: Spatializer,
    conversion: Option<RateConversion>,
    input: [[f32; BLOCK]; 2],
    output: [Vec<f32>; 2],
    latency_samples: usize,
}

impl Processor {
    pub fn new(
        direction: Direction,
        format: Format,
        max_frames: usize,
        config: Option<Saved>,
    ) -> Option<Self> {
        let rate = format.sample_rate as usize;
        if max_frames == 0
            || !(1..=2).contains(&format.channels)
            || !(8_000..=192_000).contains(&rate)
        {
            return None;
        }
        let saved = config.unwrap_or_else(|| {
            let mut defaults = Saved::default();
            if direction == Direction::Render {
                defaults.params = defaults.params.style_music();
            }
            defaults
        });
        if saved.dry {
            return None;
        }
        let capture_channel = (direction == Direction::Capture).then_some(saved.in_channel);
        let engine = Spatializer::new(direction, format.channels, saved);
        // 按固定小块处理，工作缓冲与 Windows 提供的最大回调大小无关。
        let capacity = (BLOCK * FS_USIZE).div_ceil(rate) + 8;
        let conversion = (rate != FS_USIZE).then(|| RateConversion::new(rate, capacity));
        let latency_samples = engine.latency();
        Some(Self {
            format,
            capture_channel,
            engine,
            conversion,
            input: [[0.0; BLOCK]; 2],
            output: std::array::from_fn(|_| vec![0.0; capacity.max(BLOCK)]),
            latency_samples,
        })
    }

    /// 返回输出是否为静音。输入被标成静音时，Windows 可以不清零实际缓冲。
    pub fn process(&mut self, interleaved: &mut [f32], silent: bool) -> bool {
        let mut silent_output = true;
        let channels = self.format.channels;
        for block in interleaved.chunks_mut(BLOCK * channels) {
            let frames = block.len() / channels;
            if silent {
                for input in &mut self.input {
                    input[..frames].fill(0.0);
                }
            } else {
                for (n, frame) in block.chunks_exact(channels).enumerate() {
                    let left = finite_sample(frame[0]);
                    let right = finite_sample(frame[channels - 1]);
                    let (left, right) = match self.capture_channel {
                        Some(0) => (left, left),
                        Some(1) => (right, right),
                        Some(_) => {
                            let mono = 0.5 * left + 0.5 * right;
                            (mono, mono)
                        }
                        None => (left, right),
                    };
                    self.input[0][n] = left;
                    self.input[1][n] = right;
                }
            }
            let input = self.input.each_ref().map(|input| &input[..frames]);
            let [left, right] = &mut self.output;
            match &mut self.conversion {
                Some(conversion) => conversion.process(&mut self.engine, input, [left, right]),
                None => self
                    .engine
                    .render(input, &mut left[..frames], &mut right[..frames]),
            }
            for (n, frame) in block.chunks_exact_mut(channels).enumerate() {
                if channels == 2 {
                    frame[0] = left[n];
                    frame[1] = right[n];
                } else {
                    frame[0] = 0.5 * (left[n] + right[n]);
                }
                silent_output &= frame.iter().all(|&sample| sample == 0.0);
            }
        }
        silent_output
    }
}

/// Windows 在同一张音频图上只读取一次延迟。预留处理所需的最长延迟，
/// 让原声、降噪和底响分离在运行中自由切换。
pub(crate) struct StreamProcessor {
    effect: Option<Processor>,
    delay: Vec<f32>,
    cursor: usize,
    latency_frames: usize,
    latency_hns: i64,
    capture: bool,
    dry_peaks: [f32; 2],
}

impl StreamProcessor {
    pub(crate) fn continue_motion_from(&mut self, previous: &Self) {
        let (Some(current), Some(previous)) = (&mut self.effect, &previous.effect) else {
            return;
        };
        match (&mut current.engine, &previous.engine) {
            (Spatializer::Duo(duo), Spatializer::Duo(previous)) => {
                duo.continue_motion_from(previous)
            }
            (
                Spatializer::Mono(solo) | Spatializer::Playback(solo),
                Spatializer::Mono(previous) | Spatializer::Playback(previous),
            ) => solo.continue_motion_from(previous),
            _ => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn pose(&self) -> Option<RenderPose> {
        let snapshot = RenderTelemetry::from(self.telemetry());
        let Telemetry { az, el, r, .. } = snapshot.telemetry;
        (r > 0.0).then(|| RenderPose {
            az,
            el,
            r,
            sources: snapshot.sources,
        })
    }

    pub(crate) fn telemetry(&self) -> ApoTelemetry {
        let (telemetry, voices) = match &self.effect {
            Some(effect) => match &effect.engine {
                Spatializer::Mono(solo) | Spatializer::Playback(solo) => {
                    let voices = solo.pair().map(|pair| {
                        pair.map(|engine| {
                            let t = &engine.tele;
                            [t.az, t.el, t.r, t.act]
                        })
                    });
                    (*solo.tele(), voices)
                }
                Spatializer::Duo(duo) => {
                    let mixer = duo.mixer();
                    let voices = std::array::from_fn(|i| {
                        let t = &mixer.engine(i).tele;
                        [t.az, t.el, t.r, t.act]
                    });
                    (mixer.tele, Some(voices))
                }
            },
            None => (
                Telemetry {
                    in_db: lin_to_db(self.dry_peaks[0]),
                    out_db: lin_to_db(self.dry_peaks[1]),
                    ..Telemetry::default()
                },
                None,
            ),
        };
        ApoTelemetry {
            telemetry,
            voices,
            dry: !self.effect_active(),
            latency_ms: self.latency_hns as f32 / 10_000.0,
        }
    }

    pub(crate) fn new(
        direction: Direction,
        format: Format,
        max_frames: usize,
        config: Option<Saved>,
    ) -> Option<Self> {
        let mut saved = config.unwrap_or_else(|| {
            let mut defaults = Saved::default();
            if direction == Direction::Render {
                defaults.params = defaults.params.style_music();
            }
            defaults
        });
        let dry = std::mem::replace(&mut saved.dry, false);
        let optional_delay = usize::from(saved.params.denoise) * DENOISE_DELAY
            + usize::from(saved.params.static_ambience) * AMBIENCE_DELAY;
        let effect = Processor::new(direction, format, max_frames, Some(saved))?;
        let rate = format.sample_rate as usize;
        let resample = effect
            .conversion
            .as_ref()
            .map_or(0, |conversion| conversion.padding);
        let current = (effect.latency_samples * rate).div_ceil(FS_USIZE) + resample;
        let maximum = effect.latency_samples - optional_delay + DENOISE_DELAY + AMBIENCE_DELAY;
        let latency_frames = (maximum * rate).div_ceil(FS_USIZE) + resample;
        let padding = if dry {
            latency_frames
        } else {
            latency_frames - current
        };
        Some(Self {
            effect: (!dry).then_some(effect),
            delay: vec![0.0; padding * format.channels],
            cursor: 0,
            latency_frames,
            latency_hns: (latency_frames * HNS_PER_SECOND).div_ceil(rate) as i64,
            capture: direction == Direction::Capture,
            dry_peaks: [0.0; 2],
        })
    }

    pub(crate) fn latency_frames(&self) -> usize {
        self.latency_frames
    }

    pub(crate) fn latency_hns(&self) -> i64 {
        self.latency_hns
    }

    pub(crate) fn effect_active(&self) -> bool {
        self.effect.is_some()
    }

    pub(crate) fn process(&mut self, samples: &mut [f32], silent: bool) -> bool {
        if let Some(effect) = &mut self.effect {
            effect.process(samples, silent);
        } else if silent {
            samples.fill(0.0);
        }
        let capture_dry = self.capture && self.effect.is_none();
        if capture_dry {
            self.dry_peaks[0] = update_peak(self.dry_peaks[0], samples);
        }
        if !self.delay.is_empty() {
            for sample in samples.iter_mut() {
                std::mem::swap(sample, &mut self.delay[self.cursor]);
                self.cursor += 1;
                if self.cursor == self.delay.len() {
                    self.cursor = 0;
                }
            }
        }
        if capture_dry {
            self.dry_peaks[1] = update_peak(self.dry_peaks[1], samples);
        }
        samples.iter().all(|&sample| sample == 0.0)
    }
}

pub(crate) fn update_peak(previous: f32, samples: &[f32]) -> f32 {
    let peak = samples.iter().fold(0.0_f32, |peak, &sample| {
        peak.max(finite_sample(sample).abs())
    });
    peak.max(previous * 0.95)
}

fn finite_sample(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use auto_asmr::dsp::params::{MotionMode, Params};

    fn manual(azimuth: f32) -> Saved {
        Saved {
            params: Params {
                mode: MotionMode::Manual,
                manual_az: azimuth,
                manual_dist: 0.20,
                auto_level: false,
                room: false,
                ..Params::default()
            },
            ..Saved::default()
        }
    }

    #[test]
    fn capture_selects_one_channel_and_spatializes_it() {
        let source = auto_asmr::dsp::testsig::test_voice(3.0);
        let mut audio: Vec<f32> = source.into_iter().flat_map(|x| [0.0, x]).collect();
        let configuration = Saved {
            in_channel: 1,
            ..manual(270.0)
        };
        let format = Format {
            channels: 2,
            sample_rate: 48_000,
        };
        let mut effect =
            Processor::new(Direction::Capture, format, 480, Some(configuration)).unwrap();
        for part in audio.chunks_mut(960) {
            effect.process(part, false);
        }
        let power = |channel| {
            audio
                .iter()
                .skip(channel)
                .step_by(2)
                .map(|&s| f64::from(s).powi(2))
                .sum::<f64>()
        };
        assert!(10.0 * (power(0) / power(1)).log10() > 3.0);
    }

    #[test]
    fn playback_rate_conversion_keeps_its_frame_alignment() {
        let configuration = Saved {
            params: Params {
                auto_level: false,
                level_match: false,
                ..Params::default().style_music()
            },
            ..Saved::default()
        };
        for rate in [8_000, 16_000, 44_100, 48_000, 88_200, 96_000, 192_000] {
            let format = Format {
                channels: 2,
                sample_rate: rate,
            };
            let input: Vec<_> = (0..rate)
                .flat_map(|frame| {
                    let tone =
                        (std::f32::consts::TAU * 997.0 * frame as f32 / rate as f32).sin() * 0.1;
                    [tone, 0.0]
                })
                .collect();
            let render = |frames_per_call: usize| {
                let mut effect =
                    Processor::new(Direction::Render, format, 2048, Some(configuration.clone()))
                        .unwrap();
                let mut output = input.clone();
                for part in output.chunks_mut(frames_per_call * 2) {
                    effect.process(part, false);
                }
                output
            };
            let a = render(257);
            let b = render(1024);
            assert_eq!(a.len(), input.len());
            assert!(
                a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6),
                "{rate} Hz"
            );
            assert!(
                a.iter().skip(1).step_by(2).any(|v| v.abs() > 1e-4),
                "{rate} Hz"
            );
        }
    }

    #[test]
    fn silence_ignores_audio_engine_buffer_contents() {
        let format = Format {
            channels: 1,
            sample_rate: 48_000,
        };
        let mut effect =
            Processor::new(Direction::Capture, format, 480, Some(manual(270.0))).unwrap();
        let mut block = [f32::NAN; 480];
        assert!(effect.process(&mut block, true));
        assert!(block.iter().all(|&sample| sample == 0.0));
    }

    /// 录音或播放链路收到静音缓冲时，生成的背景音、呼吸音和自动掏耳仍有输出。
    #[test]
    fn capture_and_playback_generate_effects_on_silent_buffers() {
        for (name, params) in [
            (
                "雨声",
                Params {
                    bg_level: 65.0,
                    ..Params::default().style_music()
                },
            ),
            (
                "呼吸音",
                Params {
                    blow_level: 70.0,
                    blow_rate: 50.0,
                    ..Params::default().style_music()
                },
            ),
            (
                "自动掏耳",
                Params {
                    pick_level: 70.0,
                    pick_rest: 0.0,
                    ..Params::default().style_music()
                },
            ),
        ] {
            let configuration = Saved {
                params,
                ..Saved::default()
            };
            for (path, direction, sample_rate) in [
                ("录音", Direction::Capture, 44_100),
                ("播放", Direction::Render, 48_000),
            ] {
                let format = Format {
                    channels: 2,
                    sample_rate,
                };
                let mut effect =
                    StreamProcessor::new(direction, format, 480, Some(configuration.clone()))
                        .unwrap();
                let mut audible = 0;
                for _ in 0..(3 * sample_rate / 480) {
                    let mut block = [f32::NAN; 960];
                    let quiet = effect.process(&mut block, true);
                    assert!(
                        block.iter().all(|sample| sample.is_finite()),
                        "{path} / {name}"
                    );
                    if !quiet {
                        assert!(block.iter().any(|&sample| sample != 0.0), "{path} / {name}");
                        audible += 1;
                    }
                }
                assert!(
                    audible > 100,
                    "{path} / {name}：3 秒的静音缓冲里只有 {audible} 块有声音"
                );
            }
        }
    }
}
