//! 场景：不要人声，把背景音（雨声）、自动生成的呼吸音和自动掏耳叠成一段完整的双耳音频。
//!
//! 背景音贯穿全程；呼吸音和自动掏耳按时间分段（`Segment`）：某一段写了呼吸音 / 掏耳的设置，那一种就从这里换成新的设置
//! （或关掉），没写的接着上一段，不重新开始。换的时候旧的淡出、新的淡入（`xfade` 秒）。响度和转换时加在人声旁边的一样：
//! `lufs` 是"人声的目标响度"（默认 −16），各声音按自己的"音量"比它低多少 dB。

use crate::dsp::breath::Breath;
use crate::dsp::dynamics::{Limiter, LoudnessMeter};
use crate::dsp::earpick::EarPick;
use crate::dsp::engine::EngineConfig;
use crate::dsp::params::Params;
use crate::dsp::rain::Rain;
use crate::dsp::{FS, FS_USIZE};
use std::path::Path;

/// 一段：从 `at` 秒开始。`blow` / `pick` 是 `Some` 时这一种换成这里的设置（音量为 0 = 关掉），`None` 时接着上一段。
#[derive(Clone, Debug)]
pub struct Segment {
    pub at: f32,
    pub blow: Option<Params>,
    pub pick: Option<Params>,
}

/// 一种声音连续不变的一段：`[start, end)` 秒，用 `params` 生成。
#[derive(Clone, Debug)]
pub struct Span {
    pub start: f32,
    pub end: f32,
    pub params: Params,
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub duration: f32,
    /// 人声的目标响度（LUFS）：各声音按它定响度，和转换时一样
    pub lufs: f32,
    /// 换设置时淡入淡出的秒数
    pub xfade: f32,
    /// 背景音（雨声）的设置；`None` 或音量为 0 时没有背景音
    pub bg: Option<Params>,
    pub blow: Vec<Span>,
    pub pick: Vec<Span>,
}

/// 生成完的统计，命令行打印出来（也方便 AI 检查生成的是不是要的）。
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub lufs: f32,
    pub land: u64,
    pub drips: u64,
    pub thunder: u64,
    /// 每一段呼吸音：(开始, 结束, 呼吸几轮, 换耳几次, 叹气几次)
    pub blow: Vec<(f32, f32, u64, u64, u64)>,
    /// 每一段掏耳：(开始, 结束, 掏了几轮, 共几下, 换耳几次)
    pub pick: Vec<(f32, f32, u64, u64, u64)>,
}

impl Scene {
    /// 按分段排出呼吸音、掏耳各自的连续段。`segments` 要按 `at` 从小到大。
    pub fn new(duration: f32, lufs: f32, xfade: f32, bg: Option<Params>, segments: &[Segment]) -> Result<Scene, String> {
        if duration <= 0.0 {
            return Err("时长要大于 0".into());
        }
        for w in segments.windows(2) {
            if w[1].at < w[0].at {
                return Err(format!("分段要按时间从前往后写：{} 秒写在了 {} 秒后面", w[1].at, w[0].at));
            }
        }
        let spans = |get: &dyn Fn(&Segment) -> Option<&Params>, on: &dyn Fn(&Params) -> bool| {
            let mut out: Vec<Span> = Vec::new();
            for s in segments {
                let Some(p) = get(s) else { continue };
                let at = s.at.clamp(0.0, duration);
                if let Some(last) = out.last_mut() {
                    if last.end > at {
                        last.end = at;
                    }
                }
                out.retain(|sp| sp.end > sp.start);
                if on(p) && at < duration {
                    out.push(Span { start: at, end: duration, params: p.clone() });
                }
            }
            out
        };
        let blow = spans(&|s| s.blow.as_ref(), &|p| p.blow_level > 0.0);
        let pick = spans(&|s| s.pick.as_ref(), &|p| p.pick_level > 0.0);
        let bg = bg.filter(|p| p.bg_level > 0.0);
        if bg.is_none() && blow.is_empty() && pick.is_empty() {
            return Err("场景里没有任何声音：至少打开背景音、呼吸音或自动掏耳中的一种".into());
        }
        Ok(Scene { duration, lufs, xfade: xfade.max(0.0), bg, blow, pick })
    }

    /// 生成整段，逐个样本交给 `sink(左, 右)`（已经淡入淡出、限幅，峰值不超过 −1 dBFS）。
    pub fn render(&self, mut sink: impl FnMut(f32, f32) -> Result<(), String>) -> Result<Report, String> {
        let n = (self.duration * FS) as usize;
        let xf = ((self.xfade * FS) as usize).max(1);
        let mut rain = match &self.bg {
            Some(p) => {
                let cfg = EngineConfig::new(Params { blow_level: 0.0, pick_level: 0.0, ..p.clone() }, None);
                let setup = cfg.derived.rain.clone().ok_or("背景音没打开")?;
                let mut r = Rain::new(setup, p.seed, cfg.derived.playback.as_ref());
                r.prime_gain(self.lufs);
                Some(r)
            }
            None => None,
        };
        // 每一段一个生成器，到开始的时候才建（状态从那里开始），淡出完就丢
        let mut layers: Vec<Layer> = Vec::new();
        for (k, sp) in self.blow.iter().enumerate() {
            layers.push(Layer::new(sp, k, false, n, xf));
        }
        for (k, sp) in self.pick.iter().enumerate() {
            layers.push(Layer::new(sp, k, true, n, xf));
        }
        let mut rep = Report::default();
        let mut lim = Limiter::new(6.0, 40.0);
        let ld = lim.delay();
        let ceiling = 10f32.powf(-1.0 / 20.0) * 0.97;
        let mut meter = LoudnessMeter::new();
        const B: usize = 4096;
        let (mut l, mut r, mut tl, mut tr) = (vec![0f32; B], vec![0f32; B], vec![0f32; B], vec![0f32; B]);
        let (fi, fo) = (FS_USIZE.min(n / 4).max(1), (2 * FS_USIZE).min(n / 3).max(1));
        let mut i = 0;
        while i < n + ld {
            let m = B.min(n + ld - i);
            match &mut rain {
                Some(rn) => rn.render(self.lufs, &mut l[..m], &mut r[..m]),
                None => {
                    l[..m].fill(0.0);
                    r[..m].fill(0.0);
                }
            }
            for ly in layers.iter_mut() {
                ly.render_add(self.lufs, i, &mut l[..m], &mut r[..m], &mut tl, &mut tr, &mut rep)?;
            }
            for k in 0..m {
                let j = i + k;
                let a = if j < fi { 0.5 - 0.5 * (std::f32::consts::PI * j as f32 / fi as f32).cos() } else { 1.0 };
                let left = n.saturating_sub(j);
                let b = if left < fo { 0.5 - 0.5 * (std::f32::consts::PI * left as f32 / fo as f32).cos() } else { 1.0 };
                let (x, y) = lim.process(l[k] * a * b, r[k] * a * b, ceiling);
                if j >= ld {
                    meter.push(x, y);
                    sink(x, y)?;
                }
            }
            i += m;
        }
        for ly in layers.iter_mut() {
            ly.finish(&mut rep);
        }
        rep.blow.sort_by(|a, b| a.0.total_cmp(&b.0));
        rep.pick.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(rn) = &rain {
            (rep.land, rep.drips, rep.thunder) = (rn.n_land, rn.n_drips, rn.thunder_strikes());
        }
        rep.lufs = meter.integrated();
        Ok(rep)
    }

    /// 生成整段写成 48 kHz 双声道 WAV（16 或 24 位）。
    pub fn write_wav(&self, out: &Path, bits: u16) -> Result<Report, String> {
        let bits = if bits == 16 { 16 } else { 24 };
        let spec = hound::WavSpec { channels: 2, sample_rate: FS_USIZE as u32, bits_per_sample: bits, sample_format: hound::SampleFormat::Int };
        let mut wav = hound::WavWriter::create(out, spec).map_err(|e| format!("无法写入 {}：{e}", out.display()))?;
        let full = if bits == 16 { 32767.0 } else { 8_388_607.0 };
        let rep = self.render(|x, y| {
            wav.write_sample((x.clamp(-1.0, 1.0) * full).round() as i32).map_err(|e| e.to_string())?;
            wav.write_sample((y.clamp(-1.0, 1.0) * full).round() as i32).map_err(|e| e.to_string())
        })?;
        wav.finalize().map_err(|e| e.to_string())?;
        Ok(rep)
    }
}

enum Gen {
    Blow(Box<Breath>),
    Pick(Box<EarPick>),
}

/// 一段呼吸音或掏耳：从 `s0` 到 `s1` 个样本；不是从头开始的淡入 `fin` 个样本，不到结尾就结束的再淡出 `fout` 个样本。
struct Layer {
    params: Params,
    seed: u64,
    pick: bool,
    s0: usize,
    s1: usize,
    fin: usize,
    fout: usize,
    gen: Option<Gen>,
    done: bool,
}

impl Layer {
    fn new(sp: &Span, k: usize, pick: bool, n: usize, xf: usize) -> Layer {
        let s0 = (sp.start * FS) as usize;
        let s1 = ((sp.end * FS) as usize).min(n);
        Layer {
            // 每一段换一套随机数，不同的段不会重复同一套呼吸 / 手法
            seed: sp.params.seed.wrapping_add(1000 * k as u64 + if pick { 500 } else { 0 }),
            params: sp.params.clone(),
            pick,
            s0,
            s1,
            fin: if s0 == 0 { 0 } else { xf },
            fout: if s1 >= n { 0 } else { xf },
            gen: None,
            done: false,
        }
    }

    fn gain(&self, j: usize) -> f32 {
        let ramp = |t: f32| 0.5 - 0.5 * (std::f32::consts::PI * t.clamp(0.0, 1.0)).cos();
        let a = if self.fin > 0 { ramp((j - self.s0) as f32 / self.fin as f32) } else { 1.0 };
        let b = if j >= self.s1 { ramp(1.0 - (j - self.s1) as f32 / self.fout.max(1) as f32) } else { 1.0 };
        a * b
    }

    #[allow(clippy::too_many_arguments)]
    fn render_add(&mut self, lufs: f32, i: usize, l: &mut [f32], r: &mut [f32], tl: &mut [f32], tr: &mut [f32], rep: &mut Report) -> Result<(), String> {
        let m = l.len();
        let end = self.s1 + self.fout;
        if self.done || i + m <= self.s0 {
            return Ok(());
        }
        if self.gen.is_none() {
            let mut p = self.params.clone();
            p.seed = self.seed;
            p.bg_level = 0.0;
            if self.pick {
                p.blow_level = 0.0;
            } else {
                p.pick_level = 0.0;
            }
            let cfg = EngineConfig::new(p, None);
            self.gen = Some(if self.pick {
                let setup = cfg.derived.pick.clone().ok_or("自动掏耳没打开")?;
                let mut k = EarPick::new(setup, self.seed, cfg.derived.playback.as_ref());
                k.prime_gain(lufs);
                Gen::Pick(Box::new(k))
            } else {
                let setup = cfg.derived.breath.clone().ok_or("呼吸音没打开")?;
                let mut b = Breath::new(setup, self.seed, cfg.derived.playback.as_ref());
                b.prime_gain(lufs);
                Gen::Blow(Box::new(b))
            });
        }
        let a = self.s0.max(i) - i;
        let b = end.min(i + m) - i;
        if a < b {
            let (xl, xr) = (&mut tl[..b - a], &mut tr[..b - a]);
            xl.fill(0.0);
            xr.fill(0.0);
            match self.gen.as_mut().unwrap() {
                Gen::Blow(g) => g.render_add(lufs, xl, xr),
                Gen::Pick(g) => g.render_add(lufs, xl, xr),
            }
            for k in a..b {
                let g = self.gain(i + k);
                l[k] += xl[k - a] * g;
                r[k] += xr[k - a] * g;
            }
        }
        if i + m >= end {
            self.finish(rep);
        }
        Ok(())
    }

    fn finish(&mut self, rep: &mut Report) {
        if self.done {
            return;
        }
        self.done = true;
        let (t0, t1) = (self.s0 as f32 / FS, self.s1 as f32 / FS);
        match self.gen.take() {
            Some(Gen::Blow(g)) => rep.blow.push((t0, t1, g.n_breaths, g.n_moves, g.n_sighs)),
            Some(Gen::Pick(g)) => rep.pick.push((t0, t1, g.n_bouts, g.n_strokes, g.n_moves)),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(at: f32, blow: Option<Params>, pick: Option<Params>) -> Segment {
        Segment { at, blow, pick }
    }

    #[test]
    fn spans_continue_until_changed_and_stop_when_turned_off() {
        let d = Params::default();
        let segs = [
            seg(0.0, Some(d.clone().blow_pillow()), None),
            seg(10.0, None, Some(d.clone().pick_swab())),
            seg(20.0, Some(d.clone().blow_pant()), None),
            seg(30.0, None, Some(Params { pick_level: 0.0, ..d.clone() })),
        ];
        let sc = Scene::new(40.0, -16.0, 2.0, None, &segs).unwrap();
        let b: Vec<_> = sc.blow.iter().map(|s| (s.start, s.end)).collect();
        let k: Vec<_> = sc.pick.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(b, vec![(0.0, 20.0), (20.0, 40.0)]);
        assert_eq!(k, vec![(10.0, 30.0)]);
        assert!(Scene::new(10.0, -16.0, 2.0, None, &[seg(5.0, None, None), seg(1.0, None, None)]).is_err());
        assert!(Scene::new(10.0, -16.0, 2.0, None, &[]).is_err());
    }

    /// 掏耳从 6 秒开始、8 秒前没有掏耳的声音；呼吸音贯穿全程；峰值不超过 −1 dBFS。
    #[test]
    fn layers_start_where_written_and_mix_stays_under_ceiling() {
        let d = Params::default();
        let segs = [seg(0.0, Some(d.clone().blow_pillow()), None), seg(6.0, None, Some(Params { pick_side: 100.0, pick_move: 0.0, ..d.clone().pick_swab() }))];
        let only_blow = Scene::new(12.0, -16.0, 1.0, None, &segs[..1]).unwrap();
        let both = Scene::new(12.0, -16.0, 1.0, None, &segs).unwrap();
        let grab = |s: &Scene| {
            let (mut l, mut r) = (Vec::new(), Vec::new());
            let rep = s
                .render(|x, y| {
                    l.push(x);
                    r.push(y);
                    Ok(())
                })
                .unwrap();
            (l, r, rep)
        };
        let (l0, r0, _) = grab(&only_blow);
        let (l1, r1, rep) = grab(&both);
        assert_eq!(l1.len(), 12 * FS_USIZE);
        let peak = l1.iter().chain(&r1).fold(0f32, |a, x| a.max(x.abs()));
        assert!(peak <= 10f32.powf(-1.0 / 20.0), "峰值 {peak}");
        // 6 秒之前和只有呼吸音时逐样本相同（限制器没动作时）
        let cut = 5 * FS_USIZE;
        let diff = l0[..cut].iter().zip(&l1[..cut]).chain(r0[..cut].iter().zip(&r1[..cut])).fold(0f32, |a, (x, y)| a.max((x - y).abs()));
        assert!(diff < 1e-6, "掏耳开始之前就有差别：{diff}");
        // 之后有掏耳的声音
        let e = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>();
        assert!(e(&r0[7 * FS_USIZE..], &r1[7 * FS_USIZE..]) > 1e-3);
        assert_eq!(rep.pick.len(), 1);
        assert!(rep.pick[0].2 > 0, "掏耳一下都没有：{rep:?}");
        assert!(rep.blow[0].2 > 0, "呼吸一轮都没有：{rep:?}");
    }

    /// 换音色时旧的淡出、新的淡入：包络在交界两侧连续，从 0 到 1 / 从 1 到 0。
    #[test]
    fn switching_crossfades() {
        let d = Params::default();
        let segs = [seg(0.0, Some(d.clone().blow_pillow()), None), seg(5.0, Some(d.clone().blow_pant()), None)];
        let sc = Scene::new(10.0, -16.0, 2.0, Some(d.clone().bg_rain_night()), &segs).unwrap();
        let n = 10 * FS_USIZE;
        let xf = 2 * FS_USIZE;
        let (old, new) = (Layer::new(&sc.blow[0], 0, false, n, xf), Layer::new(&sc.blow[1], 1, false, n, xf));
        let x = 5 * FS_USIZE;
        assert_eq!(old.gain(0), 1.0);
        assert!((old.gain(x) - 1.0).abs() < 1e-6 && old.gain(x + xf) < 1e-6);
        assert!(new.gain(x) < 1e-6 && (new.gain(x + xf) - 1.0).abs() < 1e-6);
        assert_eq!(new.gain(n - 1), 1.0, "到结尾的段不再单独淡出（整段统一淡出）");
        let rep = sc.render(|_, _| Ok(())).unwrap();
        assert_eq!(rep.blow.len(), 2);
        assert!(rep.land > 0, "有背景音时应该有落地声");
    }
}
