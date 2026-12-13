//! 雨幕的局部变化和较近的碎水声。时间都由雨声引擎的控制块推进。

use super::{draw_az, el_of_r, ring_add, Biquad, Rain, RainSetup, Rng, BUTTER_Q, CTRL, EL_WINDOW, FS, N_AZ, N_HARD, P_SOFT};

/// 同样大小的水滴撞在不同表面，接触时间会有长短。两侧相邻档各分到这部分概率。
pub(super) const SPREAD: f32 = 0.23;

pub(super) struct Texture {
    widths: Rng,
    wind: Rng,
    spray: Rng,
    gust: [f32; 3],
    material: [f32; 3],
    pub(super) soft: [f32; 3],
    pub(super) gain: [f32; 3],
    /// 距下一簇的间隔，单位为期望事件数。改变雨量时保留已走过的进度。
    remaining: f64,
}

impl Texture {
    pub(super) fn new(seed: u64) -> Self {
        let mut spray = Rng::new(seed ^ 0x5350_5241_59);
        Self {
            widths: Rng::new(seed ^ 0x5749_4454_48),
            wind: Rng::new(seed ^ 0x5749_4E44),
            remaining: interval(&mut spray),
            spray,
            gust: [0.0; 3],
            material: [0.0; 3],
            soft: [P_SOFT; 3],
            gain: [1.0; 3],
        }
    }

    pub(super) fn width(&mut self, b: usize) -> usize {
        let u = self.widths.unit();
        if u < SPREAD {
            b.saturating_sub(1)
        } else if u > 1.0 - SPREAD {
            (b + 1).min(N_HARD - 1)
        } else {
            b
        }
    }

    pub(super) fn advance(&mut self) {
        // 三个距离层各自缓慢起伏。阵风改变局部能量，表面占比决定沙沙声的明暗。
        // 两个过程独立，避免一变响就必然变亮。对数增益扣除功率均值的偏移。
        for (c, tau) in [0.42, 1.1, 2.8].into_iter().enumerate() {
            drift(&mut self.gust[c], tau, self.wind.normal());
            drift(&mut self.material[c], tau * 1.6, self.wind.normal());
            let sigma = [0.19, 0.14, 0.09][c];
            self.gain[c] = (sigma * (self.gust[c].clamp(-2.4, 2.4) - sigma)).exp();
            self.soft[c] = P_SOFT + 0.32 * (0.8 * self.material[c]).tanh();
        }
    }
}

fn drift(x: &mut f32, seconds: f32, noise: f32) {
    let a = (-(CTRL as f32) / (FS * seconds)).exp();
    *x = a * *x + (1.0 - a * a).sqrt() * noise;
}

fn interval(rng: &mut Rng) -> f64 {
    -(1.0 - rng.unit() as f64).ln()
}

impl Rain {
    /// 较大的雨点先打在地面或叶片上，再向附近溅开。一次只卷积一小段宽带
    /// 噪声，后续的水珠沿用这次的方向，分散在不同的采样点上，避免固定间距。
    pub(super) fn splashes(&mut self, s: &RainSetup, end: f64) {
        if s.land_rate == 0.0 {
            return;
        }
        let rate = 5.0 * s.land_rate * self.rho * self.texture.gain[0];
        let step = rate as f64 / FS as f64;
        self.texture.remaining -= step * CTRL as f64;
        while self.texture.remaining < 0.0 {
            let t = (end + self.texture.remaining / step).max(self.pos as f64) as u64;
            self.splash(s, t);
            self.texture.remaining += interval(&mut self.texture.spray);
        }
    }

    fn splash(&mut self, s: &RainSetup, t: u64) {
        let rng = &mut self.texture.spray;
        let az = draw_az(rng, &s.az_cdf, &self.acc, s.flow > 0.0);
        let el = if rng.unit() < s.win_p { EL_WINDOW } else { el_of_r(rng.uniform(0.7, 3.0)) };
        let fc = rng.uniform(1400.0, 6400.0);
        let mut bp = Biquad::bandpass(fc, rng.uniform(0.55, 1.2));
        let mut hp = Biquad::highpass(750.0, BUTTER_Q);
        let n = (rng.uniform(0.004, 0.012) * FS) as usize;
        for (i, sample) in self.grain[..n].iter_mut().enumerate() {
            let x = i as f32 / n as f32;
            let envelope = (x * 25.0).min(1.0) * (1.0 - x).powi(3);
            *sample = hp.process(bp.process(rng.uniform(-1.0, 1.0))) * envelope;
        }
        let len = self.binauralize(n, el * N_AZ + az);
        // 限制单簇能量，特别是落地声滑块靠右时，避免尖锐的水点盖住轻语。
        let energy = (0.38 * s.land_energy).min(0.009 * FS * s.p_unit)
            * self.texture.spray.lognormal(1.0, 0.5).min(1.7);
        let gain = (energy / self.bin_energy(len).max(1e-20)).sqrt();
        let rng = &mut self.texture.spray;
        let count = rng.uniform(2.0, 6.0) as usize;
        let mut at = t;
        let mut level = gain;
        for _ in 0..count {
            for e in 0..2 {
                ring_add(&mut self.out[e], at, &self.bin[e][..len], level);
            }
            at += (FS * rng.uniform(0.0015, 0.010)) as u64;
            level *= rng.uniform(0.38, 0.72);
        }
    }
}
