//! 背景雨声、呼吸音和自动掏耳单独输出：hook 层自己开一条 AAudio 输出流（48 kHz 立体声）播放它们，网页暂停、换网页时也不断。
//!
//! 三种声音按「目标响度」和各自的音量混合，共用这条流的峰值限制器。「输出增益」只调主音频。
//! 网页声音的处理器会去掉这三种声音（见 [`crate::settings`]），避免重复播放。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, TryLockError};

use auto_asmr::dsp::dynamics::Limiter;
use auto_asmr::dsp::breath::Breath;
use auto_asmr::dsp::earpick::EarPick;
use auto_asmr::dsp::engine::{render_extras, sync_breath, sync_pick, sync_rain, EngineConfig};
use auto_asmr::dsp::rain::Rain;
use auto_asmr::dsp::db_to_lin;

use crate::settings::{full_cfg, CFG_VER, GLOBAL};

const CHUNK: usize = 1024;

/// 要不要雨声（界面线程写，音频回调里读）：关掉时淡出，又打开时接着下。同一时刻只有一个渲染器。
static WANT: AtomicBool = AtomicBool::new(true);

/// 打开 / 关掉雨声（淡入淡出在下一次回调里处理，不和回调抢渲染器）。
pub fn set_wanted(on: bool) {
    WANT.store(on, Ordering::Release);
}

pub struct RainOut {
    rain: Option<Rain>,
    blow: Option<Breath>,
    pick: Option<EarPick>,
    cfg: Arc<EngineConfig>,
    ver: u64,
    /// 关掉（原声 / 关雨声）后淡出；淡完 [`RainOut::render`] 返回 false。
    off: bool,
    limiter: Limiter,
    l: Vec<f32>,
    r: Vec<f32>,
}

impl RainOut {
    pub fn new() -> Self {
        let cfg = full_cfg();
        let (mut rain, mut blow, mut pick) = (None, None, None);
        sync_rain(&mut rain, &cfg);
        sync_breath(&mut blow, &cfg);
        sync_pick(&mut pick, &cfg);
        WANT.store(true, Ordering::Release);
        RainOut { rain, blow, pick, ver: CFG_VER.load(Ordering::Acquire), cfg, off: false, limiter: Limiter::new(2.0, 80.0), l: vec![0.0; CHUNK], r: vec![0.0; CHUNK] }
    }

    /// 关掉：淡出。
    fn set_off(&mut self) {
        self.off = true;
        if let Some(r) = &mut self.rain {
            r.set_off();
        }
        if let Some(b) = &mut self.blow {
            b.set_off();
        }
        if let Some(k) = &mut self.pick {
            k.set_off();
        }
    }

    /// 又打开了（淡出途中）：按当前配置接着下。
    fn set_on(&mut self) {
        if self.off {
            self.off = false;
            sync_rain(&mut self.rain, &self.cfg);
            sync_breath(&mut self.blow, &self.cfg);
            sync_pick(&mut self.pick, &self.cfg);
        }
    }

    fn sync_config(&mut self) {
        let v = CFG_VER.load(Ordering::Acquire);
        if v == self.ver {
            return;
        }
        let g = match GLOBAL.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        if let Some(g) = g.as_ref() {
            self.cfg = g.cfg.clone();
            self.ver = v;
            if !self.off {
                sync_rain(&mut self.rain, &self.cfg);
                sync_breath(&mut self.blow, &self.cfg);
                sync_pick(&mut self.pick, &self.cfg);
            }
        }
    }

    /// 生成一段交错立体声。返回 false = 已经没有声音了（关掉且淡完，或背景音、呼吸音、自动掏耳的音量都是 0），可以停掉输出流。
    pub fn render(&mut self, data: &mut [f32]) -> bool {
        match (WANT.load(Ordering::Acquire), self.off) {
            (false, false) => self.set_off(),
            (true, true) => self.set_on(),
            _ => {}
        }
        self.sync_config();
        let p = &self.cfg.params;
        let (target, ceiling) = (p.target_lufs, db_to_lin(p.ceiling_db - 0.1));
        let n = data.len() / 2;
        let mut done = 0;
        while done < n {
            let m = (n - done).min(CHUNK);
            let (l, r) = (&mut self.l[..m], &mut self.r[..m]);
            if !render_extras(&mut self.rain, &mut self.blow, &mut self.pick, target, l, r) {
                l.fill(0.0);
                r.fill(0.0);
            }
            for i in 0..m {
                let (a, b) = self.limiter.process(l[i], r[i], ceiling);
                data[(done + i) * 2] = a;
                data[(done + i) * 2 + 1] = b;
            }
            done += m;
        }
        self.rain.is_some() || self.blow.is_some() || self.pick.is_some()
    }
}

impl Default for RainOut {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{provide_repo_data, update_params, TEST_LOCK};
    use auto_asmr::dsp::params::Params;

    #[test]
    fn standalone_extras_ignore_output_gain_even_when_it_changes() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        provide_repo_data();
        let original = full_cfg().params.clone();
        for (name, preset) in [
            ("雨声", Params::default().bg_rain_night()),
            ("呼吸音", Params::default().blow_pillow()),
            ("自动掏耳", Params::default().pick_swab()),
        ] {
            let render = |first, second| {
                update_params(|p| {
                    *p = Params { out_gain_db: first, ..preset.clone() };
                    Ok(())
                }).unwrap();
                let mut stream = RainOut::new();
                let mut audio = vec![0.0; 4 * 48_000 * 2];
                let (a, b) = audio.split_at_mut(2 * 48_000 * 2);
                assert!(stream.render(a));
                update_params(|p| {
                    p.out_gain_db = second;
                    Ok(())
                }).unwrap();
                assert!(stream.render(b));
                audio
            };
            let reference = render(0.0, 0.0);
            let changed = render(-60.0, 12.0);
            assert!(reference.iter().any(|v| v.abs() > 1e-4), "{name}没有声音");
            assert!(reference == changed, "{name}受输出增益影响");
        }
        update_params(|p| {
            *p = original;
            Ok(())
        }).unwrap();
    }
}
