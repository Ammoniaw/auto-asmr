//! 轮换：呼吸音、自动掏耳隔一阵随机换一种做法（音色 / 工具）和一组参数。真人做 ASMR 不会十分钟都是同一种呼吸、
//! 同一件工具、同一个节奏：做一阵，停一下，换一种。实时（主播）、试听和文件转换用的是同一套代码。
//!
//! 做法：
//!
//! 1. **备好几份设置**（界面线程，见 [`blow_pool`] / [`pick_pool`]）。每一份 = 一种音色 / 工具 + 围绕用户当前设置
//!    随机取的一组参数：节奏按那种音色 / 工具自己的预设来（用户把节奏调快 / 调慢了多少，照样带过去），其余的在用户
//!    的值附近取。音量、左右、环境底噪不动；用户关掉的（设成 0 的气流、吸气声、口水声、换耳……）保持关掉。
//!    每种音色 / 工具至少出现一次。同一个随机种子给出同一套。
//! 2. **到点就换**（音频线程，见 [`Rotor`]）。从用户自己设的那一份开始；每一段多长是随机的（「轮换」是平均值，
//!    实际在它的一半到两倍之间），到点之后等这一口气呼完 / 这一轮掏完，停一下（换个姿势、放下一件拿起另一件），
//!    再随机抽下一份：像洗牌一样，所有的份都轮过一遍才重新来（不会老是抽到同一份、有的却一直轮不到），
//!    相邻两段尽量不是同一种音色 / 工具。换的时候只是换一份算好的设置，不分配内存。
//! 3. **改设置时**。换了音色 / 工具（或点了预设）：回到用户自己设的那一份重新开始，让人马上听到自己选的；
//!    只动滑块：留在当前这一份上，滑块的变化照样带进去（各份都是围绕用户的值取的）。

use super::params::{BlowTimbre, Params, PickTool};
use super::rng::Rng;
use super::FS;

/// 备几份：每种音色 / 工具先各一份，再添几份。
pub const BLOW_POOL: usize = 12;
pub const PICK_POOL: usize = 10;

/// 「轮换」最短按这么多秒算（再短就不是"换一种做法"，而是乱跳了）。
pub const MIN_ROTATE_S: f32 = 5.0;

/// 把 `all` 打乱，循环着取 `n` 个：每一种至少出现一次，相邻两个不同。
fn deal<T: Copy + PartialEq>(all: &[T], n: usize, rng: &mut Rng) -> Vec<T> {
    let mut order = all.to_vec();
    for i in (1..order.len()).rev() {
        order.swap(i, (rng.unit() * (i + 1) as f32) as usize % (i + 1));
    }
    (0..n).map(|i| order[i % order.len()]).collect()
}

/// 在 `v` 附近取（±`spread`）；`v` 是 0（关掉的）就保持 0。不管取不取都用掉一个随机数：
/// 用户拖滑块时各份抽到的偏移不变，只是中心跟着移。
fn around(v: f32, spread: f32, rng: &mut Rng) -> f32 {
    let d = rng.uniform(-spread, spread);
    if v <= 0.0 {
        0.0
    } else {
        (v + d).clamp(1.0, 100.0)
    }
}

/// 在 `v` 附近取（±`spread`），0 也是正常的值（明暗这类）。
fn shift(v: f32, spread: f32, rng: &mut Rng) -> f32 {
    (v + rng.uniform(-spread, spread)).clamp(0.0, 100.0)
}

/// 乘一个 `lo`…`hi` 倍之间的数（对数均匀）。
fn scale(rng: &mut Rng, lo: f32, hi: f32) -> f32 {
    rng.uniform(lo.ln(), hi.ln()).exp()
}

/// 这种音色自己的预设（节奏、换耳）。没有预设的两种：鼻息按平静时的自然呼吸（每分钟 12 次），低沉和枕边一样。
fn blow_home(t: BlowTimbre) -> Params {
    let d = Params::default();
    match t {
        BlowTimbre::Pillow => d.blow_pillow(),
        BlowTimbre::Pant => d.blow_pant(),
        BlowTimbre::Blow => d.blow_ear(),
        BlowTimbre::Soft => d.blow_soft(),
        BlowTimbre::Hot => d.blow_hot(),
        BlowTimbre::Nose => Params { blow_timbre: BlowTimbre::Nose, blow_rate: 12.0, ..d.blow_pillow() },
        BlowTimbre::Deep => Params { blow_timbre: BlowTimbre::Deep, ..d.blow_pillow() },
    }
}

/// 这种工具自己的预设（频率、停顿、换耳、双耳同时）。毛刷没有预设，和棉签一样。
fn pick_home(t: PickTool) -> Params {
    let d = Params::default();
    match t {
        PickTool::Swab => d.pick_swab(),
        PickTool::Scoop => d.pick_scoop(),
        PickTool::Finger => d.pick_finger(),
        PickTool::Puff => d.pick_puff(),
        PickTool::Brush => Params { pick_tool: PickTool::Brush, ..d.pick_swab() },
    }
}

/// 呼吸音换成音色 `t` 和围绕 `p` 随机取的一组参数。
fn blow_variant(p: &Params, t: BlowTimbre, rng: &mut Rng) -> Params {
    let (mine, home) = (blow_home(p.blow_timbre), blow_home(t));
    let mut q = p.clone();
    q.blow_timbre = t;
    // 节奏按这种音色自己的来；用户比自己那种音色的预设快 / 慢多少，照样带过去
    let tempo = (p.blow_rate / mine.blow_rate).clamp(0.5, 2.0);
    q.blow_rate = (home.blow_rate * tempo * scale(rng, 0.8, 1.25)).clamp(3.0, 30.0);
    let moves = home.blow_move * (p.blow_move / mine.blow_move).clamp(0.0, 4.0) * scale(rng, 0.6, 1.6);
    q.blow_move = if p.blow_move <= 0.0 { 0.0 } else { moves.clamp(0.2, 12.0) };
    q.blow_air = around(p.blow_air, 15.0, rng);
    q.blow_inhale = around(p.blow_inhale, 15.0, rng);
    q.blow_tone = shift(p.blow_tone, 12.0, rng);
    q.blow_random = around(p.blow_random, 20.0, rng);
    q.blow_dist = (p.blow_dist * scale(rng, 0.65, 1.7)).clamp(0.8, 15.0);
    q.blow_mouth = around(p.blow_mouth, 20.0, rng);
    q
}

/// 自动掏耳换成工具 `t` 和围绕 `p` 随机取的一组参数。
fn pick_variant(p: &Params, t: PickTool, rng: &mut Rng) -> Params {
    let (mine, home) = (pick_home(p.pick_tool), pick_home(t));
    let mut q = p.clone();
    q.pick_tool = t;
    let tempo = (p.pick_rate / mine.pick_rate).clamp(0.5, 2.0);
    q.pick_rate = (home.pick_rate * tempo * scale(rng, 0.8, 1.25)).clamp(20.0, 300.0);
    q.pick_rest = shift(home.pick_rest + p.pick_rest - mine.pick_rest, 15.0, rng);
    // 多半比用户设的浅一点：设的是"最深伸到哪"
    q.pick_depth = (p.pick_depth + rng.uniform(-25.0, 8.0)).clamp(0.0, 100.0);
    q.pick_lows = around(p.pick_lows, 15.0, rng);
    q.pick_grain = around(p.pick_grain, 20.0, rng);
    q.pick_tone = shift(p.pick_tone, 12.0, rng);
    q.pick_random = around(p.pick_random, 20.0, rng);
    let moves = home.pick_move * (p.pick_move / mine.pick_move).clamp(0.0, 4.0) * scale(rng, 0.6, 1.6);
    q.pick_move = if p.pick_move <= 0.0 { 0.0 } else { moves.clamp(0.2, 12.0) };
    // 手指是两只耳朵一起揉的；别的工具跟用户设的
    q.pick_both = (home.pick_both + p.pick_both - mine.pick_both).clamp(0.0, 100.0);
    q
}

/// 呼吸音轮换用的几份参数（不含用户自己设的那一份）；「轮换」为 0 或呼吸音关着时是空的。
pub fn blow_pool(p: &Params) -> Vec<Params> {
    if p.blow_rotate <= 0.0 || p.blow_level <= 0.0 {
        return Vec::new();
    }
    let mut rng = Rng::new(p.seed ^ 0x0052_4F54_4154_4542);
    let kinds = deal(&BlowTimbre::ALL, BLOW_POOL, &mut rng);
    kinds.into_iter().map(|t| blow_variant(p, t, &mut rng)).collect()
}

/// 自动掏耳轮换用的几份参数（不含用户自己设的那一份）；「轮换」为 0 或自动掏耳关着时是空的。
pub fn pick_pool(p: &Params) -> Vec<Params> {
    if p.pick_rotate <= 0.0 || p.pick_level <= 0.0 {
        return Vec::new();
    }
    let mut rng = Rng::new(p.seed ^ 0x0052_4F54_4154_4550);
    let kinds = deal(&PickTool::ALL, PICK_POOL, &mut rng);
    kinds.into_iter().map(|t| pick_variant(p, t, &mut rng)).collect()
}

/// 管"现在用第几份、什么时候换"。第 0 份是用户自己设的，1… 是备好的。
pub struct Rotor {
    rng: Rng,
    idx: usize,
    /// 这一遍里已经用过哪几份（按位）。
    seen: u64,
    /// 这一段到什么时候（样本）。
    until: f64,
    /// 排这一段时用的「轮换」秒数（变了就从现在起重新排）。
    mean_s: f32,
    /// 换了几次。
    pub count: u64,
}

impl Rotor {
    /// `mean_s`：「轮换」的秒数（≤ 0 = 不轮换，[`Rotor::due`] 永远为假）。
    pub fn new(seed: u64, mean_s: f32) -> Self {
        let mut r = Rotor { rng: Rng::new(seed ^ 0x0052_4F54_4F52_3031), idx: 0, seen: 1, until: f64::INFINITY, mean_s: 0.0, count: 0 };
        r.restart(0.0, mean_s);
        r
    }

    /// 现在用的是第几份（0 = 用户自己设的）。
    pub fn idx(&self) -> usize {
        self.idx
    }

    /// 这一段多长（样本）：平均是「轮换」那么多秒，实际在它的一半到两倍之间。
    fn span(&mut self, mean_s: f32) -> f64 {
        // 对数均匀取 0.5…2 倍，平均是 1.082 倍：除掉它
        (mean_s.max(MIN_ROTATE_S) * scale(&mut self.rng, 0.5, 2.0) / 1.082 * FS) as f64
    }

    /// 回到用户自己设的那一份，从 `now`（样本）起重新算一段。
    pub fn restart(&mut self, now: f64, mean_s: f32) {
        self.idx = 0;
        self.seen = 1;
        self.mean_s = mean_s;
        self.until = if mean_s > 0.0 { now + self.span(mean_s) } else { f64::INFINITY };
    }

    /// 换了一份设置但留在当前这一份上：份数不够了就回到第 0 份，「轮换」的秒数变了就从现在起重新算一段。
    pub fn keep(&mut self, now: f64, mean_s: f32, n: usize) {
        if mean_s <= 0.0 || self.idx > n {
            self.restart(now, mean_s);
        } else if mean_s != self.mean_s {
            self.mean_s = mean_s;
            self.until = now + self.span(mean_s);
        }
    }

    /// 该换了没有。
    pub fn due(&self, now: f64) -> bool {
        now >= self.until
    }

    /// 抽下一份并排好这一段。`n`：备好的份数（不含用户自己设的那一份，最多 63）；`kind(i)`：第 `i` 份是哪种音色 / 工具。
    /// 这一遍里用过的不再抽，都用过了就开始新的一遍；不抽正在用的那一份，尽量也不抽同一种。
    pub fn next(&mut self, now: f64, n: usize, kind: impl Fn(usize) -> usize) -> usize {
        let n = n.clamp(1, 63);
        let cur = self.idx.min(n);
        let all = (1u64 << (n + 1)) - 1;
        self.seen |= 1 << cur;
        if self.seen & all == all {
            self.seen = 1 << cur;
        }
        let left = (!self.seen & all).count_ones() as usize;
        let mut pick = cur;
        for attempt in 0..4 {
            // 还没用过的里面的第几个
            let mut j = (self.rng.unit() * left as f32) as usize % left;
            for i in 0..=n {
                if self.seen & (1 << i) == 0 {
                    if j == 0 {
                        pick = i;
                        break;
                    }
                    j -= 1;
                }
            }
            if kind(pick) != kind(cur) || attempt == 3 {
                break;
            }
        }
        self.idx = pick;
        self.seen |= 1 << pick;
        self.until = now + self.span(self.mean_s);
        self.count += 1;
        self.idx
    }

    /// 换之前停多久（秒）。
    pub fn pause(&mut self, lo: f32, hi: f32) -> f32 {
        self.rng.uniform(lo, hi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pools_are_empty_unless_rotation_is_on() {
        let d = Params::default();
        assert!(blow_pool(&d).is_empty() && pick_pool(&d).is_empty());
        assert!(blow_pool(&d.clone().blow_pillow()).is_empty() && pick_pool(&d.clone().pick_swab()).is_empty());
        // 发生器关着：开了轮换也没有
        assert!(blow_pool(&Params { blow_rotate: 60.0, ..d.clone() }).is_empty());
        assert!(pick_pool(&Params { pick_rotate: 60.0, ..d.clone() }).is_empty());
        assert_eq!(blow_pool(&Params { blow_rotate: 60.0, ..d.clone().blow_pillow() }).len(), BLOW_POOL);
        assert_eq!(pick_pool(&Params { pick_rotate: 60.0, ..d.pick_swab() }).len(), PICK_POOL);
    }

    #[test]
    fn every_kind_appears_and_only_the_rotated_fields_change() {
        let p = Params { blow_rotate: 60.0, pick_rotate: 90.0, blow_side: -40.0, pick_side: 30.0, blow_room: 25.0, bg_level: 40.0, ..Params::default().style_ku100().blow_pillow().pick_swab() };
        let (b, k) = (blow_pool(&p), pick_pool(&p));
        for t in BlowTimbre::ALL {
            assert!(b.iter().any(|q| q.blow_timbre == t), "{t:?}");
        }
        for t in PickTool::ALL {
            assert!(k.iter().any(|q| q.pick_tool == t), "{t:?}");
        }
        for q in &b {
            // 音量、左右、环境底噪和呼吸音以外的一切不动
            let back = Params { blow_timbre: p.blow_timbre, blow_rate: p.blow_rate, blow_air: p.blow_air, blow_inhale: p.blow_inhale, blow_tone: p.blow_tone, blow_random: p.blow_random, blow_dist: p.blow_dist, blow_move: p.blow_move, blow_mouth: p.blow_mouth, ..q.clone() };
            assert_eq!(back, p);
            assert!((3.0..=30.0).contains(&q.blow_rate) && (0.8..=15.0).contains(&q.blow_dist) && (0.2..=12.0).contains(&q.blow_move));
            assert!((60.0..=90.0).contains(&q.blow_air) && (35.0..=65.0).contains(&q.blow_inhale) && (38.0..=62.0).contains(&q.blow_tone));
        }
        for q in &k {
            let back = Params { pick_tool: p.pick_tool, pick_rate: p.pick_rate, pick_rest: p.pick_rest, pick_depth: p.pick_depth, pick_lows: p.pick_lows, pick_grain: p.pick_grain, pick_tone: p.pick_tone, pick_random: p.pick_random, pick_move: p.pick_move, pick_both: p.pick_both, ..q.clone() };
            assert_eq!(back, p);
            assert!((20.0..=300.0).contains(&q.pick_rate) && (65.0..=98.0).contains(&q.pick_depth));
            // 手指是两只耳朵一起揉的，别的工具跟用户设的（一次一只）
            assert_eq!(q.pick_both, if q.pick_tool == PickTool::Finger { 100.0 } else { 0.0 });
        }
        // 节奏按各自的音色 / 工具来：喘息比枕边快得多
        let rate = |t: BlowTimbre| b.iter().filter(|q| q.blow_timbre == t).map(|q| q.blow_rate).fold(0f32, f32::max);
        assert!(rate(BlowTimbre::Pant) > 15.0 && rate(BlowTimbre::Pillow) < 11.0);
        // 同一个种子给出同一套，换个种子就不一样
        assert_eq!(blow_pool(&p), b);
        assert_ne!(blow_pool(&Params { seed: 2, ..p.clone() }), b);
    }

    #[test]
    fn things_turned_off_stay_off_and_sliders_carry_over() {
        let p = Params { blow_rotate: 60.0, pick_rotate: 60.0, blow_air: 0.0, blow_mouth: 0.0, blow_move: 0.0, pick_lows: 0.0, pick_move: 0.0, ..Params::default().blow_pillow().pick_swab() };
        assert!(blow_pool(&p).iter().all(|q| q.blow_air == 0.0 && q.blow_mouth == 0.0 && q.blow_move == 0.0));
        assert!(pick_pool(&p).iter().all(|q| q.pick_lows == 0.0 && q.pick_move == 0.0));
        // 拖滑块：各份的音色 / 工具和抽到的偏移不变，中心跟着移
        let base = Params { blow_rotate: 60.0, pick_rotate: 60.0, ..Params::default().blow_pillow().pick_swab() };
        let moved = Params { blow_tone: 30.0, blow_rate: 6.0, pick_tone: 70.0, ..base.clone() };
        for (a, b) in blow_pool(&base).iter().zip(&blow_pool(&moved)) {
            assert_eq!(a.blow_timbre, b.blow_timbre);
            assert!((a.blow_tone - b.blow_tone - 20.0).abs() < 1e-3 && (b.blow_rate / a.blow_rate - 0.75).abs() < 1e-3);
            assert_eq!(a.blow_air, b.blow_air);
        }
        for (a, b) in pick_pool(&base).iter().zip(&pick_pool(&moved)) {
            assert_eq!(a.pick_tool, b.pick_tool);
            assert!((b.pick_tone - a.pick_tone - 20.0).abs() < 1e-3);
        }
    }

    #[test]
    fn rotor_changes_at_irregular_times_and_never_repeats() {
        let mut r = Rotor::new(7, 60.0);
        assert_eq!(r.idx(), 0);
        let fs = FS as f64;
        let (mut now, mut spans, mut last) = (0.0, Vec::new(), 0usize);
        for _ in 0..400 {
            assert!(!r.due(now));
            let t = r.until;
            spans.push(((t - now) / fs) as f32);
            now = t;
            assert!(r.due(now));
            // 十份里每两份是同一种
            let i = r.next(now, 10, |i| i % 5);
            assert!(i <= 10 && i != last);
            last = i;
        }
        let mean = spans.iter().sum::<f32>() / spans.len() as f32;
        let (lo, hi) = spans.iter().fold((f32::MAX, 0f32), |(a, b), &v| (a.min(v), b.max(v)));
        assert!((54.0..66.0).contains(&mean), "平均 {mean:.1} 秒");
        assert!(lo >= 27.0 && hi <= 112.0 && hi > 2.0 * lo, "{lo:.1}…{hi:.1} 秒");
        assert_eq!(r.count, 400);
        // 像洗牌：十一份（含自己设的）都轮过一遍才重新来
        let mut r = Rotor::new(11, 60.0);
        for round in 0..20 {
            let mut hit = [false; 11];
            hit[r.idx()] = true;
            for _ in 0..10 {
                let i = r.next(0.0, 10, |i| i % 5);
                assert!(!hit[i], "第 {round} 遍重复抽到 {i}");
                hit[i] = true;
            }
        }
        // 不轮换：永远不到点
        let off = Rotor::new(7, 0.0);
        assert!(!off.due(1e15));
    }

    #[test]
    fn rotor_avoids_the_same_kind_and_keeps_its_place_when_settings_change() {
        let mut r = Rotor::new(3, 30.0);
        let (mut same, mut prev) = (0, 0usize);
        for k in 0..600 {
            let i = r.next(k as f64 * 1e6, 10, |i| i % 5);
            same += (i % 5 == prev % 5) as usize;
            prev = i;
        }
        // 随便抽的话同一种约占两成；重抽三次之后很少（一遍快抽完时可能只剩同一种的）
        assert!(same < 40, "{same}");
        let at = r.idx();
        let until = r.until;
        r.keep(5e9, 30.0, 10);
        assert!(r.idx() == at && r.until == until);
        // 「轮换」的秒数变了：留在这一份上，从现在起重新算一段
        r.keep(5e9, 120.0, 10);
        assert!(r.idx() == at && r.until > 5e9 + 55.0 * FS as f64);
        // 份数不够 / 关掉了：回到用户自己设的那一份
        r.idx = 9;
        r.keep(6e9, 120.0, 4);
        assert_eq!(r.idx(), 0);
        r.next(6e9, 10, |i| i);
        r.keep(7e9, 0.0, 0);
        assert!(r.idx() == 0 && !r.due(1e15));
    }
}
