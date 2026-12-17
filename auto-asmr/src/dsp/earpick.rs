//! 自动掏耳：实时生成的掏耳朵声（棉签、挖耳勺、手指、绒毛棒、毛刷）。不用录音素材，一下一下地现算；
//! 实时（主播）、试听和文件转换用的是同一套代码。音量为 0 时整个模块不参与，输出与没有这个模块时逐样本相同。
//! 人声本身一点不动。和风格里的「掏耳」不是一回事：那个处理的是已经录好的摩擦声，这里是凭空生成。
//!
//! 组成（做法、实测和文献见 doc/effects.md「自动掏耳」）：
//!
//! 1. **手法**。分三层：一轮（几秒钟，然后停一下）→ 一下 → 一趟。一轮有三种：一下一下（「频率」调的就是它，
//!    实录是每秒 1–2 下）、连着来回蹭（几下叠在一起，不断）、慢慢转 / 揉（同上，但不那么一顿一顿）。每一下里面
//!    都带着快速的来回蹭：每秒 5–8 趟，每趟中间最快、掉头时几乎停住——实录的包络上每秒有 6 个上下的小鼓包，
//!    和人自己来回摩擦一个表面的速度一致（Callier 等 2015）。快的那一下更响、更亮；相邻几下的轻重、快慢是
//!    连着的。一轮完了停一会儿（「停顿」），偶尔停得久一点。
//! 2. **摩擦声**（200 Hz–3 kHz）。实录里这一段几乎是高斯噪声（20 ms 窗的峰度 3.0–3.6）：密集的小冲击连成一片
//!    （Conan 等 2013：揉搓 = 密集的冲击）。白噪声过一串双二阶滤波器，频响按实录近耳的中位谱拟合，
//!    幅度跟着这一下的速度走，再乘上几个时间尺度的随机起伏（表面的粗细不匀）。
//! 3. **颗粒**（3 kHz 以上）。实录的高频是一颗一颗的：每秒 40–100 个比周围高 12 dB 以上的"咔嗒"，每个不到
//!    0.4 ms，占了高频能量的四成到九成，幅度是长尾的（越大的越少，按幂律）——这是稀疏的冲击（刮擦）。
//!    泊松过程出冲击，密度随速度和接触力度改变，幅度按帕累托分布，和一层"嘶"一起过高频滤波器。高频的强弱只跟着摩擦声的
//!    0.37–1 次方走（实录：棉签、挖耳勺的摩擦声响 10 dB，高频只响 3–5 dB）。
//! 4. **耳道共鸣**。工具和话筒之间剩下的那段耳道是一根一头堵住的短管：在耳道口约 3 kHz，伸到最里面约 11 kHz。
//!    工具慢慢地进、在里面停一会儿、再退出来（一个来回 2–6 秒），每一下再带一点小的进出；共振峰跟着滑。
//! 5. **耳内低频**。工具在耳道里每动一下，话筒前那个小腔体里都有很强的低频压力：比摩擦声高 7–24 dB，
//!    只在被掏的那只耳朵里。棉签是连续的粉红谱隆隆声；挖耳勺每刮一下是一个约 37 Hz 的衰减振荡（刮完还响一会儿）。
//!    噪声乘上摩擦声的包络，再过共振器 / 粉红滤波器；太响时自动收住，免得限制器把人声一起压低。
//! 6. **位置**。接触声就发生在耳朵上，不经过 HRTF，直接进被掏的那只耳朵；另一只耳朵几乎听不到
//!    （挖耳勺和棉签有微弱的中频传到另一侧，棉签指定单侧时关闭）。按「换耳频率」不定时地换边，
//!    「双耳同时」时两只手一起动：节奏相同（差几十毫秒），两边的声音各算各的。
//! 7. **工具**（[`PickTool`]）。每种工具是一组数：两路滤波器、颗粒的多少和长尾、高频跟不跟手、低频的样子、
//!    一下一下的轻重起伏、三种手法各占多少。
//! 8. **响度**。按期望功率（滤波器频响 × 耳道共鸣 × 回放补偿 × K 加权）解析地算出增益：掏着的时候摩擦声的
//!    响度 = 人声的目标响度 + 音量（dB）。耳内低频在它之上，按「耳内低频」定比例。

use super::breath::shelf;
use super::dynamics::KWeight;
use super::filters::{Biquad, Fir, BUTTER_Q};
use super::params::{Params, PickTool};
use super::rng::Rng;
use super::rotate::{self, Rotor};
use super::voice::CanalComb;
use super::{db_to_lin, smoothstep, CANAL_L0, CTRL, CTRL_DT, FS};
use std::f32::consts::PI;
use std::sync::Arc;

// ---------------------------------------------------------------- 工具

/// 一个峰值均衡：中心频率（Hz）、Q、增益（dB）。
#[derive(Clone, Copy)]
struct Peak(f32, f32, f32);

/// 摩擦声那一路的滤波器个数：高通 + 3 个峰值均衡 + 低通 + 两个一样的低通（高端掉得陡，不漏到高频那一路去）。
const N_RUB: usize = 7;
/// 高频那一路：高通 + 2 个峰值均衡 + 低通。
const N_AIR: usize = 4;

/// 摩擦声（中低频）的频谱。
struct Rub {
    gain_db: f32,
    hp: f32,
    pk: [Peak; 3],
    lp: [(f32, f32); 2],
}

/// 高频（"嘶" + 颗粒）的频谱；耳道共鸣另算。
struct Air {
    gain_db: f32,
    hp: f32,
    pk: [Peak; 2],
    lp: f32,
}

/// 一种工具。
struct Tool {
    rub: Rub,
    air: Air,
    /// 颗粒：占高频能量的多少、每秒几个（连最小的都算；其中比周围高 12 dB 以上、数得出来的约占三分之一，
    /// 和实录里数到的每秒 40–100 个相当）、幅度分布的帕累托指数（越小尾巴越长，大的咔嗒越多）。
    click_frac: f32,
    click_rate: f32,
    click_k: f32,
    /// 颗粒的幅度最多是最小那一档的多少倍：实录里最大的那 1 % 比数得出来的最小的颗粒高 15–25 dB，挖耳勺的更高。
    click_cap: f32,
    /// 颗粒自己再过一个高通（Hz，0 = 不过）：棉签的颗粒越往高处越突出（实录里 11 kHz 那一带的包络峰度是 2.8 kHz 的三倍多——
    /// 它们激起的是耳道的共鸣），挖耳勺的颗粒在 4–6 kHz 最突出。
    click_hp: f32,
    /// 高频的幅度跟着摩擦声幅度的几次方走。
    air_exp: f32,
    /// 耳道共鸣的峰高（dB）；0 = 耳道被堵死，没有。
    canal_db: f32,
    /// 一般力度下 20–160 Hz 相对摩擦声 300–2000 Hz 的标定值（dB）。最终输出另有慢包络和上限。
    lf_db: f32,
    lf_f0: f32,
    lf_q: f32,
    lf_mix: [f32; 2],
    /// 低频那一路的低通（Hz；两个二阶串起来）：棉签的隆隆声一直延伸到 250 Hz 以上，挖耳勺的闷响 100 Hz 以上就没有了。
    lf_lp: f32,
    /// 每一下轻重的标准差（dB，「不规则」50 时）和相邻两下的相关。
    lev_sd: f32,
    lev_rho: f32,
    /// 来回蹭：每秒蹭几趟（一来、一回各算一趟）、蹭得多"一顿一顿"（0 = 匀，1 = 每趟之间断开）、各趟轻重的标准差（dB）。
    sweep_hz: f32,
    sweep_m: f32,
    lobe_sd: f32,
    /// 各趟长短的离散程度（对数上的标准差，「不规则」50 时）：棉签的实录里各趟相隔 0.08–0.31 秒（没有固定的拍子），
    /// 挖耳勺有的段落很匀（每秒约 10 趟）。
    sweep_cv: f32,
    /// 一趟的幅度包络：sin² 的这个幂次（越小顶越平，越大越"一顿一顿"）。
    sweep_gamma: f32,
    /// 摩擦声幅度的细起伏：三个时间尺度（80、20、5 ms）上对数幅度的标准差（奈培）。
    rough: [f32; 3],
    /// 三种手法各占多少：[一下一下, 连着来回蹭, 慢慢转 / 揉]。
    mix: [f32; 3],
    /// 一下一下时，一下占一个周期的多少。
    duty: f32,
    /// 另一只耳朵听到多少（dB，1.2 kHz 附近的窄带）；None = 听不到。
    cross_db: Option<f32>,
    /// 响度的修正（dB）：一下一下的包络、起伏的平均没有算进解析的标定，按实测补上。
    cal_db: f32,
}

static TOOLS: [Tool; 5] = [
    // 棉签：按 KU100 实录拟合（两只耳朵各十几分钟的中位谱，均方根误差 0.8 dB）
    Tool {
        rub: Rub { gain_db: 9.70, hp: 150.0, pk: [Peak(431.0, 3.36, -11.9), Peak(435.0, 5.00, 12.0), Peak(2695.0, 0.89, 8.3)], lp: [(243.0, 0.40), (2050.0, 0.51)] },
        air: Air { gain_db: -40.5, hp: 1456.0, pk: [Peak(4299.0, 0.72, -7.3), Peak(6485.0, 4.94, -0.7)], lp: 13169.0 },
        click_frac: 0.45,
        click_rate: 155.0,
        click_k: 2.4,
        click_cap: 7.0,
        click_hp: 6000.0,
        air_exp: 0.37,
        canal_db: 10.0,
        lf_db: 17.5,
        lf_f0: 40.0,
        lf_q: 1.0,
        lf_mix: [0.0, 1.0],
        lf_lp: 190.0,
        lev_sd: 3.5,
        lev_rho: 0.5,
        rough: [0.50, 0.40, 0.18],
        mix: [0.20, 0.55, 0.25],
        duty: 1.15,
        sweep_hz: 10.0,
        sweep_m: 1.0,
        lobe_sd: 7.0,
        sweep_cv: 0.45,
        sweep_gamma: 0.7,
        cross_db: Some(-39.0),
        cal_db: -4.1,
    },
    // 挖耳勺：同一段实录的后半（六段共 46 分钟）。一下一下的刮，每下一个约 37 Hz 的闷响
    Tool {
        rub: Rub { gain_db: 11.17, hp: 150.0, pk: [Peak(373.0, 5.00, -1.8), Peak(400.0, 0.40, -5.3), Peak(1071.0, 2.01, 1.8)], lp: [(217.0, 0.40), (2690.0, 0.82)] },
        air: Air { gain_db: -40.0, hp: 1204.0, pk: [Peak(4649.0, 1.41, -5.7), Peak(10380.0, 0.50, -7.4)], lp: 13581.0 },
        click_frac: 0.70,
        click_rate: 400.0,
        click_k: 1.4,
        click_cap: 16.0,
        click_hp: 0.0,
        air_exp: 0.45,
        canal_db: 5.0,
        lf_db: 36.4,
        lf_f0: 40.0,
        lf_q: 2.0,
        lf_mix: [1.0, 0.10],
        lf_lp: 130.0,
        lev_sd: 4.0,
        lev_rho: 0.5,
        rough: [0.45, 1.00, 0.90],
        mix: [0.50, 0.42, 0.08],
        duty: 1.0,
        sweep_hz: 9.5,
        sweep_m: 1.0,
        lobe_sd: 6.0,
        sweep_cv: 0.12,
        sweep_gamma: 1.6,
        cross_db: Some(-24.0),
        cal_db: 0.7,
    },
    // 手指：按另一段实录里很暗、很连续的那种声音（3 kHz 以上几乎没有：耳道口被整个堵住）
    Tool {
        rub: Rub { gain_db: -3.74, hp: 150.0, pk: [Peak(371.0, 5.00, -2.5), Peak(834.0, 0.40, 9.2), Peak(2912.0, 2.42, 11.8)], lp: [(233.0, 0.60), (1969.0, 1.15)] },
        air: Air { gain_db: -40.56, hp: 1200.0, pk: [Peak(5951.0, 0.94, -9.9), Peak(13000.0, 0.50, -11.1)], lp: 9000.0 },
        click_frac: 0.23,
        click_rate: 90.0,
        click_k: 2.4,
        click_cap: 10.0,
        click_hp: 0.0,
        air_exp: 0.5,
        canal_db: 0.0,
        lf_db: 21.0,
        lf_f0: 42.0,
        lf_q: 0.7,
        lf_mix: [1.0, 0.33],
        lf_lp: 200.0,
        lev_sd: 1.5,
        lev_rho: 0.5,
        rough: [0.10, 0.10, 0.08],
        mix: [0.05, 0.35, 0.60],
        duty: 1.1,
        sweep_hz: 4.5,
        sweep_m: 0.45,
        lobe_sd: 1.0,
        sweep_cv: 0.40,
        sweep_gamma: 0.7,
        cross_db: None,
        cal_db: -8.4,
    },
    // 绒毛棒（梵天）：同一段实录里柔而匀、几乎没有颗粒的那种声音
    Tool {
        rub: Rub { gain_db: 16.98, hp: 150.0, pk: [Peak(432.0, 2.91, -12.0), Peak(435.0, 5.00, 11.4), Peak(995.0, 1.57, -2.5)], lp: [(188.0, 0.40), (2766.0, 0.51)] },
        air: Air { gain_db: -29.91, hp: 1645.0, pk: [Peak(5178.0, 0.56, -12.0), Peak(10424.0, 2.48, -3.0)], lp: 14996.0 },
        click_frac: 0.06,
        click_rate: 40.0,
        click_k: 2.4,
        click_cap: 10.0,
        click_hp: 0.0,
        air_exp: 0.5,
        canal_db: 5.0,
        lf_db: 29.3,
        lf_f0: 42.0,
        lf_q: 0.7,
        lf_mix: [1.0, 0.33],
        lf_lp: 200.0,
        lev_sd: 3.5,
        lev_rho: 0.4,
        rough: [0.20, 0.20, 0.10],
        mix: [0.30, 0.30, 0.40],
        duty: 0.9,
        sweep_hz: 5.5,
        sweep_m: 0.7,
        lobe_sd: 5.5,
        sweep_cv: 0.40,
        sweep_gamma: 0.7,
        cross_db: None,
        cal_db: -6.1,
    },
    // 毛刷：同一段实录里最亮、"沙沙"的那种声音（高频和摩擦声一起起落）
    Tool {
        rub: Rub { gain_db: -5.85, hp: 150.0, pk: [Peak(373.0, 1.73, -12.0), Peak(515.0, 2.41, -6.5), Peak(1438.0, 1.24, 3.4)], lp: [(429.0, 2.00), (2803.0, 1.20)] },
        air: Air { gain_db: -29.57, hp: 1200.0, pk: [Peak(5187.0, 1.06, -6.9), Peak(12049.0, 4.14, -1.9)], lp: 15223.0 },
        click_frac: 0.30,
        click_rate: 130.0,
        click_k: 3.3,
        click_cap: 10.0,
        click_hp: 0.0,
        air_exp: 1.0,
        canal_db: 4.0,
        lf_db: 22.9,
        lf_f0: 42.0,
        lf_q: 0.7,
        lf_mix: [1.0, 0.33],
        lf_lp: 200.0,
        lev_sd: 3.0,
        lev_rho: 0.7,
        rough: [0.25, 0.20, 0.12],
        mix: [0.15, 0.50, 0.35],
        duty: 0.9,
        sweep_hz: 5.0,
        sweep_m: 0.65,
        lobe_sd: 4.0,
        sweep_cv: 0.40,
        sweep_gamma: 0.7,
        cross_db: None,
        cal_db: -8.2,
    },
];

fn tool(t: PickTool) -> &'static Tool {
    &TOOLS[t.index()]
}

/// 工具的名字。
pub fn tool_name(t: PickTool, english: bool) -> &'static str {
    match (t, english) {
        (PickTool::Swab, false) => "棉签",
        (PickTool::Scoop, false) => "挖耳勺",
        (PickTool::Finger, false) => "手指",
        (PickTool::Puff, false) => "绒毛棒",
        (PickTool::Brush, false) => "毛刷",
        (PickTool::Swab, true) => "Cotton swab",
        (PickTool::Scoop, true) => "Ear pick",
        (PickTool::Finger, true) => "Finger",
        (PickTool::Puff, true) => "Down puff",
        (PickTool::Brush, true) => "Brush",
    }
}

// ---------------------------------------------------------------- 标定用的常数

/// 伸到最里面时工具和话筒之间还剩多长（米）：「深浅」100 时共振约 13 kHz，90 ≈ 实录的 11 kHz。
const L_DEEP: f32 = 0.0065;
/// 拟合频谱时的"一般力度"：摩擦声的幅度是它时，两路的比例就是实录的中位谱。
const D_REF: f32 = 0.2;
/// 摩擦声幅度细起伏的三个时间尺度（秒）。
const ROUGH_TAU: [f32; 3] = [0.08, 0.02, 0.005];
/// 高频、低频各自再有一点自己的起伏（时间常数，秒；对数幅度的标准差，奈培）。
const AIR_TAU: f32 = 0.03;
const AIR_SIGMA: f32 = 0.45;
const LF_TAU: f32 = 0.2;
const LF_SIGMA: f32 = 0.34;
/// 耳内低频的幅度跟着摩擦声幅度的这个幂次走：实录里每一下的"低频 − 摩擦声"在 4–18 dB 之间变（棉签），
/// 摩擦声轻的那一下低频相对更足；两者包络的相关 0.5–0.8。
const LF_EXP: f32 = 0.90;
/// 低频那一路的高通（Hz）；低通按工具取（两个二阶串起来，裙边不漏到摩擦声的频段）。
/// 低频的包络比摩擦声的慢：一阶平滑的时间常数（秒）。腔体里的压力跟着工具的位移走，不跟着每一颗小颗粒；
/// 实录里两者包络的相关只有 0.3–0.8。
const LF_ENV_TAU: f32 = 0.008;
const LF_HP: f32 = 18.0;
/// 耳内低频的均方根最高到"人声的目标响度 + 这么多 dB"（dBFS），再强就收住（收的是响度，不是削波形）。
const LF_CAP_DB: f32 = -4.0;
/// 响的那一下也快：声级 ∝ 速度的 0.8 次方（Ben Abdelounis 等 2010：0.7–0.96），一下短一半 = 快一倍 = 约 +4.8 dB。
const SPEED_DB: f32 = 16.0;
/// 快的那一下也亮：摩擦声的低通跟着速度上移（Conan 等 2013、Thoret 等 2014：截止频率 ∝ 速度）；这里只取 0.25 次方，
/// 实录里一下一下之间谱重心的变化不大。
const SPEED_FJ: f32 = 0.25;
/// 手上的劲有个上限：摩擦声的幅度超过它就压住（压的是包络，不是把波形削平）。实录里各频带包络的偏斜是 2–5
/// （幅度按对数正态乘出来的话会到 5–14）：响的那些"顶着天花板"，轻的拖一条长尾。
const D_SAT: f32 = 1.0;
/// 响的时候闷、轻的时候亮：摩擦声每响 1 dB，1 kHz 以上（高搁架）多掉这么多 dB。实录里摩擦声从轻到响差 24 dB 时，
/// 2 kHz 只差 16 dB、4 kHz 只差 13 dB。再加一点自己慢慢漂的出入（标准差 dB、时间常数秒）：实录的谱重心有 0.4–0.8 个
/// 倍频程的起伏，隔 0.2 秒还有 0.2–0.4 的相关。
const TILT_FC: f32 = 1000.0;
const TILT_PER_DB: f32 = 0.33;
const TILT_SIGMA: f32 = 3.0;
const TILT_TAU: f32 = 0.3;
const TILT_MAX: f32 = 12.0;
/// 摩擦声低端的转折频率慢慢地漂（对数上的标准差，倍频程；时间常数，秒；最多偏这么多个倍频程）：黏滑的快慢、
/// 压得紧不紧一直在变。实录里 150 Hz–3 kHz 的谱重心隔 50 ms 还有 0.4–0.6 的相关，固定不动的滤波器只有 0.2。
const COLOR_SIGMA: f32 = 0.6;
const COLOR_TAU: f32 = 0.5;
const COLOR_MAX: f32 = 1.6;
/// 来回蹭的快慢慢慢漂（时间常数，秒；对数上的标准差，「不规则」50 时）。
const SWEEP_TAU: f32 = 1.5;
const SWEEP_SIGMA: f32 = 0.12;
/// 同时最多几下叠在一起。
const MAX_STROKES: usize = 6;
/// 双耳同时：另一只手最多晚这么多样本（30 ms）。
const MAX_LAG: f32 = 0.03 * FS;
/// 提前多少样本把下一下排好。
const PLAN_AHEAD: f64 = 0.05 * FS as f64;
/// 一只耳朵没声了之后再算这么多样本（低频共振器的尾巴）。
const QUIET_AFTER: usize = (0.5 * FS) as usize;
/// 均匀分布随机数（−0.5…0.5）乘上它，方差是 1。
const SQRT_12: f32 = 3.464_101_6;
/// 另一只耳朵听到的那一点声音：带通的中心频率和 Q（挖耳勺的实录：1–1.6 kHz 的窄带，和每一下同步）。
const CROSS_FC: f32 = 1250.0;
const CROSS_Q: f32 = 2.5;

/// Paul Kellet 的三极点粉红噪声滤波器（极点、各自的增益、直通的增益）。
const PINK_P: [f32; 3] = [0.997_65, 0.963_00, 0.570_00];
const PINK_G: [f32; 3] = [0.099_046_0, 0.296_516_4, 1.052_691_3];
const PINK_D: f32 = 0.1848;

fn ou_coef(tau: f32) -> f32 {
    (-CTRL_DT / tau).exp()
}

#[inline]
fn ou_step(x: &mut f32, a: f32, n: f32) {
    *x = a * *x + (1.0 - a * a).sqrt() * n;
}

/// 「明暗」（0–1，0.5 = 这种工具本来的样子）：摩擦声的高端上移多少个倍频程，高频那一路加多少 dB。
fn tone_shift(tone: f32) -> (f32, f32) {
    let d = 2.0 * (tone.clamp(0.0, 1.0) - 0.5);
    // 降低摩擦声的低通也会减少中频，偏暗处再多收 2 dB 细沙声，保持明暗对比。
    (1.2 * d, 10.0 * d + 2.0 * d.min(0.0))
}

/// 摩擦声那一路的滤波器。`oct`：高端上移多少个倍频程（「明暗」）；`fj`：这一下的快慢带来的频率倍数。
fn rub_sections(r: &Rub, oct: f32, fj: f32) -> [Biquad; N_RUB] {
    let hf = 2f32.powf(oct);
    let mut s = [Biquad::default(); N_RUB];
    s[0] = Biquad::highpass(r.hp, BUTTER_Q);
    for (i, pk) in r.pk.iter().enumerate() {
        s[1 + i] = Biquad::peaking((pk.0 * fj).clamp(60.0, 16_000.0), pk.1, pk.2);
    }
    s[4] = Biquad::lowpass((r.lp[0].0 * fj).clamp(80.0, 8000.0), r.lp[0].1);
    s[5] = Biquad::lowpass((r.lp[1].0 * hf * fj.sqrt()).clamp(300.0, 16_000.0), r.lp[1].1);
    s[6] = s[5];
    s
}

/// 颗粒自己的高通：过了之后峰值会矮一些，这里把增益补回来（按冲击响应的能量）。
fn click_filter(tl: &Tool) -> Biquad {
    if tl.click_hp <= 0.0 {
        return Biquad::default();
    }
    let hp = Biquad::highpass(tl.click_hp, BUTTER_Q);
    // 冲击过高通后的能量 = ∫|H|² df / (FS/2)
    let (mut e, n) = (0f32, 240);
    for i in 0..n {
        e += hp.mag2((i as f32 + 0.5) * FS / 2.0 / n as f32);
    }
    let g = (n as f32 / e.max(1e-6)).sqrt();
    let mut b = hp;
    b.scale(g);
    b
}

fn air_sections(a: &Air) -> [Biquad; N_AIR] {
    [Biquad::highpass(a.hp, BUTTER_Q), Biquad::peaking(a.pk[0].0, a.pk[0].1, a.pk[0].2), Biquad::peaking(a.pk[1].0, a.pk[1].1, a.pk[1].2), Biquad::lowpass(a.lp, BUTTER_Q)]
}

/// 低频那一路在频率 `f` 处的功率增益：共振（带共振峰的二阶低通，直流增益 1）和粉红（在 40 Hz 处归一）按 `mix` 相加，再过高通、低通。
fn lf_response(res: &Biquad, mix: [f32; 2], pink_norm: f32, hp: &Biquad, lp: &Biquad, f: f32) -> f32 {
    let w = 2.0 * PI * f / FS;
    let (sn, cs) = w.sin_cos();
    // 粉红：Σ g / (1 − p·e^{−jw}) + d
    let (mut re, mut im) = (PINK_D, 0f32);
    for (p, g) in PINK_P.iter().zip(PINK_G) {
        let (dr, di) = (1.0 - p * cs, p * sn);
        let d2 = dr * dr + di * di;
        re += g * dr / d2;
        im -= g * di / d2;
    }
    let (rr, ri) = res.response(f);
    let (re, im) = (mix[0] * rr + mix[1] * pink_norm * re, mix[0] * ri + mix[1] * pink_norm * im);
    (re * re + im * im) * hp.mag2(f) * lp.mag2(f).powi(2)
}

fn pink_mag(f: f32) -> f32 {
    let one = Biquad::default();
    lf_response(&one, [0.0, 1.0], 1.0, &one, &one, f).sqrt()
}

/// 一个 FIR 在频率 `f` 处的功率增益。
fn fir_mag2(h: &[f32], f: f32) -> f32 {
    let w = 2.0 * PI * f / FS;
    let (mut re, mut im) = (0f32, 0f32);
    for (n, &v) in h.iter().enumerate() {
        let (s, c) = (w * n as f32).sin_cos();
        re += v * c;
        im -= v * s;
    }
    re * re + im * im
}

/// 耳道梳状滤波器在几个深度上的平均功率增益（深的地方待得久）：标定响度用。
fn comb_avg(g: f32, depth: f32, f: f32) -> f32 {
    if g <= 0.0 {
        return 1.0;
    }
    const U: [(f32, f32); 5] = [(0.05, 0.2), (0.3, 0.1), (0.55, 0.15), (0.8, 0.25), (0.95, 0.3)];
    let mut acc = 0.0;
    for (u, w) in U {
        let d = CanalComb::delay(canal_len(u * depth));
        let (s, c) = (2.0 * PI * f / FS * d).sin_cos();
        acc += w * (1.0 + g) * (1.0 + g) / ((1.0 + g * c).powi(2) + (g * s).powi(2));
    }
    acc
}

/// 伸进去多少（0 = 耳道口，1 = 最里面）→ 工具和话筒之间还剩多长（米）。在共振频率的对数上是匀的。
fn canal_len(u: f32) -> f32 {
    CANAL_L0 * (L_DEEP / CANAL_L0).powf(u.clamp(0.0, 1.0))
}

// ---------------------------------------------------------------- 一份设置（在界面线程里算好）

/// 由参数算好的自动掏耳设置。在界面线程里算（不到 1 ms），交给音频线程。
pub struct PickSetup {
    /// 摩擦声比人声的目标响度低多少（dB，负数）。
    pub level_db: f32,
    tool: &'static Tool,
    /// 一下一下时每秒几下。
    rate: f32,
    rest: f32,
    random: f32,
    depth: f32,
    /// 摩擦声的高端上移多少个倍频程。
    oct: f32,
    /// 两路各自的增益（线性）。
    rub_gain: f32,
    air_gain: f32,
    /// 颗粒：每个样本出一个的概率、最小的幅度、帕累托指数的倒数；"嘶"占的幅度。
    click_p: f32,
    click_amin: f32,
    click_ik: f32,
    hiss: f32,
    /// 耳道梳状滤波器的反馈。
    canal_g: f32,
    /// 低频：噪声要乘的增益（摩擦声幅度为 [`D_REF`] 时）；None = 关。共振器、粉红的归一、两份的比例。
    lf_gain: Option<f32>,
    lf_res: Biquad,
    lf_mix: [f32; 2],
    /// 低频噪声的幅度为 1 时，过完滤波器的均方根（收住太强的低频时用）。
    lf_rms: f32,
    /// 另一只耳朵的那一点声音的增益。
    cross_gain: f32,
    moves: f32,
    side: f32,
    both: f32,
    /// 摩擦声幅度为 1 时两路之和的 K 加权功率。
    p_unit: f32,
    /// 是哪件工具。
    pub kind: PickTool,
    /// 轮换：平均多少秒换一次（0 = 不轮换），和备好的那几份设置（见 [`super::rotate`]；备好的那几份自己不再带）。
    rotate_s: f32,
    pool: Vec<Arc<PickSetup>>,
}

impl PickSetup {
    /// 音量为 0 时 None（不生成）。`playback`：回放补偿 FIR（和人声过同一个）。
    /// 开着「轮换」时把要轮换的那几份设置也一起算好。
    pub fn new(p: &Params, playback: Option<&[f32]>) -> Option<PickSetup> {
        let mut s = Self::one(p, playback)?;
        s.pool = rotate::pick_pool(p).iter().filter_map(|q| Self::one(q, playback)).map(Arc::new).collect();
        s.rotate_s = if s.pool.is_empty() { 0.0 } else { p.pick_rotate };
        Some(s)
    }

    /// 第 `i` 份：0 = 用户自己设的这一份，1… = 轮换用的。
    fn variant(self: &Arc<Self>, i: usize) -> &Arc<PickSetup> {
        if i == 0 {
            self
        } else {
            self.pool.get(i - 1).unwrap_or(self)
        }
    }

    /// 一份设置（不带轮换）。
    fn one(p: &Params, playback: Option<&[f32]>) -> Option<PickSetup> {
        if p.pick_level <= 0.0 {
            return None;
        }
        let tl = tool(p.pick_tool);
        let (oct, air_db) = tone_shift(p.pick_tone / 100.0);
        let depth = (p.pick_depth / 100.0).clamp(0.0, 1.0);
        let canal_g = if tl.canal_db > 0.0 { CanalComb::feedback(tl.canal_db) } else { 0.0 };
        let (rub_gain, air_gain) = (db_to_lin(tl.rub.gain_db), db_to_lin(tl.air.gain_db + air_db));
        let (rub, air) = (rub_sections(&tl.rub, oct, 1.0), air_sections(&tl.air));
        let kw = KWeight::new();
        // 对数频率网格上的梯形积分：白噪声（方差 1）的单边功率谱密度是 2 / FS
        const NF: usize = 200;
        let (f_lo, f_hi) = (40f32, 18_000f32);
        let step = (f_hi / f_lo).ln() / (NF - 1) as f32;
        let (mut pk, mut p_mid) = (0f32, 0f32);
        for i in 0..NF {
            let f = f_lo * (step * i as f32).exp();
            let w = f * step * if i == 0 || i == NF - 1 { 0.5 } else { 1.0 };
            let out = kw.mag2(f) * playback.map_or(1.0, |pb| fir_mag2(pb, f));
            let r = rub_gain * rub_gain * rub.iter().map(|b| b.mag2(f)).product::<f32>();
            let a = air_gain * air_gain * air.iter().map(|b| b.mag2(f)).product::<f32>();
            // 一般力度（D_REF）下两路的比例就是拟合的那样
            pk += w * (r + a) * comb_avg(canal_g, depth, f) * out;
            if (300.0..=2000.0).contains(&f) {
                p_mid += w * r;
            }
        }
        // 颗粒：占高频能量 φ，每秒 λ 个，幅度 a = a_min·u^(−1/k)（封顶 click_cap 倍）
        let g = (p.pick_grain / 50.0).clamp(0.0, 2.0);
        let phi = (tl.click_frac * g / (1.0 + tl.click_frac * (g - 1.0))).clamp(0.0, 0.97);
        let lambda = tl.click_rate * g.powf(1.3);
        let (click_p, click_amin, hiss) = if phi > 0.0 && lambda > 0.0 {
            let k = tl.click_k;
            let cap = tl.click_cap;
            let u_min = cap.powf(-k);
            let e = 1.0 - 2.0 / k;
            let m2 = if e.abs() < 1e-3 { -u_min.ln() } else { (1.0 - u_min.powf(e)) / e } + u_min * cap * cap;
            (lambda / FS, (phi * FS / (lambda * m2)).sqrt(), (1.0 - phi).sqrt())
        } else {
            (0.0, 0.0, 1.0)
        };
        // 低频：20–160 Hz 的功率 = 摩擦声 300–2000 Hz 的功率 × 10^(lf_db/10)
        let lf_res = Biquad::lowpass(tl.lf_f0, tl.lf_q);
        let pink_norm = 1.0 / pink_mag(40.0);
        let lf_mix = [tl.lf_mix[0], tl.lf_mix[1] * pink_norm];
        let (hp, lp) = (Biquad::highpass(LF_HP, BUTTER_Q), Biquad::lowpass(tl.lf_lp, 0.6));
        let one = [tl.lf_mix[0], tl.lf_mix[1]];
        let mut p_lf = 0f32;
        let mut f = 20.0;
        while f <= 160.0 {
            p_lf += lf_response(&lf_res, one, pink_norm, &hp, &lp, f);
            f += 1.0;
        }
        // 低频噪声要乘的幅度：一般力度下，它过完滤波器在 20–160 Hz 的功率 = 摩擦声 300–2000 Hz 的功率 × 10^(dB/10)
        let lf_gain = (p.pick_lows > 0.0).then(|| D_REF * (p_mid / p_lf.max(1e-30)).sqrt() * db_to_lin(tl.lf_db + 0.3 * (p.pick_lows.min(100.0) - 50.0)));
        Some(PickSetup {
            level_db: -40.0 + 0.4 * p.pick_level.min(100.0),
            tool: tl,
            rate: p.pick_rate.clamp(20.0, 300.0) / 60.0,
            rest: (p.pick_rest / 100.0).clamp(0.0, 1.0),
            random: (p.pick_random / 100.0).clamp(0.0, 1.0),
            depth,
            oct,
            rub_gain,
            air_gain,
            click_p,
            click_amin,
            click_ik: 1.0 / tl.click_k,
            hiss,
            canal_g,
            lf_gain,
            lf_res,
            lf_mix,
            lf_rms: (p_lf * 2.0 / FS).sqrt(),
            cross_gain: if p.pick_tool == PickTool::Swab && p.pick_side.abs() >= 100.0 { 0.0 } else { tl.cross_db.map_or(0.0, db_to_lin) },
            moves: p.pick_move.max(0.0),
            side: (p.pick_side / 100.0).clamp(-1.0, 1.0),
            both: (p.pick_both / 100.0).clamp(0.0, 1.0),
            p_unit: (pk * 2.0 / FS * D_REF * D_REF * db_to_lin(-2.0 * tl.cal_db)).max(1e-30),
            kind: p.pick_tool,
            rotate_s: 0.0,
            pool: Vec::new(),
        })
    }
}

/// 写进文件转换完成说明里的一句话；自动掏耳关着时是空串。
pub fn describe(p: &Params, english: bool) -> String {
    let Some(db) = p.pick_db() else { return String::new() };
    let name = tool_name(p.pick_tool, english);
    let rot = p.pick_rotate.max(rotate::MIN_ROTATE_S);
    if english {
        let rotate = if p.pick_rotate > 0.0 { format!("; changing the manner or the tool about every {rot:.0} s, irregularly") } else { String::new() };
        format!("Ear cleaning: {name}, {:.0} dB below the voice ({:.0} strokes/min, pauses {:.0}, depth {:.0}, in-ear lows {:.0}, grain {:.0}, tone {:.0}, irregularity {:.0}, {:.1} ear changes/min, both ears {:.0}{rotate})", -db, p.pick_rate, p.pick_rest, p.pick_depth, p.pick_lows, p.pick_grain, p.pick_tone, p.pick_random, p.pick_move, p.pick_both)
    } else {
        let rotate = if p.pick_rotate > 0.0 { format!("；大约每 {rot:.0} 秒换一次手法或工具，长短不定") } else { String::new() };
        format!("自动掏耳：{name}，比人声低 {:.0} dB（每分钟 {:.0} 下，停顿 {:.0}，深浅 {:.0}，耳内低频 {:.0}，颗粒 {:.0}，明暗 {:.0}，不规则 {:.0}，每分钟换耳 {:.1} 次，双耳同时 {:.0}{rotate}）", -db, p.pick_rate, p.pick_rest, p.pick_depth, p.pick_lows, p.pick_grain, p.pick_tone, p.pick_random, p.pick_move, p.pick_both)
    }
}

// ---------------------------------------------------------------- 手法

/// 一下的幅度包络：升余弦的 `gamma` 次方，`skew` 把最响的地方往前 / 往后挪一点。`t` = 0…1。
#[inline]
fn bell(t: f32, skew: f32, gamma: f32) -> f32 {
    if t <= 0.0 || t >= 1.0 {
        return 0.0;
    }
    (PI * t.powf(skew)).sin().powi(2).powf(gamma)
}

/// 排好的一下。
#[derive(Clone, Copy)]
struct Stroke {
    id: u64,
    t0: f64,
    dur: f32,
    /// 幅度：[先动的那只手, 另一只手]。
    amp: [f32; 2],
    skew: f32,
    gamma: f32,
    /// 这一下的快慢带来的频率倍数。
    fj: f32,
    /// 这一下带着工具进（正）/ 出（负）多少。
    wig: f32,
}

/// 一只耳朵这个时刻的手法：摩擦声的幅度、是第几下（换了就重调滤波器）、频率倍数、伸进去多少。
#[derive(Clone, Copy, Default)]
struct Touch {
    drive: f32,
    id: u64,
    fj: f32,
    depth: f32,
}

/// 手：排一轮一轮、一下一下，管进出和换耳朵。
struct Hand {
    rng: Rng,
    strokes: [Option<Stroke>; MAX_STROKES],
    next_id: u64,
    /// 下一下从什么时候开始（样本）。
    next_t: f64,
    /// 这一轮还剩几下、是哪种手法、这一轮整体快慢的倍数。
    left: u32,
    kind: usize,
    tempo: f32,
    first: bool,
    ar_lev: f32,
    ar_tempo: f32,
    dir: f32,
    /// 来回蹭：相位（每过 1 是一趟）、现在每秒几趟、快慢的漂移、这一趟和上一趟的轻重（[先动的手, 另一只手] × [这一趟, 上一趟]，线性）、
    /// 一顿一顿的程度（现在的、这一轮要去的）。
    phi: f64,
    sw_hz: f32,
    sw_ou: f32,
    sw_k: i64,
    /// 这一趟比平均快多少倍、蹭得多一顿一顿（[这一趟, 上一趟]，相对这一轮的程度）。
    sw_fast: f32,
    sw_m: [f32; 2],
    sw_gamma: f32,
    sw_g: [[f32; 2]; 2],
    sw_ar: f32,
    m_cur: f32,
    m_tgt: f32,
    /// 进出：现在这一段从哪到哪、什么时候开始、多长（样本），是"停在外面 → 进 → 停在里面 → 出"的第几步。
    d_step: u8,
    d_t0: f64,
    d_dur: f32,
    d_from: f32,
    d_to: f32,
    /// 现在在掏哪只耳朵（[左, 右]）、哪只手先动、各晚多少样本。
    ears: [bool; 2],
    lead: usize,
    lag: [f32; 2],
    /// 排好的换耳：到这个时刻换成这样。
    switch: Option<(f64, [bool; 2])>,
    mv_acc: f32,
    mv_thr: f32,
    bout_t: f64,
}

impl Hand {
    fn new(s: &PickSetup, seed: u64) -> Self {
        let mut rng = Rng::new(seed ^ 0x0045_4152_5049_434B);
        let ears = Self::choose(s, &mut rng, None);
        // 打开后半秒到一秒来第一下
        let next_t = (rng.uniform(0.5, 1.0) * FS) as f64;
        let mut h = Hand {
            rng,
            strokes: [None; MAX_STROKES],
            next_id: 1,
            next_t,
            left: 0,
            kind: 0,
            tempo: 1.0,
            first: true,
            ar_lev: 0.0,
            ar_tempo: 0.0,
            dir: 1.0,
            phi: 0.0,
            sw_hz: s.tool.sweep_hz,
            sw_ou: 0.0,
            sw_k: 0,
            sw_fast: 1.0,
            sw_m: [1.0; 2],
            sw_gamma: s.tool.sweep_gamma,
            sw_g: [[1.0; 2]; 2],
            sw_ar: 0.0,
            m_cur: s.tool.sweep_m,
            m_tgt: s.tool.sweep_m,
            d_step: 0,
            d_t0: 0.0,
            d_dur: next_t as f32,
            d_from: 0.0,
            d_to: 0.0,
            ears,
            lead: 0,
            lag: [0.0; 2],
            switch: None,
            mv_acc: 0.0,
            mv_thr: 1.0,
            bout_t: next_t,
        };
        h.set_lag();
        h.mv_acc = h.rng.unit() * 0.4;
        h
    }

    /// 掏哪只耳朵。`cur`：现在的（None = 刚开始）。
    fn choose(s: &PickSetup, rng: &mut Rng, cur: Option<[bool; 2]>) -> [bool; 2] {
        let one = |right: bool| [!right, right];
        if s.side.abs() >= 0.999 {
            return one(s.side > 0.0);
        }
        if rng.unit() < s.both {
            return [true, true];
        }
        match cur {
            // 从一只耳朵换：换到另一只
            Some([l, r]) if l != r => one(l),
            _ => one(rng.unit() < 0.5 + 0.5 * s.side),
        }
    }

    /// 双耳同时：随机定哪只手先动，另一只晚一点。
    fn set_lag(&mut self) {
        self.lead = (self.rng.unit() < 0.5) as usize;
        let lag = self.rng.uniform(0.0, MAX_LAG);
        self.lag = [0.0; 2];
        self.lag[1 - self.lead] = lag;
    }

    /// 参数要求的和现在掏的耳朵对不上（刚改了「左右」「双耳同时」）。
    fn mismatch(&self, s: &PickSetup) -> bool {
        let both = self.ears[0] && self.ears[1];
        if s.side.abs() >= 0.999 {
            both || self.ears[1] != (s.side > 0.0)
        } else {
            (s.both >= 0.999 && !both) || (s.both <= 0.001 && both)
        }
    }

    /// 伸进去多少（0…1，慢的那一层）。
    fn depth_at(&self, t: f64) -> f32 {
        self.d_from + (self.d_to - self.d_from) * smoothstep(((t - self.d_t0) / self.d_dur.max(1.0) as f64) as f32)
    }

    /// 进出的下一段。
    fn next_depth(&mut self, s: &PickSetup, t: f64) {
        let j = (2.0 * s.random).min(1.0);
        self.d_from = self.d_to;
        self.d_t0 = t;
        self.d_step = (self.d_step + 1) % 4;
        // 在给定范围里取：完全规律时取正中
        let mut pick = |a: f32, b: f32| 0.5 * (a + b) + (self.rng.unit() - 0.5) * (b - a) * j;
        let secs = match self.d_step {
            // 在耳道口停一下
            0 => pick(0.15, 0.9),
            // 伸进去：偶尔只伸到一半
            1 => {
                let half = pick(0.0, 1.0) > 0.8;
                self.d_to = if half { pick(0.4, 0.65) } else { pick(0.8, 1.0) };
                pick(0.5, 1.6)
            }
            // 在里面停一会儿
            2 => pick(0.5, 3.0),
            // 退出来：有时只退一半
            _ => {
                let half = pick(0.0, 1.0) > 0.7;
                self.d_to = if half { pick(0.3, 0.5) } else { pick(0.0, 0.18) };
                pick(0.5, 1.6)
            }
        };
        self.d_dur = secs * FS;
    }

    /// 开始新的一轮：先停一会儿（这时候可能换耳朵），再定手法和几下。
    fn new_bout(&mut self, s: &PickSetup, n_moves: &mut u64) {
        let x = s.random;
        let j = (2.0 * x).min(1.0);
        let t_end = self.next_t;
        let mut pause = 0.0;
        if !self.first {
            let med = 0.1 + 0.25 * (2.0 * s.rest).powf(3.5);
            pause = med * (0.6 * j * self.rng.normal()).exp();
            // 偶尔停得久一点
            if self.rng.unit() < 0.2 * j * s.rest {
                pause *= self.rng.uniform(3.0, 6.0);
            }
            pause = pause.clamp(0.08, 30.0);
            // 换耳朵：按「换耳频率」累计；偏向的那一边待得久
            let mins = ((t_end - self.bout_t) / FS as f64 / 60.0) as f32 + pause / 60.0;
            let one = self.ears[0] != self.ears[1];
            let lean = if one { 1.0 - s.side * if self.ears[1] { 1.0 } else { -1.0 } } else { 1.0 };
            self.mv_acc += s.moves * mins * lean;
            if self.mismatch(s) || (self.mv_acc >= self.mv_thr && s.side.abs() < 0.999) {
                let to = Self::choose(s, &mut self.rng, Some(self.ears));
                if to != self.ears {
                    pause = pause.max(self.rng.uniform(1.0, 2.2));
                    self.switch = Some((t_end + (0.45 * pause * FS) as f64, to));
                    *n_moves += 1;
                    // 先整个拿出来，到了另一只耳朵再从耳道口慢慢伸进去
                    (self.d_from, self.d_to, self.d_t0, self.d_dur, self.d_step) = (0.0, 0.0, t_end, pause * FS, 0);
                }
                self.mv_acc = 0.0;
                self.mv_thr = (0.8 * x * self.rng.normal() - 0.32 * x * x).exp().clamp(0.25, 3.0);
            }
        }
        self.first = false;
        self.next_t = t_end + (pause * FS) as f64;
        self.bout_t = self.next_t;
        // 手法：完全规律时只用这种工具最常用的那一种
        let mix = s.tool.mix;
        self.kind = if j <= 0.0 {
            (0..3).fold(0, |b, i| if mix[i] > mix[b] { i } else { b })
        } else {
            let u = self.rng.unit() * (mix[0] + mix[1] + mix[2]);
            if u < mix[0] {
                0
            } else if u < mix[0] + mix[1] {
                1
            } else {
                2
            }
        };
        let med = [6.0, 7.0, 7.0][self.kind] * (1.25 - 0.5 * s.rest);
        self.left = (med * (0.5 * j * self.rng.normal()).exp()).round().clamp(2.0, 40.0) as u32;
        self.tempo = (0.18 * j * self.rng.normal()).exp().clamp(0.6, 1.6);
    }

    /// 排一下。
    fn plan_stroke(&mut self, s: &PickSetup, slot: usize) {
        let tl = s.tool;
        let x = s.random;
        let jx = (2.0 * x).min(1.6);
        // 周期、一下占多少、间隔的抖动、比"一下一下"轻多少 dB、每一下带着进出多少、包络顶有多平、蹭得一顿一顿的程度
        let (period, duty, jit, off_db, wig, gamma, m) = match self.kind {
            0 => (1.0 / s.rate, tl.duty, 0.16, 0.0, 0.16, 0.6, 1.0),
            // 连着来回蹭 / 慢慢转：几下叠在一起，不断
            1 => (0.42, 1.8, 0.22, -2.0, 0.07, 1.0, 1.0),
            _ => (0.5, 1.9, 0.22, -4.0, 0.05, 1.0, 0.35),
        };
        self.m_tgt = tl.sweep_m * m;
        // 相邻几下的快慢是连着的（人打拍子的偏差是 1/f 的：Gilden 等 1995、Hennig 等 2011），再加每一下自己的
        self.ar_tempo = 0.8 * self.ar_tempo + 0.6 * self.rng.normal();
        let sj = jit * jx;
        let interval = (period * self.tempo * (sj * (0.6 * self.ar_tempo + 0.8 * self.rng.normal()) - 0.5 * sj * sj).exp()).max(0.06);
        let nominal = period * duty;
        let dur = (interval * duty * (0.12 * jx * self.rng.normal()).exp()).clamp(0.045, 2.5);
        // 轻重：慢慢漂的一部分 + 每一下自己的；进和出差一点；快的那一下更响
        self.ar_lev = tl.lev_rho * self.ar_lev + (1.0 - tl.lev_rho * tl.lev_rho).sqrt() * self.rng.normal();
        let sd = tl.lev_sd * jx;
        let speed = (nominal / dur).log10().clamp(-0.25, 0.25);
        let g = sd * (0.75 * self.ar_lev + 0.66 * self.rng.normal()) - 0.115 * sd * sd + off_db + 1.5 * self.dir * jx.min(1.0) + SPEED_DB * speed;
        let amp = db_to_lin(g.clamp(-24.0, 9.0));
        let other = amp * db_to_lin(1.5 * jx * self.rng.normal());
        let st = Stroke {
            id: self.next_id,
            t0: self.next_t,
            dur: dur * FS,
            amp: [amp, other],
            skew: (0.2 * jx * self.rng.normal()).exp().clamp(0.7, 1.45),
            gamma: (gamma * (0.25 * jx * self.rng.normal()).exp()).clamp(0.5, 1.7),
            fj: (10f32.powf(SPEED_FJ * speed) * (0.08 * jx * self.rng.normal()).exp()).clamp(0.7, 1.45),
            wig: wig * self.dir * (0.4 * jx * self.rng.normal()).exp().clamp(0.4, 2.0),
        };
        self.strokes[slot] = Some(st);
        self.next_id += 1;
        self.next_t += (interval * FS) as f64;
        self.left -= 1;
        self.dir = -self.dir;
    }

    /// 每个控制块：换耳、收掉做完的、进出走一步、把快要开始的那几下排好。`planning` 为假时不再排新的（正在关）。
    fn advance(&mut self, end: f64, s: &PickSetup, planning: bool, n_strokes: &mut u64, n_bouts: &mut u64, n_moves: &mut u64) {
        if let Some((t, ears)) = self.switch {
            if end >= t {
                self.ears = ears;
                self.switch = None;
                self.set_lag();
            }
        }
        for st in self.strokes.iter_mut() {
            if st.map_or(false, |v| end > v.t0 + (v.dur + MAX_LAG) as f64 + CTRL as f64) {
                *st = None;
            }
        }
        if end >= self.d_t0 + self.d_dur as f64 {
            self.next_depth(s, self.d_t0 + self.d_dur as f64);
        }
        // 来回蹭：快慢慢慢漂，「频率」调快时也跟着快一点；每一趟有自己的轻重（相邻两趟有相关）
        let jx = (2.0 * s.random).min(1.6);
        ou_step(&mut self.sw_ou, (-CTRL_DT / SWEEP_TAU).exp(), self.rng.normal());
        self.sw_hz = s.tool.sweep_hz * (s.rate / 1.5).powf(0.25) * (SWEEP_SIGMA * jx * self.sw_ou).exp() * self.sw_fast;
        self.phi += (self.sw_hz * CTRL_DT) as f64;
        self.m_cur += 0.02 * (self.m_tgt - self.m_cur);
        self.sw_gamma = s.tool.sweep_gamma;
        if self.phi.floor() as i64 > self.sw_k {
            self.sw_k = self.phi.floor() as i64;
            // 每一趟自己的长短（没有固定的拍子）和深浅
            let cv = s.tool.sweep_cv * jx;
            self.sw_fast = (cv * self.rng.normal() + 0.5 * cv * cv).exp().clamp(0.3, 2.5);
            self.sw_m = [(1.0 + 0.35 * jx * self.rng.normal()).clamp(0.2, 1.3), self.sw_m[0]];
            let sd = s.tool.lobe_sd * jx;
            // 两只手的轻重大体一样（一起使劲），另一只手再有一点自己的出入
            self.sw_ar = 0.4 * self.sw_ar + 0.917 * self.rng.normal();
            let g = (sd * self.sw_ar - 0.115 * sd * sd).clamp(-24.0, 9.0);
            self.sw_g[0] = [db_to_lin(g), self.sw_g[0][0]];
            self.sw_g[1] = [db_to_lin(g + 0.25 * sd * self.rng.normal()), self.sw_g[1][0]];
        }
        while planning && self.next_t <= end + PLAN_AHEAD {
            let Some(slot) = self.strokes.iter().position(|v| v.is_none()) else { break };
            if self.left == 0 {
                self.new_bout(s, n_moves);
                *n_bouts += 1;
                if self.next_t > end + PLAN_AHEAD {
                    break;
                }
            }
            self.plan_stroke(s, slot);
            *n_strokes += 1;
        }
    }

    /// 耳朵 `e` 在时刻 `t`（样本）的手法。
    fn touch(&self, t: f64, e: usize, depth: f32) -> Touch {
        if !self.ears[e] {
            return Touch::default();
        }
        let t = t - self.lag[e] as f64;
        let who = (e != self.lead) as usize;
        let (mut p, mut wig, mut last) = (0f32, 0f32, f64::MIN);
        let mut out = Touch { fj: 1.0, ..Touch::default() };
        for st in self.strokes.iter().flatten() {
            let tau = ((t - st.t0) / st.dur as f64) as f32;
            if tau <= 0.0 || tau >= 1.0 {
                continue;
            }
            let a = st.amp[who] * bell(tau, st.skew, st.gamma);
            p += a * a;
            wig += st.wig * (PI * tau).sin().powi(2);
            if st.t0 > last {
                (last, out.id, out.fj) = (st.t0, st.id, st.fj);
            }
        }
        // 来回蹭：这一趟的包络和轻重（晚的那只手还在上一趟时用上一趟的）
        let phi = self.phi - (self.sw_hz * self.lag[e] / FS) as f64;
        let prev = ((phi.floor() as i64) < self.sw_k) as usize;
        let g = self.sw_g[who][prev];
        let w = (PI * phi.rem_euclid(1.0) as f32).sin().powi(2).powf(self.sw_gamma);
        let m = (self.m_cur * self.sw_m[prev]).clamp(0.0, 1.0);
        out.drive = p.sqrt() * ((1.0 - m) + m * w) * g.powf(m);
        out.depth = (self.depth_at(t) + wig).clamp(0.0, 1.0) * depth;
        out
    }
}

// ---------------------------------------------------------------- 一只耳朵里的声音

struct Ear {
    rng: Rng,
    rub: [Biquad; N_RUB],
    air: [Biquad; N_AIR],
    /// 颗粒自己的高通（没有时直通）。
    click_f: Biquad,
    comb: CanalComb,
    lf_res: Biquad,
    lf_hp: Biquad,
    lf_lp: [Biquad; 2],
    pink: [f32; 3],
    cross: [Biquad; 2],
    /// 响的时候闷、轻的时候亮的那个高搁架，和它自己慢慢漂的那一部分。
    tilt: Biquad,
    ou_tilt: f32,
    ou_color: f32,
    /// 这一下的频率倍数（低端的转折频率每个控制块再乘上慢慢漂的那一部分）。
    fj: f32,
    /// 起伏：摩擦声的三个时间尺度、高频、低频。
    ou: [f32; 3],
    ou_air: f32,
    ou_lf: f32,
    /// 低频跟的那条包络（摩擦声幅度的 LF_EXP 次方，平滑过）。
    lf_env: f32,
    /// 这个控制块开头 / 结尾的幅度：摩擦声、高频、低频；梳状滤波器的时延。
    rub_a: [f32; 2],
    air_a: [f32; 2],
    lf_a: [f32; 2],
    comb_d: [f32; 2],
    /// 颗粒：累计到 `click_next` 就出一个。
    click_rate: f32,
    click_live: bool,
    click_acc: f32,
    click_next: f32,
    stroke: u64,
    /// 多久没有出声了（样本）。
    quiet: usize,
}

impl Ear {
    fn new(s: &PickSetup, seed: u64, e: usize) -> Self {
        let mut rng = Rng::new(seed ^ (0x0050_4943_4B45_4130 + e as u64));
        let click_next = -rng.unit().max(1e-7).ln();
        let d = CanalComb::delay(CANAL_L0);
        Ear {
            rng,
            rub: rub_sections(&s.tool.rub, s.oct, 1.0),
            air: air_sections(&s.tool.air),
            click_f: click_filter(s.tool),
            comb: CanalComb::new(),
            lf_res: s.lf_res,
            lf_hp: Biquad::highpass(LF_HP, BUTTER_Q),
            lf_lp: [Biquad::lowpass(s.tool.lf_lp, 0.6); 2],
            pink: [0.0; 3],
            cross: [Biquad::bandpass(CROSS_FC, CROSS_Q); 2],
            tilt: Biquad::default(),
            ou_tilt: 0.0,
            ou_color: 0.0,
            fj: 1.0,
            ou: [0.0; 3],
            ou_air: 0.0,
            ou_lf: 0.0,
            lf_env: 0.0,
            rub_a: [0.0; 2],
            air_a: [0.0; 2],
            lf_a: [0.0; 2],
            comb_d: [d; 2],
            click_rate: 0.0,
            click_live: false,
            click_acc: 0.0,
            click_next,
            stroke: 0,
            quiet: QUIET_AFTER,
        }
    }

    /// 换了设置：高频、低频那两路马上换（保留状态），摩擦声那一路等下一下开始时换。
    fn retune(&mut self, s: &PickSetup) {
        for (a, b) in self.air.iter_mut().zip(air_sections(&s.tool.air).iter()) {
            a.retune(b);
        }
        self.click_f.retune(&click_filter(s.tool));
        self.lf_res.retune(&s.lf_res);
        for b in self.lf_lp.iter_mut() {
            b.retune(&Biquad::lowpass(s.tool.lf_lp, 0.6));
        }
        self.stroke = 0;
    }

    #[inline]
    fn live(&self) -> bool {
        self.rub_a[0] != 0.0 || self.rub_a[1] != 0.0 || self.air_a[0] != 0.0 || self.air_a[1] != 0.0 || self.lf_a[0] != 0.0 || self.lf_a[1] != 0.0
    }

    /// 一趟里接触越紧、移动越快，单位时间内扫过的细小凸起越多。掉头时自然稀疏。
    fn grain_rate(drive: f32, speed: f32) -> f32 {
        let load = drive / (drive + D_REF);
        (0.15 + 1.7 * load) * speed
    }

    /// 施力和收手走同一个压力模型，避免刚离开耳道时突然跳过起伏和软限幅。
    fn pressure(&self, s: &PickSetup, gain: f32, cap: f32) -> f32 {
        let Some(lf) = s.lf_gain else { return 0.0 };
        let a = lf * self.lf_env * (LF_SIGMA * self.ou_lf - LF_SIGMA * LF_SIGMA).exp();
        a / (1.0 + (gain * a * s.lf_rms / cap).powi(2)).sqrt()
    }

    /// 生成这一块里的 `near.len()` 个样本：被掏的这只耳朵加到 `near`，另一只耳朵听到的那一点加到 `far`。
    fn render(&mut self, s: &PickSetup, phase: usize, near: &mut [f32], far: &mut [f32], n_clicks: &mut u64) {
        if self.quiet >= QUIET_AFTER {
            return;
        }
        let lf_on = s.lf_gain.is_some();
        let cross = s.cross_gain;
        for k in 0..near.len() {
            let w = (phase + k + 1) as f32 / CTRL as f32;
            let mut v = (self.rng.unit() - 0.5) * SQRT_12;
            for b in self.rub.iter_mut() {
                v = b.process(v);
            }
            let rub = self.tilt.process(v) * (self.rub_a[0] + (self.rub_a[1] - self.rub_a[0]) * w);
            // 高频：一层"嘶"加上颗粒
            let mut e = s.hiss * (self.rng.unit() - 0.5) * SQRT_12;
            let mut click = 0f32;
            if self.click_rate > 0.0 {
                self.click_acc += self.click_rate;
                if self.click_acc >= self.click_next {
                    self.click_acc -= self.click_next;
                    self.click_next = -self.rng.unit().max(1e-7).ln();
                    let a = s.click_amin * self.rng.unit().max(1e-9).powf(-s.click_ik).min(s.tool.click_cap);
                    click = if self.rng.unit() < 0.5 { a } else { -a };
                    *n_clicks += 1;
                }
            }
            if self.click_live || click != 0.0 {
                let y = self.click_f.process(click);
                self.click_live = click != 0.0 || y.abs() > 1e-9;
                e += y;
            }
            for b in self.air.iter_mut() {
                e = b.process(e);
            }
            let air = e * (self.air_a[0] + (self.air_a[1] - self.air_a[0]) * w);
            let d = self.comb_d[0] + (self.comb_d[1] - self.comb_d[0]) * w;
            let mut y = self.comb.process(rub + air, s.canal_g, d);
            if lf_on {
                // 噪声先乘上包络再进共振器：一下刮完，闷响自己衰减下去
                let x = (self.rng.unit() - 0.5) * SQRT_12 * (self.lf_a[0] + (self.lf_a[1] - self.lf_a[0]) * w);
                let mut pink = PINK_D * x;
                for (st, (p, g)) in self.pink.iter_mut().zip(PINK_P.iter().zip(PINK_G)) {
                    *st = p * *st + g * x;
                    pink += *st;
                }
                let v = self.lf_hp.process(s.lf_mix[0] * self.lf_res.process(x) + s.lf_mix[1] * pink);
                let v = self.lf_lp[0].process(v);
                y += self.lf_lp[1].process(v);
            }
            near[k] += y;
            if cross > 0.0 {
                let v = self.cross[0].process(rub);
                far[k] += cross * self.cross[1].process(v);
            }
        }
        if self.live() {
            self.quiet = 0;
        } else {
            self.quiet += near.len();
        }
    }
}

// ---------------------------------------------------------------- 发生器

/// 自动掏耳发生器。[`EarPick::render_add`] 把加了增益的掏耳声（两耳）加到给的缓冲上。
pub struct EarPick {
    /// 现在用的那一份设置：不轮换时就是 `root`，轮换时是它备好的几份之一。
    s: Arc<PickSetup>,
    /// 用户设的那一份（带着轮换用的几份）。
    root: Arc<PickSetup>,
    rot: Rotor,
    off: bool,
    dirty: bool,
    pos: u64,
    hand: Hand,
    ears: [Ear; 2],
    /// 起伏用的随机数（和手法、噪声各用各的：调一个滑块不会打乱别的）。
    rng_m: Rng,
    rough_c: [f32; 3],
    air_c: f32,
    lf_c: f32,
    lf_env_c: f32,
    lf_rel_c: f32,
    tilt_c: f32,
    color_c: f32,
    /// 两只手共有的那一部分慢起伏（一起使劲、一起松）：双耳同时的时候两边的轻重大体同步。
    ou_both: f32,
    bl: [f32; CTRL],
    br: [f32; CTRL],
    pb: Option<[Fir; 2]>,
    pb_src: Option<Arc<Vec<f32>>>,
    gain: f32,
    gain_t: f32,
    off_from: f32,
    /// 统计：排了多少下、多少轮、换了几次耳朵、出了多少个颗粒。
    pub n_strokes: u64,
    pub n_bouts: u64,
    pub n_moves: u64,
    pub n_clicks: u64,
}

impl EarPick {
    pub fn new(s: Arc<PickSetup>, seed: u64, playback: Option<&Arc<Vec<f32>>>) -> Self {
        let mut p = EarPick {
            off: false,
            dirty: false,
            pos: 0,
            hand: Hand::new(&s, seed),
            ears: [Ear::new(&s, seed, 0), Ear::new(&s, seed, 1)],
            rng_m: Rng::new(seed ^ 0x0050_4943_4B4D_4F44),
            rough_c: ROUGH_TAU.map(ou_coef),
            air_c: ou_coef(AIR_TAU),
            lf_c: ou_coef(LF_TAU),
            lf_env_c: ou_coef(LF_ENV_TAU),
            lf_rel_c: ou_coef(0.02),
            tilt_c: ou_coef(TILT_TAU),
            color_c: ou_coef(COLOR_TAU),
            ou_both: 0.0,
            bl: [0.0; CTRL],
            br: [0.0; CTRL],
            pb: None,
            pb_src: None,
            gain: 0.0,
            gain_t: 0.0,
            off_from: 0.0,
            n_strokes: 0,
            n_bouts: 0,
            n_moves: 0,
            n_clicks: 0,
            // 和呼吸音不是同一串随机数：两边都开着轮换时各换各的，不会同时换
            rot: Rotor::new(seed ^ 0x0050_4943_4B52_4F54, s.rotate_s),
            root: s.clone(),
            s,
        };
        p.set_playback(playback);
        p
    }

    /// 换一份设置（音频线程里调用，不分配内存）：手法、工具从下一下起按新的来，音量慢慢跟过去。
    /// 轮换着的时候：换了工具就回到用户自己设的那一份重新开始（马上听到选的那件），只动了滑块就留在当前这一份上。
    pub fn set_setup(&mut self, s: Arc<PickSetup>) {
        self.off = false;
        self.dirty = true;
        if Arc::ptr_eq(&self.root, &s) {
            return;
        }
        let now = self.pos as f64;
        if s.kind == self.root.kind {
            self.rot.keep(now, s.rotate_s, s.pool.len());
        } else {
            self.rot.restart(now, s.rotate_s);
        }
        self.s = s.variant(self.rot.idx()).clone();
        self.root = s;
    }

    /// 现在用的是哪件工具（轮换时会变）。
    pub fn tool(&self) -> PickTool {
        self.s.kind
    }

    /// 轮换了几次。
    pub fn n_rotations(&self) -> u64 {
        self.rot.count
    }

    /// 其中换了工具的有几次（其余的只换了手法）。
    pub fn n_tool_changes(&self) -> u64 {
        self.rot.kinds
    }

    /// 轮换：换成另一份设置。只换手法（工具不变）时工具留在耳朵里，多半不停，接着掏下一轮；换工具时先整个拿出来，
    /// 停一下（放下这一件、拿起另一件；有时很快，偶尔找半天），再从耳道口慢慢伸进去。
    fn rotate(&mut self, now: f64) {
        let root = self.root.clone();
        let step = self.rot.next(now, root.pool.len(), |i| root.variant(i).kind.index());
        self.s = root.variant(step.idx).clone();
        self.dirty = true;
        let pause = self.rot.pause(step.gap, 1.8, 4.0);
        let h = &mut self.hand;
        h.next_t = h.next_t.max(now + (pause * FS) as f64);
        if !step.same {
            (h.d_from, h.d_to, h.d_t0, h.d_dur, h.d_step) = (0.0, 0.0, now, (h.next_t - now) as f32, 0);
        }
    }

    /// 回放补偿 FIR（与人声相同）。
    pub fn set_playback(&mut self, pb: Option<&Arc<Vec<f32>>>) {
        let same = match (&self.pb_src, pb) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        if !same {
            self.pb = pb.map(|h| [Fir::new(h), Fir::new(h)]);
            self.pb_src = pb.cloned();
        }
    }

    /// 关掉：约 0.12 秒的时间常数淡出，淡完之后 [`EarPick::silent`] 为真，调用方可以丢掉它。
    pub fn set_off(&mut self) {
        if !self.off {
            self.off = true;
            self.off_from = self.gain.max(1e-12);
        }
    }

    pub fn silent(&self) -> bool {
        self.off && self.gain <= self.off_from * 1e-4
    }

    /// 文件转换用：增益直接取目标值（不从 0 淡入；开头和结尾的淡入淡出由调用方做）。
    pub fn prime_gain(&mut self, ref_lufs: f32) {
        self.gain = self.target_gain(ref_lufs);
        self.gain_t = self.gain;
    }

    fn target_gain(&self, ref_lufs: f32) -> f32 {
        if self.off {
            return 0.0;
        }
        (10f32.powf((ref_lufs + self.s.level_db + 0.691) / 10.0) / self.s.p_unit).sqrt()
    }

    /// 现在在掏哪只耳朵：[左, 右]。
    pub fn ears(&self) -> [bool; 2] {
        self.hand.ears
    }

    /// 每 64 个样本：手往前走一步，算两只耳朵这一块结尾的幅度和耳道共鸣的位置。
    fn control(&mut self, ref_lufs: f32) {
        let end = self.pos as f64 + CTRL as f64;
        self.gain_t = self.target_gain(ref_lufs);
        // 该轮换了：这一轮掏完就不再排新的，等最后一下收完再换
        let mut hold = !self.off && self.hand.left == 0 && self.rot.due(end) && !self.root.pool.is_empty();
        if hold && self.hand.strokes.iter().all(|v| v.is_none()) {
            self.rotate(end);
            hold = false;
        }
        let s = self.s.clone();
        if self.dirty {
            self.dirty = false;
            for e in self.ears.iter_mut() {
                e.retune(&s);
            }
        }
        self.hand.advance(end, &s, !self.off && !hold, &mut self.n_strokes, &mut self.n_bouts, &mut self.n_moves);
        let tl = s.tool;
        let cap = db_to_lin(ref_lufs + LF_CAP_DB);
        // 关停和调低音量时，实际增益在淡出过程里仍大于目标值。
        let peak_gain = self.gain.max(self.gain_t);
        ou_step(&mut self.ou_both, self.rough_c[0], self.rng_m.normal());
        for (e, ear) in self.ears.iter_mut().enumerate() {
            (ear.rub_a[0], ear.air_a[0], ear.lf_a[0], ear.comb_d[0]) = (ear.rub_a[1], ear.air_a[1], ear.lf_a[1], ear.comb_d[1]);
            for (k, o) in ear.ou.iter_mut().enumerate() {
                ou_step(o, self.rough_c[k], self.rng_m.normal());
            }
            ou_step(&mut ear.ou_air, self.air_c, self.rng_m.normal());
            ou_step(&mut ear.ou_lf, self.lf_c, self.rng_m.normal());
            ou_step(&mut ear.ou_tilt, self.tilt_c, self.rng_m.normal());
            ou_step(&mut ear.ou_color, self.color_c, self.rng_m.normal());
            let t = self.hand.touch(end, e, s.depth);
            if t.drive <= 1e-4 {
                (ear.rub_a[1], ear.air_a[1]) = (0.0, 0.0);
                ear.click_rate = 0.0;
                // 手一停，低频的包络很快落下去：剩下的是共振器自己的余振（实录里挖耳勺刮完还响 0.1–0.2 秒）
                ear.lf_env *= self.lf_rel_c;
                if ear.lf_env < 1e-4 {
                    ear.lf_env = 0.0;
                }
                ear.lf_a[1] = ear.pressure(&s, peak_gain, cap);
                continue;
            }
            if t.id != ear.stroke {
                ear.stroke = t.id;
                ear.fj = t.fj;
                for (a, b) in ear.rub.iter_mut().zip(rub_sections(&tl.rub, s.oct, t.fj).iter()) {
                    a.retune(b);
                }
            }
            // 低端的转折频率慢慢地漂
            let color = (COLOR_SIGMA * (2.0 * s.random).min(1.6) * ear.ou_color).clamp(-COLOR_MAX, COLOR_MAX);
            ear.rub[4].retune(&Biquad::lowpass((tl.rub.lp[0].0 * ear.fj * 2f32.powf(color)).clamp(80.0, 8000.0), tl.rub.lp[0].1));
            let (mut g, mut var) = (0f32, 0f32);
            for k in 0..3 {
                // 最慢的那一层大半是两只手共有的
                let o = if k == 0 { 0.8 * self.ou_both + 0.6 * ear.ou[0] } else { ear.ou[k] };
                g += tl.rough[k] * o;
                var += tl.rough[k] * tl.rough[k];
            }
            // 手上的劲有个上限
            let d = t.drive * (g - var).exp();
            let d = d / (1.0 + (d / D_SAT).powi(2)).sqrt();
            let was_silent = !ear.live();
            // 响的时候闷、轻的时候亮，再加一点慢慢漂的出入
            let tilt = (-TILT_PER_DB * 20.0 * (d / D_REF).max(1e-3).log10() + TILT_SIGMA * (2.0 * s.random).min(1.6) * ear.ou_tilt).clamp(-TILT_MAX, TILT_MAX);
            ear.tilt.retune(&shelf(TILT_FC, tilt, true));
            ear.rub_a[1] = s.rub_gain * d;
            // 高频只跟着摩擦声的 air_exp 次方走；一般力度（D_REF）下两路的比例就是实录的中位谱
            ear.air_a[1] = s.air_gain * D_REF * (d / D_REF).powf(tl.air_exp) * (AIR_SIGMA * ear.ou_air - AIR_SIGMA * AIR_SIGMA).exp();
            ear.click_rate = s.click_p * Ear::grain_rate(d, t.fj);
            // 低端转折频率上移时，接触更紧，耳道内的压力也跟着增大。
            let pressure = (d / D_REF).powf(LF_EXP) * 2f32.powf(color);
            ear.lf_env = self.lf_env_c * ear.lf_env + (1.0 - self.lf_env_c) * pressure;
            ear.lf_a[1] = ear.pressure(&s, peak_gain, cap);
            ear.comb_d[1] = CanalComb::delay(canal_len(t.depth));
            if was_silent {
                ear.comb_d[0] = ear.comb_d[1];
            }
            ear.quiet = 0;
        }
    }

    /// 生成 `out_l.len()` 个样本的掏耳声，**加到** `out_l` / `out_r` 上。`ref_lufs`：人声的目标响度
    /// （摩擦声比它低"音量"那么多 dB）。结果与每次给多长无关（内部按绝对时间每 64 个样本安排一次）。
    pub fn render_add(&mut self, ref_lufs: f32, out_l: &mut [f32], out_r: &mut [f32]) {
        let n = out_l.len().min(out_r.len());
        let kg = 1.0 - (-1.0 / (if self.off { 0.12 } else { 0.25 } * FS)).exp();
        let mut i = 0;
        while i < n {
            let phase = (self.pos % CTRL as u64) as usize;
            if phase == 0 {
                self.control(ref_lufs);
            }
            let m = (n - i).min(CTRL - phase);
            let EarPick { ears, bl, br, s, n_clicks, .. } = self;
            let s: &PickSetup = s;
            bl[..m].fill(0.0);
            br[..m].fill(0.0);
            let [left, right] = ears;
            left.render(s, phase, &mut bl[..m], &mut br[..m], n_clicks);
            right.render(s, phase, &mut br[..m], &mut bl[..m], n_clicks);
            for k in 0..m {
                let (mut l, mut r) = (self.bl[k], self.br[k]);
                if let Some(pb) = &mut self.pb {
                    l = pb[0].process(l);
                    r = pb[1].process(r);
                }
                self.gain += kg * (self.gain_t - self.gain);
                out_l[i + k] += self.gain * l;
                out_r[i + k] += self.gain * r;
            }
            self.pos += m as u64;
            i += m;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::dsp::breath::tests::band_db;
    use crate::dsp::testsig::lufs;

    /// 只生成掏耳声（每次 `chunk` 个样本），人声的目标响度按 −16 LUFS，增益直接到位。
    pub fn render(p: &Params, secs: f32, chunk: usize) -> (Vec<f32>, Vec<f32>, EarPick) {
        let s = Arc::new(PickSetup::new(p, None).expect("自动掏耳没打开"));
        let mut k = EarPick::new(s, p.seed, None);
        k.prime_gain(-16.0);
        let n = (secs * FS) as usize;
        let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
        let mut i = 0;
        while i < n {
            let m = chunk.min(n - i);
            k.render_add(-16.0, &mut l[i..i + m], &mut r[i..i + m]);
            i += m;
        }
        (l, r, k)
    }

    fn swab() -> Params {
        Params::default().pick_swab()
    }

    /// 只在右耳、不换边。
    fn right(p: Params) -> Params {
        Params { pick_side: 100.0, ..p }
    }

    #[test]
    fn off_by_default_and_presets_turn_it_on() {
        assert!(PickSetup::new(&Params::default(), None).is_none());
        assert!(describe(&Params::default(), false).is_empty());
        for p in [swab(), Params::default().pick_scoop(), Params::default().pick_finger(), Params::default().pick_puff()] {
            assert!(PickSetup::new(&p, None).is_some());
            assert!(describe(&p, false).starts_with("自动掏耳：") && describe(&p, true).starts_with("Ear cleaning:"));
        }
        assert!(PickSetup::new(&Params { pick_level: 0.0, ..swab() }, None).is_none());
        assert_eq!(PickTool::ALL.map(|t| tool_name(t, false)), ["棉签", "挖耳勺", "手指", "绒毛棒", "毛刷"]);
    }

    #[test]
    fn output_does_not_depend_on_the_chunk_size_and_follows_the_seed() {
        let p = Params { pick_move: 6.0, pick_both: 30.0, ..swab() };
        let (l0, r0, k0) = render(&p, 12.0, 64);
        assert!(l0.iter().chain(&r0).any(|v| v.abs() > 1e-4), "应当有声音");
        assert!(k0.n_strokes > 5 && k0.n_clicks > 50);
        for chunk in [1000, 37, 4096] {
            let (l, r, k) = render(&p, 12.0, chunk);
            assert!(l == l0 && r == r0 && k.n_clicks == k0.n_clicks, "每次给 {chunk} 个样本时结果变了");
        }
        let (l1, r1, _) = render(&Params { seed: 2, ..p.clone() }, 12.0, 64);
        assert!(l1 != l0 || r1 != r0, "换了种子应当是另一套手法");
        assert!(l0.iter().chain(&r0).all(|v| v.is_finite()));
    }

    /// 摩擦声的响度 = 人声的目标响度 + 音量（dB），每种工具都一样（耳内低频在它之上，这里关掉）。
    #[test]
    fn friction_loudness_follows_the_volume_slider() {
        for t in PickTool::ALL {
            for level in [40.0, 75.0] {
                let p = right(Params { pick_tool: t, pick_lows: 0.0, pick_level: level, ..swab() });
                let (l, r, _) = render(&p, 240.0, 4096);
                let (got, want) = (lufs(&l, &r), -16.0 + p.pick_db().unwrap());
                assert!((got - want).abs() < 2.5, "{t:?} 音量 {level}：{got:.1} LUFS，应约为 {want:.1}");
            }
        }
        // 明暗、深浅、颗粒、频率怎么调，响度大致不变
        for q in [Params { pick_tone: 90.0, ..swab() }, Params { pick_tone: 10.0, ..swab() }, Params { pick_depth: 0.0, ..swab() }, Params { pick_grain: 100.0, ..swab() }, Params { pick_rate: 200.0, pick_rest: 0.0, ..swab() }] {
            let p = right(Params { pick_lows: 0.0, pick_level: 50.0, ..q });
            let (l, r, _) = render(&p, 240.0, 4096);
            let d = lufs(&l, &r) - (-16.0 + p.pick_db().unwrap());
            assert!(d.abs() < 4.5, "明暗 {} 深浅 {} 颗粒 {} 频率 {}：偏 {d:.1} dB", p.pick_tone, p.pick_depth, p.pick_grain, p.pick_rate);
        }
    }

    #[test]
    fn grain_rate_follows_contact_and_pressure_is_limited_on_release() {
        let reference = Ear::grain_rate(D_REF, 1.0);
        assert!((reference - 1.0).abs() < 1e-5);
        assert!(Ear::grain_rate(0.01, 1.0) < 0.5 * reference);
        assert!(Ear::grain_rate(D_REF, 1.3) > reference);
        let p = Params { pick_lows: 100.0, pick_level: 100.0, ..Params::default().pick_scoop() };
        let s = Arc::new(PickSetup::new(&p, None).unwrap());
        let mut k = EarPick::new(s.clone(), 1, None);
        k.prime_gain(-16.0);
        k.set_off(); // 不排新的手势，模拟很重的一下之后工具刚离开耳道。
        k.ears[0].lf_env = 5.0;
        let cap = db_to_lin(-16.0 + LF_CAP_DB);
        for _ in 0..40 {
            k.control(-16.0);
            let rms = k.ears[0].lf_a[1] * s.lf_rms * k.gain;
            assert!(rms > 0.0 && rms <= 1.001 * cap, "收手时的低频振幅 {rms}，上限 {cap}");
        }
    }

    #[test]
    fn stays_in_one_ear_changes_sides_and_can_do_both_at_once() {
        // 只在右耳 / 只在左耳：另一只耳朵完全没有声音（棉签），不换边
        for side in [100.0f32, -100.0] {
            let p = Params { pick_side: side, pick_move: 6.0, pick_both: 50.0, ..swab() };
            let (l, r, k) = render(&p, 60.0, 4096);
            let (near, far) = if side > 0.0 { (&r, &l) } else { (&l, &r) };
            assert!(band_db(near, 300.0, 6000.0) > -60.0);
            assert!(far.iter().all(|&v| v == 0.0), "左右 {side}：另一只耳朵应当没有声音");
            assert_eq!(k.n_moves, 0);
            assert_eq!(k.ears(), [side < 0.0, side > 0.0]);
        }
        // 挖耳勺：另一只耳朵有一点穿过头壳传过去的声音，比近耳低 30 dB 上下
        let (l, r, _) = render(&right(Params::default().pick_scoop()), 60.0, 4096);
        let d = band_db(&l, 300.0, 6000.0) - band_db(&r, 300.0, 6000.0);
        assert!((-45.0..-25.0).contains(&d), "挖耳勺：另一只耳朵比近耳低 {:.1} dB", -d);
        // 两边一样、每分钟换 4 次：四分钟里换了十来次，两只耳朵都轮到
        let p = Params { pick_move: 4.0, ..swab() };
        let (l, r, k) = render(&p, 240.0, 4096);
        assert!((8..=26).contains(&k.n_moves), "换耳 {} 次", k.n_moves);
        let d = band_db(&r, 300.0, 6000.0) - band_db(&l, 300.0, 6000.0);
        assert!(d.abs() < 8.0, "两只耳朵的摩擦声差 {d:.1} dB");
        // 一次只掏一只。棉签远耳只收到很轻的传声，任何有明显接触声的 50 ms 窗两耳都应有明显级差。
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        for (a, b) in l.chunks(2400).zip(r.chunks(2400)) {
            let (a, b) = (rms(a), rms(b));
            assert!(a.min(b) < 1e-5 || a.min(b) < 0.02 * a.max(b));
        }
        let (l, r, _) = render(&Params { pick_move: 0.0, ..swab() }, 30.0, 4096);
        let ild = (band_db(&l, 300.0, 2000.0) - band_db(&r, 300.0, 2000.0)).abs();
        assert!((45.0..65.0).contains(&ild), "棉签两耳中频差 {ild:.1} dB");
        // 不换
        let (_, _, k) = render(&Params { pick_move: 0.0, ..swab() }, 240.0, 4096);
        assert_eq!(k.n_moves, 0);
        // 偏向右边：右耳待得久
        let (l, r, _) = render(&Params { pick_move: 4.0, pick_side: 60.0, ..swab() }, 400.0, 4096);
        let d = band_db(&r, 300.0, 6000.0) - band_db(&l, 300.0, 6000.0);
        assert!(d > 2.0, "偏向右边时右耳只比左耳高 {d:.1} dB");
        // 双耳同时：两只耳朵一样响、节奏一样（包络相关），但不是同一个声音（波形不相关——不然就跑到脑袋中间去了）
        let p = Params { pick_both: 100.0, pick_move: 0.0, ..swab() };
        let (l, r, k) = render(&p, 60.0, 4096);
        assert_eq!(k.ears(), [true, true]);
        let d = band_db(&r, 300.0, 6000.0) - band_db(&l, 300.0, 6000.0);
        assert!(d.abs() < 3.0, "双耳同时：两只耳朵差 {d:.1} dB");
        let corr = |a: &[f32], b: &[f32]| {
            let (ma, mb) = (a.iter().sum::<f32>() / a.len() as f32, b.iter().sum::<f32>() / b.len() as f32);
            let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
            for (x, y) in a.iter().zip(b) {
                let (x, y) = ((x - ma) as f64, (y - mb) as f64);
                ab += x * y;
                aa += x * x;
                bb += y * y;
            }
            ab / (aa * bb).sqrt().max(1e-30)
        };
        assert!(corr(&l, &r).abs() < 0.05, "两耳波形的相关 {:.3}", corr(&l, &r));
        let env = |x: &[f32]| x.chunks(2400).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).collect::<Vec<f32>>();
        assert!(corr(&env(&l), &env(&r)) > 0.3, "两耳包络的相关 {:.2}", corr(&env(&l), &env(&r)));
    }

    /// 工具之间确实不一样；耳内低频、颗粒、明暗、深浅各管各的。
    #[test]
    fn tools_and_sliders_change_the_sound() {
        // 音量调低：离"耳内低频太强时收住"的上限远
        let base = |t: PickTool| right(Params { pick_tool: t, pick_level: 30.0, pick_random: 30.0, ..swab() });
        let m = |p: &Params| {
            let (_, r, k) = render(p, 120.0, 4096);
            (band_db(&r, 20.0, 160.0) - band_db(&r, 300.0, 2000.0), band_db(&r, 4000.0, 12000.0) - band_db(&r, 300.0, 2000.0), k.n_clicks)
        };
        let (swab_lf, swab_hf, swab_n) = m(&base(PickTool::Swab));
        let (scoop_lf, _, scoop_n) = m(&base(PickTool::Scoop));
        let (_, finger_hf, _) = m(&base(PickTool::Finger));
        let (_, puff_hf, puff_n) = m(&base(PickTool::Puff));
        let (_, brush_hf, _) = m(&base(PickTool::Brush));
        assert!(swab_lf > 3.0 && scoop_lf - swab_lf > 8.0, "耳内低频比摩擦声高：棉签 {swab_lf:.1} dB，挖耳勺 {scoop_lf:.1} dB");
        assert!(finger_hf < swab_hf - 8.0 && brush_hf > swab_hf + 3.0 && brush_hf > puff_hf, "高频：手指 {finger_hf:.1}，棉签 {swab_hf:.1}，绒毛棒 {puff_hf:.1}，毛刷 {brush_hf:.1} dB");
        assert!(scoop_n > swab_n && puff_n * 2 < swab_n, "颗粒：挖耳勺 {scoop_n}，棉签 {swab_n}，绒毛棒 {puff_n}");
        // 耳内低频：0 = 没有，往上每格 0.3 dB
        let (lf0, hf0, _) = m(&Params { pick_lows: 0.0, ..base(PickTool::Swab) });
        let (lf70, _, _) = m(&Params { pick_lows: 70.0, ..base(PickTool::Swab) });
        assert!(swab_lf - lf0 > 10.0 && (hf0 - swab_hf).abs() < 1.5, "耳内低频关掉后 {lf0:.1} dB（开着 {swab_lf:.1}）");
        assert!((lf70 - swab_lf - 6.0).abs() < 2.5, "耳内低频 50 → 70 多了 {:.1} dB", lf70 - swab_lf);
        // 颗粒：0 = 一个都没有
        let (_, _, n0) = m(&Params { pick_grain: 0.0, ..base(PickTool::Scoop) });
        let (_, _, n100) = m(&Params { pick_grain: 100.0, ..base(PickTool::Scoop) });
        assert!(n0 == 0 && n100 as f32 > 1.8 * scoop_n as f32, "颗粒 0 / 50 / 100：{n0} / {scoop_n} / {n100}");
        // 明暗
        let (_, dark, _) = m(&Params { pick_tone: 0.0, ..base(PickTool::Swab) });
        let (_, bright, _) = m(&Params { pick_tone: 100.0, ..base(PickTool::Swab) });
        assert!(dark < swab_hf - 6.0 && bright > swab_hf + 6.0, "明暗 0 / 50 / 100：{dark:.1} / {swab_hf:.1} / {bright:.1}");
        // 深浅：只在耳道口时共振在 3 kHz，伸到里面时在 8–12 kHz
        let res = |depth: f32| {
            let (_, r, _) = render(&Params { pick_depth: depth, ..base(PickTool::Swab) }, 120.0, 4096);
            band_db(&r, 8000.0, 12000.0) - band_db(&r, 2500.0, 3600.0)
        };
        let (shallow, deep) = (res(0.0), res(100.0));
        assert!(deep - shallow > 4.0, "8–12 kHz 比 2.5–3.6 kHz：只在耳道口 {shallow:.1} dB，伸进去 {deep:.1} dB");
    }

    #[test]
    fn rate_rest_and_regularity() {
        // 完全规律：一直是这种工具最常用的手法；挖耳勺一下一下，每分钟 120 下
        let p = right(Params { pick_rate: 120.0, pick_random: 0.0, pick_rest: 0.0, ..Params::default().pick_scoop() });
        let (_, _, k) = render(&p, 121.0, 4096);
        assert!((205..=245).contains(&k.n_strokes), "两分钟 {} 下", k.n_strokes);
        // 频率加倍，下数也大致加倍
        let per_min = |rate: f32| {
            let (_, _, k) = render(&right(Params { pick_rate: rate, ..Params::default().pick_scoop() }), 600.0, 4096);
            k.n_strokes as f32 / 10.0
        };
        let (slow, fast) = (per_min(60.0), per_min(180.0));
        assert!(fast > 1.5 * slow, "每分钟 {slow:.0} 下 → {fast:.0} 下");
        // 停顿：越大没有声音的时间越多
        let silent = |rest: f32| {
            let (_, r, _) = render(&right(Params { pick_rest: rest, ..swab() }), 600.0, 4096);
            r.chunks(4800).filter(|c| c.iter().all(|v| v.abs() < 1e-5)).count() as f32 / (r.len() / 4800) as f32
        };
        let (s0, s50, s100) = (silent(0.0), silent(50.0), silent(100.0));
        assert!(s0 < 0.08 && s50 > s0 && s50 < 0.3 && s100 > 0.35, "没有声音的时间占 {s0:.2} / {s50:.2} / {s100:.2}");
    }

    #[test]
    fn turning_it_off_fades_out_and_changing_settings_keeps_going() {
        let p = right(swab());
        let mut k = EarPick::new(Arc::new(PickSetup::new(&p, None).unwrap()), 1, None);
        let (mut l, mut r) = (vec![0f32; 4800], vec![0f32; 4800]);
        for _ in 0..60 {
            k.render_add(-16.0, &mut l, &mut r);
        }
        assert!(!k.silent() && k.n_strokes >= 3);
        // 改设置（换工具、换到左耳）：不重来，接着掏；下一轮换到左耳
        let n0 = k.n_strokes;
        k.set_setup(Arc::new(PickSetup::new(&Params { pick_tool: PickTool::Scoop, pick_side: -100.0, pick_rate: 150.0, ..p.clone() }, None).unwrap()));
        for _ in 0..200 {
            k.render_add(-16.0, &mut l, &mut r);
        }
        assert!(k.n_strokes > n0 + 10 && k.ears() == [true, false]);
        k.set_off();
        for _ in 0..20 {
            l.fill(0.0);
            r.fill(0.0);
            k.render_add(-16.0, &mut l, &mut r);
        }
        assert!(k.silent());
        assert!(l.iter().chain(&r).all(|v| v.abs() < 1e-6));
    }

    /// 开着轮换渲染 `secs` 秒（每次 0.1 秒）：返回两耳的样本、每 0.1 秒用的是哪件工具和已经换了几次、发生器。
    fn render_rotating(p: &Params, secs: f32) -> (Vec<f32>, Vec<f32>, Vec<(PickTool, u64)>, EarPick) {
        let mut k = EarPick::new(Arc::new(PickSetup::new(p, None).expect("自动掏耳没打开")), p.seed, None);
        k.prime_gain(-16.0);
        let n = (secs * FS) as usize;
        let (mut l, mut r, mut kinds) = (vec![0f32; n], vec![0f32; n], Vec::new());
        for (cl, cr) in l.chunks_mut(4800).zip(r.chunks_mut(4800)) {
            k.render_add(-16.0, cl, cr);
            kinds.push((k.tool(), k.n_rotations()));
        }
        (l, r, kinds, k)
    }

    #[test]
    fn rotation_moves_between_tools_and_manners_at_irregular_times() {
        let p = Params { pick_rotate: 20.0, ..swab() };
        assert!(describe(&p, false).contains("大约每 20 秒换一次手法或工具，长短不定") && describe(&p, true).contains("about every 20 s"));
        assert!(!describe(&Params { pick_rotate: 0.0, ..p.clone() }, false).contains("换一次手法"));
        let (l, r, kinds, k) = render_rotating(&p, 600.0);
        assert_eq!(kinds[0], (PickTool::Swab, 0));
        // 十分钟、大约 20 秒一换：二十来次，其中一部分只换手法、工具不变
        let (n, nt) = (k.n_rotations(), k.n_tool_changes());
        assert!((14..=36).contains(&n) && nt >= 8 && nt + 2 <= n, "换了 {n} 次，其中换工具 {nt} 次");
        let mut runs: Vec<usize> = Vec::new();
        for w in kinds.windows(2) {
            match runs.last_mut() {
                Some(n) if w[0].1 == w[1].1 => *n += 1,
                _ => runs.push(1),
            }
        }
        let secs: Vec<f32> = runs[..runs.len() - 1].iter().map(|&v| v as f32 * 0.1).collect();
        let (lo, hi) = secs.iter().fold((f32::MAX, 0f32), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(lo >= 3.0 && lo < 14.0 && hi > 35.0 && hi <= 100.0, "各段 {lo:.0}…{hi:.0} 秒");
        // 五件工具大多轮到了，但不是平均分的
        let time = |t: PickTool| kinds.iter().filter(|k| k.0 == t).count();
        let used: Vec<usize> = PickTool::ALL.iter().map(|&t| time(t)).filter(|&v| v > 0).collect();
        assert!(used.len() >= 4 && 2 * used.iter().max().unwrap() > 3 * used.iter().min().unwrap(), "{used:?}");
        assert!(k.n_strokes > 400);
        let lu = lufs(&l, &r);
        assert!((-30.0..-19.0).contains(&lu), "{lu:.1} LUFS");
        // 和呼吸音不是同一串随机数：同一个种子、同样的「轮换」，两边不在同一时刻换
        let q = Params { blow_rotate: 20.0, ..Params::default().blow_pillow() };
        let mut b = crate::dsp::breath::Breath::new(Arc::new(crate::dsp::breath::BreathSetup::new(&q, None).unwrap()), q.seed, None);
        let (mut bl, mut br, mut breaths) = (vec![0f32; 4800], vec![0f32; 4800], Vec::new());
        for _ in 0..6000 {
            b.render_add(-16.0, &mut bl, &mut br);
            breaths.push(b.n_rotations());
        }
        let at = |v: &[u64]| v.windows(2).enumerate().filter(|(_, w)| w[0] != w[1]).map(|(i, _)| i as i64).collect::<Vec<i64>>();
        let (mine, theirs) = (at(&kinds.iter().map(|k| k.1).collect::<Vec<u64>>()), at(&breaths));
        let together = mine.iter().filter(|&&t| theirs.iter().any(|&u| (t - u).abs() <= 20)).count();
        assert!(mine.len() >= 14 && theirs.len() >= 14 && 2 * together < mine.len(), "{together} / {}", mine.len());
        let (_, _, kinds, k) = render_rotating(&Params { pick_rotate: 0.0, ..p.clone() }, 60.0);
        assert!(k.n_rotations() == 0 && kinds.iter().all(|&t| t == (PickTool::Swab, 0)));
    }

    #[test]
    fn rotation_starts_from_your_own_settings_and_is_repeatable() {
        let p = Params { pick_rotate: 120.0, ..swab() };
        let (a, _, _) = render(&p, 20.0, 480);
        let (b, _, _) = render(&Params { pick_rotate: 0.0, ..p.clone() }, 20.0, 480);
        assert!(a == b);
        let fast = Params { pick_rotate: 10.0, ..p.clone() };
        let (a, ar, x) = render(&fast, 60.0, 480);
        let (b, br, _) = render(&fast, 60.0, 7919);
        assert!(x.n_rotations() >= 2 && a == b && ar == br);
        let (c, _, _) = render(&Params { seed: 5, ..fast }, 60.0, 480);
        assert!(a != c);
    }

    #[test]
    fn rotation_changes_between_bouts_and_follows_the_sliders() {
        // 只掏右耳、不带低频（低频的共振器有余振）：换的那一刻没有摩擦声（等这一轮掏完才换）
        let p = Params { pick_rotate: 10.0, pick_lows: 0.0, ..right(swab()) };
        let mut k = EarPick::new(Arc::new(PickSetup::new(&p, None).unwrap()), 3, None);
        k.prime_gain(-16.0);
        let (mut l, mut r) = (vec![0f32; 480], vec![0f32; 480]);
        let mut gaps: Vec<(bool, f32)> = Vec::new();
        let mut since: Option<(bool, usize)> = None;
        for i in 0..30000 {
            let (n0, t0) = (k.n_rotations(), k.n_tool_changes());
            l.fill(0.0);
            r.fill(0.0);
            k.render_add(-16.0, &mut l, &mut r);
            let silent = l.iter().chain(&r).all(|v| v.abs() < 1e-5);
            if k.n_rotations() != n0 {
                assert!(silent, "第 {i} 块换的时候还有声音");
                since = Some((k.n_tool_changes() != t0, i));
            } else if let (Some((tool, at)), false) = (since, silent) {
                gaps.push((tool, (i - at) as f32 * 0.01));
                since = None;
            }
        }
        // 换工具：拿出来、放下、拿起另一件，总要停一下，有快有慢（0.6…8 秒，再加一轮之间本来的停顿）；
        // 只换手法：工具留在耳朵里，多半接着掏
        let of = |tool: bool| gaps.iter().filter(|g| g.0 == tool).map(|g| g.1).collect::<Vec<f32>>();
        let (new, kept) = (of(true), of(false));
        let (lo, hi) = new.iter().fold((f32::MAX, 0f32), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(new.len() >= 10 && kept.len() >= 3, "{} {}", new.len(), kept.len());
        assert!(lo >= 0.6 && lo < 2.0 && hi > 4.5 && hi < 14.0, "换工具后停了 {lo:.2}…{hi:.2} 秒");
        assert!(kept.iter().any(|&v| v < lo), "{kept:?}");
        // 只动滑块：留在当前这件工具上；换了工具：回到自己选的那件重新开始
        while k.tool() == PickTool::Swab {
            k.render_add(-16.0, &mut l, &mut r);
        }
        let (at, n) = (k.tool(), k.n_rotations());
        k.set_setup(Arc::new(PickSetup::new(&Params { pick_grain: 80.0, pick_level: 40.0, ..p.clone() }, None).unwrap()));
        assert!(k.tool() == at && k.n_rotations() == n);
        let scoop = Arc::new(PickSetup::new(&Params { pick_tool: PickTool::Scoop, ..p.clone() }, None).unwrap());
        k.set_setup(scoop.clone());
        assert_eq!(k.tool(), PickTool::Scoop);
        for _ in 0..30000 {
            k.render_add(-16.0, &mut l, &mut r);
            if k.tool() != PickTool::Scoop {
                break;
            }
        }
        let at = k.tool();
        assert_ne!(at, PickTool::Scoop);
        // 同一份设置再给一次（引擎每次同步都会给）：什么都不变
        k.set_setup(scoop);
        assert_eq!(k.tool(), at);
        // 关掉轮换：回到自己设的那一件，不再换
        k.set_setup(Arc::new(PickSetup::new(&Params { pick_tool: PickTool::Scoop, pick_rotate: 0.0, ..p.clone() }, None).unwrap()));
        let n = k.n_rotations();
        for _ in 0..6000 {
            k.render_add(-16.0, &mut l, &mut r);
        }
        assert!(k.tool() == PickTool::Scoop && k.n_rotations() == n);
    }
}
