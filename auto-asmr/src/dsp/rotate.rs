//! 轮换：呼吸音、自动掏耳隔一阵换一种做法（手法、音色 / 工具）和一组参数。真人做 ASMR 不会十分钟都是同一种呼吸、
//! 同一件工具、同一个节奏；也不会掐着表、把每一样轮流来一遍。实时（主播）、试听和文件转换用的是同一套代码。
//!
//! 做法：
//!
//! 1. **备好几份设置**（界面线程，见 [`blow_pool`] / [`pick_pool`]）。每种音色 / 工具备三份手法（不紧不慢、慢、快各一），
//!    每一份 = 一种音色 / 工具 + 围绕用户当前设置随机取的一组参数：节奏按那种音色 / 工具自己的预设来（用户把节奏
//!    调快 / 调慢了多少，照样带过去），其余的在用户的值附近取。音量、左右、环境底噪不动；用户关掉的（设成 0 的气流、
//!    吸气声、口水声、换耳……）保持关掉。同一个随机种子给出同一套。
//! 2. **什么时候换、换成什么、怎么换都不固定**（音频线程，见 [`Rotor`]）。从用户自己设的那一份开始。
//!    - 每一段多长：「轮换」只是个大概。长短是对数正态的（多数比它短一点，偶尔只做一小会儿，偶尔一做就是三四倍长），
//!      相邻几段的长短有关联：有时接连换好几样，有时在一样上待很久。
//!    - 换成什么：这个"人"有自己的偏好（每个随机种子一套：有常用的，有难得用一次的；用户自己选的那一种是主力），
//!      刚用过的不急着再用，很久没用的越来越可能轮到；十次里有一次换回刚才那一份，试了一小会儿就换的三次里有一次多是换回去（但不在两份之间来回倒）。
//!      大约三次里有一次不换音色 / 工具，只换手法（同一种的另一份参数）。
//!    - 怎么换：等这一口气呼完 / 这一轮掏完。只换手法时多半不停，接着做；换音色 / 工具时有的很快（东西就在手边），
//!      多数停一下，偶尔停得久（找东西、换个姿势）。
//!    换的时候只是换一份算好的设置，不分配内存。
//! 3. **改设置时**。换了音色 / 工具（或点了预设）：回到用户自己设的那一份重新开始，让人马上听到自己选的；
//!    只动滑块：留在当前这一份上，滑块的变化照样带进去（各份都是围绕用户的值取的）。

use super::params::{BlowTimbre, Params, PickTool};
use super::rng::Rng;
use super::FS;

/// 每种音色 / 工具备几份（几种手法）。
pub const MANNERS: usize = 3;
pub const BLOW_POOL: usize = BlowTimbre::ALL.len() * MANNERS;
pub const PICK_POOL: usize = PickTool::ALL.len() * MANNERS;

/// 「轮换」最短按这么多秒算（再短就不是"换一种做法"，而是乱跳了）；一段最短这么多秒。
pub const MIN_ROTATE_S: f32 = 5.0;
const MIN_SPAN_S: f32 = 3.0;

/// 界面上「轮换」的档位（大约多少秒换一次）：关、偶尔、适中、频繁。间隔本来就不固定，界面上不给秒数；
/// 配置文件和命令行里仍然是秒数。
pub const PACES: [f32; 4] = [0.0, 150.0, 60.0, 25.0];

/// 「轮换」的秒数算第几档（[`PACES`] 的下标）：别的秒数按倍数归到最近的一档。
pub fn pace(secs: f32) -> usize {
    if secs <= 0.0 {
        0
    } else if secs >= (PACES[1] * PACES[2]).sqrt() {
        1
    } else if secs >= (PACES[2] * PACES[3]).sqrt() {
        2
    } else {
        3
    }
}

/// 三种手法的快慢（那种音色 / 工具自己的节奏的几倍）：不紧不慢、慢、快。
const PACE: [(f32, f32); MANNERS] = [(0.88, 1.14), (0.6, 0.8), (1.25, 1.6)];

/// 每一种 `MANNERS` 份、三种快慢各一。分几轮发：每一轮里各种的先后打乱，每一种从哪个快慢开始也是随机的。
/// 返回（哪一种，第几种快慢）。
fn deal<T: Copy>(all: &[T], rng: &mut Rng) -> Vec<(T, usize)> {
    let first: Vec<usize> = all.iter().map(|_| (rng.unit() * MANNERS as f32) as usize % MANNERS).collect();
    let mut out = Vec::with_capacity(all.len() * MANNERS);
    for round in 0..MANNERS {
        let mut order: Vec<usize> = (0..all.len()).collect();
        for i in (1..order.len()).rev() {
            order.swap(i, (rng.unit() * (i + 1) as f32) as usize % (i + 1));
        }
        out.extend(order.iter().map(|&k| (all[k], (first[k] + round) % MANNERS)));
    }
    out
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

/// 呼吸音换成音色 `t`、第 `pace` 种快慢和围绕 `p` 随机取的一组参数。
fn blow_variant(p: &Params, t: BlowTimbre, pace: usize, rng: &mut Rng) -> Params {
    let (mine, home) = (blow_home(p.blow_timbre), blow_home(t));
    let mut q = p.clone();
    q.blow_timbre = t;
    // 节奏按这种音色自己的来；用户比自己那种音色的预设快 / 慢多少，照样带过去
    let tempo = (p.blow_rate / mine.blow_rate).clamp(0.5, 2.0);
    q.blow_rate = (home.blow_rate * tempo * scale(rng, PACE[pace].0, PACE[pace].1)).clamp(3.0, 30.0);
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

/// 自动掏耳换成工具 `t`、第 `pace` 种快慢和围绕 `p` 随机取的一组参数。
fn pick_variant(p: &Params, t: PickTool, pace: usize, rng: &mut Rng) -> Params {
    let (mine, home) = (pick_home(p.pick_tool), pick_home(t));
    let mut q = p.clone();
    q.pick_tool = t;
    let tempo = (p.pick_rate / mine.pick_rate).clamp(0.5, 2.0);
    q.pick_rate = (home.pick_rate * tempo * scale(rng, PACE[pace].0, PACE[pace].1)).clamp(20.0, 300.0);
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
    deal(&BlowTimbre::ALL, &mut rng).into_iter().map(|(t, pace)| blow_variant(p, t, pace, &mut rng)).collect()
}

/// 自动掏耳轮换用的几份参数（不含用户自己设的那一份）；「轮换」为 0 或自动掏耳关着时是空的。
pub fn pick_pool(p: &Params) -> Vec<Params> {
    if p.pick_rotate <= 0.0 || p.pick_level <= 0.0 {
        return Vec::new();
    }
    let mut rng = Rng::new(p.seed ^ 0x0052_4F54_4154_4550);
    deal(&PickTool::ALL, &mut rng).into_iter().map(|(t, pace)| pick_variant(p, t, pace, &mut rng)).collect()
}

/// 最多几种音色 / 工具、几份设置（含用户自己设的那一份）。
const KINDS: usize = 8;
const SLOTS: usize = 32;

/// 各段长短的离散程度（对数正态的 σ）：一成多的段不到「轮换」的四成，不到一成的超过两倍。
const SPREAD: f32 = 0.65;

/// 换的时候停多久。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    /// 不停，接着做（只换手法）。
    None,
    /// 很快（东西就在手边、只是顿一下）。
    Quick,
    /// 停一下。
    Normal,
    /// 停得久（找东西、换个姿势）。
    Long,
}

/// 这一次换成什么、怎么换。
#[derive(Clone, Copy, Debug)]
pub struct Step {
    /// 换成第几份（0 = 用户自己设的）。
    pub idx: usize,
    /// 音色 / 工具没变，只换了手法。
    pub same: bool,
    pub gap: Gap,
}

/// 管"现在用第几份、什么时候换、换成哪一份、怎么换"。第 0 份是用户自己设的，1… 是备好的。
pub struct Rotor {
    rng: Rng,
    idx: usize,
    /// 上一段用的是第几份。
    prev: usize,
    /// 这一段到什么时候（样本）。
    until: f64,
    /// 排这一段时用的「轮换」秒数（变了就从现在起重新排）。
    mean_s: f32,
    /// 这个"人"对每种音色 / 工具的偏好（越大越常用；每个随机种子一套）。
    like: [f32; KINDS],
    /// 每一份刚用过没有（刚用完是 1，每换一次减一些）。
    tired: [f32; SLOTS],
    /// 每种音色 / 工具有几次没轮到了。
    idle: [f32; KINDS],
    /// 每种音色 / 工具接连用了多久（做得越久，放下之后越不急着再拿起来；0…1）。
    worn: [f32; KINDS],
    /// 相邻几段的长短是连着的：有时接连换好几样，有时在一样上待很久。
    mood: f32,
    /// 这一段是「轮换」的几倍。
    len: f32,
    /// 已经接连几次只换手法了。
    same_run: u32,
    /// 上一次是换回去的（不接连两次回头：不在两份之间来回倒）。
    went_back: bool,
    /// 换了几次；其中几次换了音色 / 工具。
    pub count: u64,
    pub kinds: u64,
}

impl Rotor {
    /// `mean_s`：「轮换」的秒数（≤ 0 = 不轮换，[`Rotor::due`] 永远为假）。
    pub fn new(seed: u64, mean_s: f32) -> Self {
        let mut rng = Rng::new(seed ^ 0x0052_4F54_4F52_3031);
        let mut like = [1f32; KINDS];
        for l in like.iter_mut() {
            *l = (0.5 * rng.normal()).exp().clamp(0.45, 2.2);
        }
        let mut r = Rotor { rng, idx: 0, prev: 0, until: f64::INFINITY, mean_s: 0.0, like, tired: [0.0; SLOTS], idle: [0.0; KINDS], worn: [0.0; KINDS], mood: 0.0, len: 1.0, same_run: 0, went_back: false, count: 0, kinds: 0 };
        r.restart(0.0, mean_s);
        r
    }

    /// 现在用的是第几份（0 = 用户自己设的）。
    pub fn idx(&self) -> usize {
        self.idx
    }

    /// 这一段多长（样本）。平均是「轮换」那么多秒，长短是对数正态的，和上一段有关联。
    fn span(&mut self, mean_s: f32) -> f64 {
        self.mood = 0.5 * self.mood + 0.866 * self.rng.normal();
        self.len = (SPREAD * self.mood - 0.5 * SPREAD * SPREAD).exp().clamp(0.2, 4.0);
        ((mean_s.max(MIN_ROTATE_S) * self.len).max(MIN_SPAN_S) * FS) as f64
    }

    /// 回到用户自己设的那一份，从 `now`（样本）起重新算一段。
    pub fn restart(&mut self, now: f64, mean_s: f32) {
        (self.idx, self.prev, self.same_run, self.mood, self.went_back) = (0, 0, 0, 0.0, false);
        self.tired = [0.0; SLOTS];
        self.idle = [0.0; KINDS];
        self.worn = [0.0; KINDS];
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

    /// 挑下一份并排好这一段。`n`：备好的份数（不含用户自己设的那一份）；`kind(i)`：第 `i` 份是哪种音色 / 工具。
    pub fn next(&mut self, now: f64, n: usize, kind: impl Fn(usize) -> usize) -> Step {
        let n = n.clamp(1, SLOTS - 1);
        let kind = |i: usize| kind(i) % KINDS;
        let cur = self.idx.min(n);
        let (ck, main) = (kind(cur), kind(0));
        for t in self.tired[..=n].iter_mut() {
            *t *= 0.55;
        }
        self.tired[cur] = 1.0;
        for (k, v) in self.idle.iter_mut().enumerate() {
            *v = if k == ck { 0.0 } else { *v + 1.0 };
        }
        for (k, v) in self.worn.iter_mut().enumerate() {
            *v = if k == ck { (*v + 0.45).min(1.0) } else { *v * 0.6 };
        }
        // 刚才那一段只做了一小会儿："试了一下"，多半换回上一份
        let tried = self.len < 0.6;
        // 只换手法：越是接连换了几次手法，越该换一种了
        let p_same = match self.same_run {
            0 => 0.36,
            1 => 0.2,
            _ => 0.06,
        };
        let mut same = self.rng.unit() < p_same;
        // 回头：换回上一份。试了一小会儿就换的，更可能是换回去
        let pk = kind(self.prev.min(n));
        // 回到同一种的另一份也是"只换手法"：接连换了两次手法就不再这样回头；刚放下的那一种做了很久的，也不急着回去
        let p_back = if tried { 0.45 } else { 0.1 } * if pk != ck { 1.0 - 0.7 * self.worn[pk] } else if self.same_run >= 2 { 0.0 } else { 1.0 };
        let back = self.rng.unit() < p_back;
        let mut pick = cur;
        let back = back && !self.went_back && self.prev != cur && self.prev <= n;
        self.went_back = back;
        if back {
            pick = self.prev;
        } else {
            let mut w = [0f32; SLOTS];
            let mut total = 0f32;
            for _ in 0..2 {
                for i in 0..=n {
                    let k = kind(i);
                    if i == cur || (k == ck) != same {
                        continue;
                    }
                    // 刚用过的那几份不急着再用
                    let mut x = 1.0 - 0.85 * self.tired[i];
                    if !same {
                        // 偏好；很久没轮到的越来越可能轮到；刚做了很久的那一种先放一放；用户自己选的那一种是主力
                        x *= self.like[k] * (1.0 + 0.1 * self.idle[k] * self.idle[k]).min(40.0) * (1.0 - 0.7 * self.worn[k]) * if k == main { 1.4 } else { 1.0 };
                    }
                    w[i] = x;
                    total += x;
                }
                if total > 0.0 {
                    break;
                }
                // 没有这样的（只有一种 / 这一种只有一份）：反过来
                same = !same;
            }
            let mut u = self.rng.unit() * total;
            for (i, &x) in w[..=n].iter().enumerate() {
                if x > 0.0 {
                    pick = i;
                    u -= x;
                    if u <= 0.0 {
                        break;
                    }
                }
            }
        }
        let same = pick != cur && kind(pick) == ck;
        self.same_run = if same { self.same_run + 1 } else { 0 };
        (self.prev, self.idx) = (cur, pick);
        self.count += 1;
        self.kinds += !same as u64;
        self.until = now + self.span(self.mean_s);
        let u = self.rng.unit();
        let gap = match (same, u) {
            (true, u) if u < 0.7 => Gap::None,
            (true, _) => Gap::Quick,
            (false, u) if u < 0.22 => Gap::Quick,
            (false, u) if u < 0.85 => Gap::Normal,
            _ => Gap::Long,
        };
        Step { idx: pick, same, gap }
    }

    /// 换的时候停多久（秒）。`lo`…`hi`：一般停这么久；很快的更短，停得久的更长。
    pub fn pause(&mut self, gap: Gap, lo: f32, hi: f32) -> f32 {
        match gap {
            Gap::None => 0.0,
            Gap::Quick => self.rng.uniform(0.35 * lo, 0.85 * lo),
            Gap::Normal => self.rng.uniform(lo, hi),
            Gap::Long => self.rng.uniform(1.3 * hi, 2.0 * hi),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paces_map_seconds_to_the_nearest_level() {
        for (i, &s) in PACES.iter().enumerate() {
            assert_eq!(pace(s), i);
        }
        // 配置文件、命令行里别的秒数：归到最近的一档
        assert_eq!([pace(-1.0), pace(600.0), pace(100.0), pace(90.0), pace(45.0), pace(38.0), pace(5.0)], [0, 1, 1, 2, 2, 3, 3]);
        let mut p = Params::default();
        assert_eq!((p.blow_pace(), p.pick_pace()), (0, 0));
        p.set_blow_pace(2);
        p.set_pick_pace(9);
        assert_eq!((p.blow_rotate, p.pick_rotate, p.blow_pace(), p.pick_pace()), (60.0, 25.0, 2, 3));
        p.set_blow_pace(0);
        assert_eq!(p.blow_rotate, 0.0);
    }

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
        // 每种音色 / 工具三份手法：慢的、不紧不慢的、快的各一，最快的比最慢的快一半以上
        for t in BlowTimbre::ALL {
            let mut v: Vec<f32> = b.iter().filter(|q| q.blow_timbre == t).map(|q| q.blow_rate).collect();
            v.sort_by(f32::total_cmp);
            assert!(v.len() == MANNERS && (v[2] / v[0] > 1.5 || v[2] >= 30.0), "{t:?} {v:?}");
        }
        for t in PickTool::ALL {
            let mut v: Vec<f32> = k.iter().filter(|q| q.pick_tool == t).map(|q| q.pick_rate).collect();
            v.sort_by(f32::total_cmp);
            assert!(v.len() == MANNERS && v[2] / v[0] > 1.5, "{t:?} {v:?}");
        }
        // 备好的份数放得进调度器
        assert!(BLOW_POOL < SLOTS && PICK_POOL < SLOTS && BlowTimbre::ALL.len() <= KINDS && PickTool::ALL.len() <= KINDS);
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
        let rate = |t: BlowTimbre| b.iter().filter(|q| q.blow_timbre == t).map(|q| q.blow_rate).product::<f32>().cbrt();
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
            assert!((a.blow_tone - b.blow_tone - 20.0).abs() < 1e-3);
            // 顶到上限的（喘息的快手法）除外
            assert!(a.blow_rate >= 30.0 || (b.blow_rate / a.blow_rate - 0.75).abs() < 1e-3);
            assert_eq!(a.blow_air, b.blow_air);
        }
        for (a, b) in pick_pool(&base).iter().zip(&pick_pool(&moved)) {
            assert_eq!(a.pick_tool, b.pick_tool);
            assert!((b.pick_tone - a.pick_tone - 20.0).abs() < 1e-3);
        }
    }

    /// 十五份备好的（五种、每种三份）加用户自己设的那一份（第 0 种）。
    fn kind5(i: usize) -> usize {
        if i == 0 {
            0
        } else {
            (i - 1) % 5
        }
    }

    #[test]
    fn segments_are_long_and_short_and_come_in_runs() {
        let mut r = Rotor::new(7, 60.0);
        assert_eq!(r.idx(), 0);
        let fs = FS as f64;
        let (mut now, mut spans) = (0.0, Vec::new());
        for _ in 0..3000 {
            assert!(!r.due(now));
            let t = r.until;
            spans.push(((t - now) / fs) as f32);
            now = t;
            assert!(r.due(now));
            r.next(now, 15, kind5);
        }
        let n = spans.len() as f32;
        let mean = spans.iter().sum::<f32>() / n;
        let (lo, hi) = spans.iter().fold((f32::MAX, 0f32), |(a, b), &v| (a.min(v), b.max(v)));
        // 「轮换」是个大概：平均差不多是它，短的只有它的两三成，长的是它的三四倍
        assert!((55.0..65.0).contains(&mean), "平均 {mean:.1} 秒");
        assert!(lo >= 12.0 && lo < 20.0 && hi > 180.0 && hi <= 240.0, "{lo:.1}…{hi:.1} 秒");
        let share = |f: &dyn Fn(f32) -> bool| spans.iter().filter(|&&v| f(v)).count() as f32 / n;
        let (brief, long, usual) = (share(&|v| v < 24.0), share(&|v| v > 120.0), share(&|v| (30.0..=90.0).contains(&v)));
        assert!((0.08..0.22).contains(&brief) && (0.04..0.14).contains(&long) && (0.45..0.75).contains(&usual), "{brief:.2} {long:.2} {usual:.2}");
        // 多数比「轮换」短一点（中位数在它的八成上下）
        let mut sorted = spans.clone();
        sorted.sort_by(f32::total_cmp);
        assert!((42.0..56.0).contains(&sorted[sorted.len() / 2]), "中位数 {:.1} 秒", sorted[sorted.len() / 2]);
        // 相邻两段的长短有关联（有时接连换好几样，有时在一样上待很久），隔开几段就没有了
        let logs: Vec<f32> = spans.iter().map(|v| v.ln()).collect();
        let m = logs.iter().sum::<f32>() / n;
        let var = logs.iter().map(|v| (v - m).powi(2)).sum::<f32>() / n;
        let corr = |lag: usize| logs.windows(lag + 1).map(|w| (w[0] - m) * (w[lag] - m)).sum::<f32>() / (n - lag as f32) / var;
        assert!((0.35..0.62).contains(&corr(1)) && corr(6).abs() < 0.12, "{:.2} {:.2}", corr(1), corr(6));
        assert_eq!(r.count, 3000);
        // 很短的「轮换」：一段最短也有 3 秒
        let mut r = Rotor::new(7, 1.0);
        for k in 0..300 {
            let t0 = k as f64 * 1e7;
            r.next(t0, 15, kind5);
            assert!(r.until - t0 >= 3.0 * fs - 1.0 && r.until - t0 <= 20.0 * fs + 1.0);
        }
        // 不轮换：永远不到点
        let off = Rotor::new(7, 0.0);
        assert!(!off.due(1e15));
    }

    /// 换 `n` 次：每次换成第几份、怎么换、换之前那一段是「轮换」的几倍。
    fn walk(seed: u64, n: usize) -> (Vec<Step>, Vec<f32>, Rotor) {
        let mut r = Rotor::new(seed, 60.0);
        let (mut steps, mut lens) = (Vec::new(), Vec::new());
        for k in 0..n {
            lens.push(r.len);
            steps.push(r.next(k as f64 * 1e7, 15, kind5));
        }
        (steps, lens, r)
    }

    #[test]
    fn what_comes_next_follows_habits_not_a_fixed_round() {
        let (steps, lens, r) = walk(3, 6000);
        let n = steps.len() as f32;
        // 不会"换"成正在用的那一份；三次里大约有一次只换手法（同一种的另一份），但不会一直只换手法
        let mut at = 0usize;
        let (mut same, mut run, mut longest) = (0usize, 0usize, 0usize);
        for s in &steps {
            assert!(s.idx <= 15 && s.idx != at);
            assert_eq!(s.same, kind5(s.idx) == kind5(at));
            run = if s.same { run + 1 } else { 0 };
            longest = longest.max(run);
            same += s.same as usize;
            at = s.idx;
        }
        assert!((0.2..0.36).contains(&(same as f32 / n)) && (2..=6).contains(&longest), "{same} {longest}");
        assert!(r.count == 6000 && r.kinds as usize == 6000 - same);
        // 有偏好：最常用的那一种占的次数比最少用的多六成以上；但每一种都轮得到，没有哪一种隔太久
        let mut uses = [0usize; 5];
        let (mut last, mut worst) = ([0usize; 5], 0usize);
        for (i, s) in steps.iter().enumerate() {
            let k = kind5(s.idx);
            uses[k] += 1;
            worst = worst.max(i - last[k]);
            last[k] = i;
        }
        let (most, least) = (*uses.iter().max().unwrap(), *uses.iter().min().unwrap());
        assert!(5 * most > 8 * least && least > 300 && worst < 36, "{uses:?} 最久隔了 {worst} 次");
        // 不是每一份轮一遍再来：十六份还没轮完就有重复用的
        let again = steps.windows(8).filter(|w| w[..7].iter().any(|s| s.idx == w[7].idx)).count() as f32 / n;
        assert!(again > 0.2, "{again:.2}");
        // 会回头：换回上上一份的比随便挑的（十五分之一）多；刚才那一段只做了一小会儿的，回头的更多
        let back = |brief: bool| {
            let v: Vec<bool> = (2..steps.len()).filter(|&i| (lens[i] < 0.6) == brief).map(|i| steps[i].idx == steps[i - 2].idx).collect();
            v.iter().filter(|&&b| b).count() as f32 / v.len() as f32
        };
        assert!((0.08..0.2).contains(&back(false)) && (0.28..0.5).contains(&back(true)), "{:.2} {:.2}", back(false), back(true));
        // 换一个种子是另一个"人"：最常用的不是同一种
        let fav = |seed: u64| {
            let mut uses = [0usize; 5];
            for s in &walk(seed, 3000).0 {
                uses[kind5(s.idx)] += 1;
            }
            // 用户自己选的那一种（第 0 种）本来就是主力，看其余的
            (1..5).max_by_key(|&k| uses[k]).unwrap()
        };
        let favs: Vec<usize> = (1..=12).map(fav).collect();
        assert!((1..5).filter(|k| favs.contains(k)).count() >= 3, "{favs:?}");
        // 同一个种子：同一个"人"，同样的顺序
        let again = walk(3, 200).0;
        assert!(again.iter().zip(&steps).all(|(a, b)| a.idx == b.idx && a.gap == b.gap));
    }

    #[test]
    fn how_the_change_is_made_varies_too() {
        let (steps, _, mut r) = walk(5, 4000);
        let share = |same: bool, g: Gap| {
            let all = steps.iter().filter(|s| s.same == same).count() as f32;
            steps.iter().filter(|s| s.same == same && s.gap == g).count() as f32 / all
        };
        // 只换手法：多半不停，接着做，有时顿一下
        assert!((0.6..0.8).contains(&share(true, Gap::None)) && (0.2..0.4).contains(&share(true, Gap::Quick)));
        assert!(share(true, Gap::Normal) == 0.0 && share(true, Gap::Long) == 0.0);
        // 换音色 / 工具：总要停，有的很快，多数停一下，偶尔停得久
        assert_eq!(share(false, Gap::None), 0.0);
        assert!((0.15..0.3).contains(&share(false, Gap::Quick)) && (0.55..0.7).contains(&share(false, Gap::Normal)) && (0.1..0.2).contains(&share(false, Gap::Long)));
        for _ in 0..200 {
            assert_eq!(r.pause(Gap::None, 1.8, 4.0), 0.0);
            assert!((0.63..=1.53).contains(&r.pause(Gap::Quick, 1.8, 4.0)));
            assert!((1.8..=4.0).contains(&r.pause(Gap::Normal, 1.8, 4.0)));
            assert!((5.2..=8.0).contains(&r.pause(Gap::Long, 1.8, 4.0)));
        }
    }

    #[test]
    fn rotor_copes_with_small_pools_and_keeps_its_place_when_settings_change() {
        // 只有一种（三份）：只能换手法；每种只有一份：每次都换一种；只有一份备好的：两份来回换
        let mut r = Rotor::new(1, 30.0);
        for k in 0..200 {
            let s = r.next(k as f64 * 1e6, 3, |_| 2);
            assert!(s.same && s.idx <= 3);
        }
        let mut r = Rotor::new(1, 30.0);
        for k in 0..200 {
            assert!(!r.next(k as f64 * 1e6, 4, |i| i).same);
        }
        let mut r = Rotor::new(1, 30.0);
        for k in 0..20 {
            assert_eq!(r.next(k as f64 * 1e6, 1, |i| i).idx, 1 - k % 2);
        }
        let mut r = Rotor::new(3, 30.0);
        for k in 0..50 {
            r.next(k as f64 * 1e6, 15, kind5);
        }
        let at = r.idx();
        let until = r.until;
        r.keep(5e9, 30.0, 15);
        assert!(r.idx() == at && r.until == until);
        // 「轮换」的秒数变了：留在这一份上，从现在起重新算一段
        r.keep(5e9, 120.0, 15);
        assert!(r.idx() == at && r.until > 5e9 + 23.0 * FS as f64);
        // 份数不够 / 关掉了：回到用户自己设的那一份
        r.idx = 9;
        r.keep(6e9, 120.0, 4);
        assert_eq!(r.idx(), 0);
        r.next(6e9, 15, kind5);
        r.keep(7e9, 0.0, 0);
        assert!(r.idx() == 0 && !r.due(1e15));
    }
}
