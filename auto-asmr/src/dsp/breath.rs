//! 呼吸音：实时生成的耳边呼吸 / 吹气。不用录音素材，按一口气的气流现算；实时（主播）、试听和文件转换
//! 用的是同一套代码。音量为 0 时整个模块不参与，输出与没有这个模块时逐样本相同。人声本身一点不动。
//!
//! 组成（做法、实测和文献见 doc/effects.md「呼吸音（自动生成）」）：
//!
//! 1. **节律**。一轮 = 吸气 → 停 → 呼气 → 停。参考的 KU100 枕边呼吸实录约每分钟 8 轮：吸气约 2.0 s、
//!    呼气约 2.3 s，各占一轮的 27 % 和 31 %。每一口的长短、深浅、停顿都带随机：相邻两口的深浅有相关
//!    （实录的一阶自相关约 0.5），偶尔来一次更深更长的叹气——真人的呼吸不是节拍器。
//! 2. **一口气的包络**。吸气慢慢起、中间最响、再慢慢落；呼气起得快、前三分之一最响、拖一个长尾。
//!    形状按实录两百多口气的中位包络拟合，每一口的峰值位置和陡缓再随机变一点。
//!    光把上面这些平均量做对还不像真人：每一口都是同一个声音，口与口之间是绝对的静音。所以还有第 8–10 条。
//! 3. **气声**（嘴和声道里的湍流声）。白噪声过一串双二阶滤波器，频响按实录近耳的谱拟合：吸气以 1 kHz
//!    的共振峰为主，呼气更低沉（150–450 Hz 的一团），两者在 2 kHz 以上都掉得很快——贴着耳朵的呼吸是"暗"的。
//!    湍流声不是平稳的噪声：实录的包络在 2–250 Hz 的各个时间尺度上都比平稳高斯噪声起伏更大，
//!    这里用四个时间尺度的随机起伏（对数幅度上的 Ornstein–Uhlenbeck 过程）乘上去。气流小的时候（一口气的
//!    开头和结尾）高频掉得更多。只把频谱做对的平稳噪声听起来是"沙沙的噪声"，不是呼吸。
//! 4. **气流**（吹气感）。呼气时气流直接打在耳朵里的话筒上，是很强的低频"呼呼"声：45 Hz 以下平坦、
//!    往上每倍频程掉约 12 dB，比气声高 25 dB 上下，带 1–10 Hz 的阵阵起伏，并且只在被吹的那只耳朵里
//!    （两耳之间不相关）。它不是声波，所以不经过 HRTF，直接加到近耳；离耳朵远了按射流的速度衰减很快消失。
//! 5. **位置**。气声当作一个点声源，按 KU100 近场 HRIR 放在耳边（默认离耳 2 cm），带一点慢慢的晃动；贴耳时远耳
//!    再压低 9 dB（实录里近耳比远耳高 28–44 dB，点声源过 HRIR 只有 26–31 dB）；按「移动频率」不定时地在两口气
//!    之间换到另一只耳朵（从脸前或脑后绕过去）。
//! 6. **音色**（[`BlowTimbre`]）。每种音色是一个人、一种呼吸的方式：吸气 / 呼气各自的频谱、一轮里各段的长短、
//!    包络的形状、气流的强弱和频谱。「枕边」「喘息」「吹气」各按一段 KU100 实录标定，「轻柔」按一段贴耳的纯呼吸音：
//!    - 轻柔：纯粹的呼吸，没有吹气。每分钟约 9 轮，呼气的气声比吸气响，气流只比气声高 3 dB（别的三种 25–34 dB），
//!      每一口的长短差得很多（变异系数 43 %），长的那一口也响；
//!    - 枕边：慢而暗，每分钟约 8 轮，吸气的峰在 1 kHz，2 kHz 以上掉得很快；
//!    - 喘息：快而亮，连着呼吸时每分钟约 20 轮（时不时停一下），吸气短而响（峰在 1.1 和 1.8 kHz，2.6 kHz 以上才掉），紧接着呼气，
//!      呼气几乎全是打在耳朵上的气流（比气声高 34 dB，转折频率 64 Hz）；
//!    - 吹气：连着呼吸时每分钟约 18 轮（时不时停一下），吸气轻，然后一小口很强的气流吹在耳朵上（转折频率 67 Hz，往上掉得更陡）。
//!    吸气的峰在 1–1.1 kHz 和 1.6–1.8 kHz 两处，和文献一致（Hanna 等 2018：吸气时声门大开，声道连着气管像一根
//!    长管，女声的共振在 1020、1490、1820 Hz；Werner 等 2024、Nakano 等 2008：换气声的主峰在 1.6–1.85 kHz）。
//!    「低沉」是把「枕边」的共振整体降到男声的位置（Hanna 等 2018：880 / 1020 ≈ 0.86）；「鼻息」没有对应的实录，
//!    按鼻呼吸声的文献搭的（Seren 2005：能量在 1.3 和 2.3 kHz 两处），低频少、气流弱。
//! 8. **每一口自己的音色**。四段实录里，口与口之间变的主要是"亮不亮"：高频陡降以上那一段相对主体差 5–10 dB
//!    （标准差），主体（500 Hz–1.9 kHz）里各段的比例只差 1–2.5 dB，共振峰的位置几乎不动；相邻两口有一半是连着的；
//!    亮度还和这一口有多响有关（因人而异：「喘息」越响越暗，「轻柔」的吸气越响越亮）。这里每一口在陡降以上加一个
//!    高搁架，主体里的峰只偏一点点（[`Var`]），偏多少跟「不规则」走；一口气之内音色不乱动（实录里也不动）。
//! 9. **口水声**。嘴唇分开、舌头离开上颚、口水的小泡破掉时的"嗒"：三段实录里每分钟几十下，成簇出现，每下 2–5 ms，
//!    是口腔的一个共振上的几个周期。这里是一个脉冲或一两毫秒的噪声打在一两个谐振器上，和气声在同一个位置过 HRIR。
//! 10. **环境底噪**。真的录音在两口气之间是房间和话筒的底噪，不是绝对的静音；两耳不相关，远耳里的气声和它差不多响
//!    （所以真录音两耳的相关很低：吸气 0.45，呼气 0.15 上下）。这里两耳各加一路很轻的噪声。
//! 7. **响度**。按气声的期望功率（滤波器频响 × 这个位置的 HRIR × 回放补偿 × K 加权 × 包络的平均）解析地算出
//!    增益：呼吸着的时候气声的响度 = 人声的目标响度 + 音量（dB）。气流在它之上，按「气流」滑块定比例；
//!    太响时自动收住，免得限制器把人声一起压低。

use super::direct::{DirectRenderer, BASE_DELAY};
use super::dynamics::KWeight;
use super::filters::{Biquad, Fir, BUTTER_Q};
use super::params::{BlowTimbre, Params};
use super::rng::Rng;
use super::tables::{tables, Hrir, Tables};
use super::{db_to_lin, C, CTRL, CTRL_DT, FS, HEAD_A, NTAP, R_MIN};
use std::f32::consts::PI;
use std::sync::Arc;

// ---------------------------------------------------------------- 气声的频谱

/// 一个峰值均衡：中心频率（Hz）、Q、增益（dB）。
#[derive(Clone, Copy)]
struct Peak(f32, f32, f32);

const N_PEAK: usize = 8;
/// 一路气声的滤波器个数：高通 + 峰值均衡 + 两个低通。
const N_SEC: usize = 1 + N_PEAK + 2;

/// 一种气声（吸气 / 呼气）的频谱：白噪声过这一串滤波器，贴耳（离耳 1.75 cm）渲染后和实录近耳的谱一致
/// （100 Hz–5 kHz 的均方根误差 1.3–1.6 dB；拟合时已除去这个位置近耳 HRTF 的起伏）。
struct Shape {
    gain_db: f32,
    hp: f32,
    pk: [Peak; N_PEAK],
    lp: [(f32, f32); 2],
    /// 低频的那一团是哪个（没有时 None；「明暗」调它）。
    hump: Option<usize>,
}

/// 一口气的功率包络（dB，相对峰值）：`u` = 0…1 是实录里"听得出"的那一段（两头比平均低约 18 dB），
/// 峰值在 `up`；之前按 (1 − u/up)^p 起，之后按 ((u − up)/(1 − up))^q 落。u < 0 和 u > 1 接着同一条曲线淡到听不见。
#[derive(Clone, Copy)]
struct EnvShape {
    up: f32,
    a: f32,
    p: f32,
    b: f32,
    q: f32,
    /// u < 0、u > 1 时每过一个 u 再掉多少 dB（直线）；0 = 接着同一条曲线。实录里两头比峰值只低几 dB 的那种包络
    ///（起得很缓）照同一条曲线往外推会拖出好几倍时长的淡入，这时两头另给一个斜率。
    edge: [f32; 2],
}

/// 一种音色：一个人、一种呼吸的方式。
struct Timbre {
    /// 吸气、呼气的气声频谱。
    shapes: [Shape; 2],
    /// 吸气的气声比呼气响多少 dB（K 加权、基准位置）；None = 就用两套频谱自己的增益（按实录拟合的那些）。
    balance_db: Option<f32>,
    /// 所有频率整体乘上这个数（「低沉」用）。
    scale: f32,
    /// 吸气、呼气各占一轮的比例，吸气后的停顿占多少（其余是呼气后的停顿）。
    frac: [f32; 2],
    gap1: f32,
    /// 吸气、呼气的包络。
    env: [EnvShape; 2],
    /// 气流：「气流」75 时比呼气的气声高 25 dB，再加这么多；转折频率（Hz）和 Q；再往上多一个一阶低通（Hz）。
    wind_db: f32,
    wind_fc: f32,
    wind_q: f32,
    wind_lp1: f32,
    /// 气声起伏的幅度倍数：[吸气, 呼气]。
    rough: [f32; 2],
    /// 连着呼吸几口就停一下：「不规则」50 时每一轮之后多停一会儿的概率（多停 0.5–2 轮那么久）。
    /// 「枕边」的实录一口接一口、很匀；「喘息」「吹气」的实录里四分之一的间隔明显更长。
    pause: f32,
    /// 口水声：「口水声」50 时每分钟几簇、共振频率的中位数（Hz，声源处；过了近耳的 HRIR 量出来约低三分之一）、
    /// 峰值比吸气气声的均方根高多少 dB（中位数，声源处）。
    click: (f32, f32, f32),
    /// 口与口之间差多少的倍数：[长短, 音色]。「轻柔」的实录里一口气的长短差得很多（变异系数 43 %，其余几段 15–18 %），
    /// 音色的差别也大一点（细谱上的标准差 6–7 dB，其余 4.5–5.7 dB）。
    vary: [f32; 2],
    /// 长的那一口响多少：时长每长 e 倍响这么多 dB，[吸气, 呼气]。
    dur_db: [f32; 2],
    /// 高频陡降的位置（Hz）：它以上有多少"气"每一口差得很多（见 [`VAR_BRIGHT`]）。
    fall: f32,
    /// 陡降以上那一段：[吸气, 呼气] 各一对（整体再加多少 dB，这一口每响 1 dB 再加多少 dB）。
    /// 实录里这一段和响度的关系因人而异：「喘息」那段越响的一口越暗（2.2–3.3 kHz 相对主体，轻的三分之一 +4 / −13 dB，
    /// 响的三分之一 −10 / −25 dB，差不多每响 1 dB 暗 1 dB——响是因为凑得近、张得大，高频并没有跟着涨）；
    /// 「轻柔」的吸气相反，越响越亮（每 dB 约 +0.5 dB）；「枕边」的吸气不随响度变。
    hf: [(f32, f32); 2],
    /// 这一口每响 1 dB，陡降的位置移多少（自然对数），[吸气, 呼气]。「喘息」那段越响的一口陡降越低
    ///（轻 / 中 / 响三档：2.9 / 2.7 / 2.5 kHz），所以 2.2–3.3 kHz 那一段响的时候反而少；别的几段不随响度动。
    cut_slope: [f32; 2],
}

/// 枕边：按实录拟合（吸气 229 口、呼气里气流弱的那一半，近耳，1/12 倍频程的中位谱）。
const PILLOW: [Shape; 2] = [
    Shape {
        gain_db: -0.06,
        hp: 95.0,
        pk: [Peak(368.0, 1.31, 3.7), Peak(520.0, 6.92, -2.4), Peak(913.0, 2.30, 9.4), Peak(1072.0, 7.29, 9.0), Peak(1719.0, 4.35, 10.0), Peak(2145.0, 8.17, -8.0), Peak(4294.0, 4.92, 9.9), Peak(3000.0, 2.0, -8.0)],
        lp: [(1200.0, 0.40), (1988.0, 2.15)],
        hump: None,
    },
    Shape {
        gain_db: -5.99,
        hp: 110.0,
        pk: [Peak(155.0, 0.40, 19.5), Peak(366.0, 2.24, 4.3), Peak(629.0, 9.0, 4.0), Peak(1002.0, 5.46, 8.6), Peak(1663.0, 3.15, 11.6), Peak(2113.0, 7.19, -5.0), Peak(4387.0, 5.04, 7.8), Peak(2950.0, 1.8, -14.0)],
        lp: [(3211.0, 0.40), (1200.0, 0.40)],
        hump: Some(0),
    },
];

/// 喘息：按实录拟合（吸气 242 口；呼气 291 口里 900 Hz 以下全被气流盖住，那一段按平的算）。
const PANT: [Shape; 2] = [
    Shape {
        gain_db: 0.0,
        hp: 100.0,
        pk: [Peak(169.2, 0.40, 9.5), Peak(454.6, 2.72, -7.7), Peak(1117.7, 9.0, 3.1), Peak(1346.1, 4.96, -7.8), Peak(1795.0, 2.27, 15.8), Peak(2500.1, 5.64, 13.3), Peak(5212.1, 1.96, 16.0), Peak(4700.0, 3.0, 4.0)],
        lp: [(1670.1, 1.50), (2862.1, 0.40)],
        hump: Some(0),
    },
    Shape {
        gain_db: -5.78,
        hp: 110.0,
        pk: [Peak(279.5, 0.46, -2.7), Peak(780.0, 1.88, 2.1), Peak(988.6, 9.0, -2.1), Peak(1227.3, 9.0, -1.4), Peak(1714.1, 1.59, 16.0), Peak(2429.4, 4.17, 15.7), Peak(5720.0, 2.03, 16.0), Peak(5000.0, 2.5, 5.0)],
        lp: [(1500.0, 0.40), (2155.3, 0.40)],
        hump: None,
    },
];

/// 吹气：按实录拟合（吸气 162 口；呼气 312 口里 700 Hz 以下全被气流盖住，那一段按平的算）。
const BLOW: [Shape; 2] = [
    Shape {
        gain_db: 0.0,
        hp: 100.0,
        pk: [Peak(206.9, 1.67, -3.1), Peak(561.4, 3.01, -9.8), Peak(849.0, 8.83, 2.1), Peak(1228.1, 3.92, -7.8), Peak(1611.1, 3.69, 16.0), Peak(2345.9, 9.0, 6.7), Peak(4974.4, 2.04, 16.0), Peak(2700.0, 2.0, -9.0)],
        lp: [(1500.0, 0.40), (1984.0, 0.40)],
        hump: None,
    },
    Shape {
        gain_db: -6.09,
        hp: 110.0,
        pk: [Peak(230.8, 0.89, -1.1), Peak(583.5, 0.70, 3.9), Peak(843.6, 1.58, 8.2), Peak(1625.0, 0.40, -16.0), Peak(1614.7, 1.91, 14.6), Peak(2438.8, 2.92, 8.3), Peak(4146.4, 5.02, 8.3), Peak(4500.0, 1.0, 4.0)],
        lp: [(1500.3, 0.40), (6000.0, 0.70)],
        hump: None,
    },
];

/// 轻柔：按一段纯呼吸音（没有吹气，贴着一只耳朵慢慢地呼吸）拟合：吸气 145 口、呼气 204 口，近耳、减掉底噪的
/// 1/12 倍频程中位谱，均方根误差 1.3 / 0.8 dB。呼气的气声比吸气响 4 dB 上下；500 Hz 以下是气流（另算），那一段按平的算。
const SOFT: [Shape; 2] = [
    Shape {
        gain_db: -5.7,
        hp: 95.0,
        pk: [Peak(310.5, 2.17, 2.4), Peak(646.1, 4.06, 7.2), Peak(973.0, 1.92, 4.0), Peak(1280.5, 3.42, -9.9), Peak(1858.3, 1.82, 12.3), Peak(2216.1, 2.16, -18.0), Peak(3923.4, 3.82, 18.0), Peak(6412.2, 7.24, 7.2)],
        lp: [(1581.6, 2.50), (2342.6, 0.71)],
        hump: None,
    },
    Shape {
        gain_db: 0.0,
        hp: 110.0,
        pk: [Peak(170.4, 0.40, 2.1), Peak(639.4, 7.25, 5.3), Peak(857.6, 1.96, 8.5), Peak(1239.9, 4.47, -5.3), Peak(1576.2, 2.34, 15.0), Peak(2920.0, 1.91, -18.0), Peak(3657.8, 2.57, 18.0), Peak(4743.6, 6.32, -8.6)],
        lp: [(3422.5, 0.79), (1200.0, 0.40)],
        hump: None,
    },
];

/// 鼻息：闭着嘴（没有实录，按文献搭的）。低频少，能量在 1.3 和 2.3 kHz 两处，细而轻。
const NOSE: [Shape; 2] = [
    Shape {
        gain_db: 0.0,
        hp: 160.0,
        pk: [Peak(300.0, 1.5, 2.0), Peak(1000.0, 3.0, 2.0), Peak(1300.0, 2.0, 6.0), Peak(2300.0, 2.5, 7.0), Peak(3500.0, 3.0, 3.0), Peak(4500.0, 3.0, 1.0), Peak(6000.0, 2.0, 0.0), Peak(3000.0, 1.0, 0.0)],
        lp: [(3400.0, 0.60), (7000.0, 0.70)],
        hump: None,
    },
    Shape {
        gain_db: 0.0,
        hp: 140.0,
        pk: [Peak(180.0, 0.60, 7.0), Peak(300.0, 1.5, 3.0), Peak(1250.0, 2.0, 5.0), Peak(2250.0, 2.5, 6.0), Peak(3400.0, 3.0, 2.0), Peak(4500.0, 3.0, 1.0), Peak(6000.0, 2.0, 0.0), Peak(3000.0, 1.0, 0.0)],
        lp: [(2800.0, 0.55), (6000.0, 0.70)],
        hump: Some(0),
    },
];

/// 实录的中位包络。枕边：吸气慢慢起、中间最响、慢慢落，呼气起得快、前三分之一最响、拖一个长尾；
/// 喘息：两头陡、中间平；吹气：吸气越吸越响、戛然而止。
const ENV_PILLOW: [EnvShape; 2] = [EnvShape { up: 0.45, a: 20.4, p: 5.4, b: 22.0, q: 2.3, edge: [0.0, 0.0] }, EnvShape { up: 0.33, a: 18.7, p: 6.3, b: 19.8, q: 2.1, edge: [0.0, 0.0] }];
const ENV_PANT: [EnvShape; 2] = [EnvShape { up: 0.49, a: 18.8, p: 5.8, b: 21.1, q: 3.9, edge: [0.0, 0.0] }, EnvShape { up: 0.30, a: 13.8, p: 4.1, b: 15.5, q: 3.8, edge: [0.0, 0.0] }];
/// 轻柔：吸气慢慢地越吸越响、到头戛然而止；呼气是一个对称的鼓包（前一半渐起、后一半渐落）。两头只比峰值低 6 / 13 dB，
/// 再往外按直线落下去（吸气约 0.25 秒、呼气约 0.5 秒落到听不见）。
const ENV_SOFT: [EnvShape; 2] = [EnvShape { up: 0.57, a: 5.9, p: 1.5, b: 6.6, q: 7.0, edge: [320.0, 320.0] }, EnvShape { up: 0.56, a: 13.3, p: 2.5, b: 13.9, q: 2.1, edge: [250.0, 250.0] }];
const ENV_BLOW: [EnvShape; 2] = [EnvShape { up: 0.62, a: 20.0, p: 4.5, b: 21.0, q: 4.0, edge: [0.0, 0.0] }, EnvShape { up: 0.45, a: 16.0, p: 4.0, b: 18.0, q: 3.0, edge: [0.0, 0.0] }];

static TIMBRES: [Timbre; 6] = [
    // 枕边：一轮 7.5 s，吸气 2.0 s、停 1.3 s、呼气 2.3 s；气流 45 Hz 以下平坦、往上每倍频程 −12 dB
    Timbre { shapes: PILLOW, balance_db: None, scale: 1.0, frac: [0.27, 0.31], gap1: 0.17, env: ENV_PILLOW, wind_db: 0.0, wind_fc: 44.5, wind_q: 0.74, wind_lp1: 700.0, rough: [1.0, 1.0], pause: 0.0, click: (11.0, 2000.0, 8.0), vary: [1.0, 1.0], dur_db: [2.0, 10.0], fall: 2040.0, hf: [(0.0, 0.0), (0.0, -0.5)], cut_slope: [0.0, 0.0] },
    // 喘息：连着呼吸时一轮约 2.9 s，吸气 0.75 s、停 0.28 s、呼气 1.1 s；气流比呼气的气声高 34 dB，转折频率 64 Hz
    Timbre { shapes: PANT, balance_db: None, scale: 1.0, frac: [0.265, 0.40], gap1: 0.09, env: ENV_PANT, wind_db: 9.0, wind_fc: 63.9, wind_q: 0.88, wind_lp1: 312.0, rough: [0.65, 0.9], pause: 0.22, click: (22.0, 3800.0, 2.0), vary: [1.0, 1.0], dur_db: [2.0, 10.0], fall: 2740.0, hf: [(-4.0, 0.0), (-8.0, 0.0)], cut_slope: [-0.035, -0.035] },
    // 吹气：连着呼吸时一轮约 3.3 s，吸气 0.8 s、停 0.7 s、一口约 0.7 s 的气；气流比气声高 32 dB，转折频率 67 Hz，往上更陡
    Timbre { shapes: BLOW, balance_db: None, scale: 1.0, frac: [0.24, 0.21], gap1: 0.22, env: ENV_BLOW, wind_db: 7.0, wind_fc: 67.3, wind_q: 0.91, wind_lp1: 145.0, rough: [0.62, 1.0], pause: 0.28, click: (24.0, 3300.0, 2.0), vary: [1.0, 1.0], dur_db: [2.0, 10.0], fall: 2300.0, hf: [(0.0, -0.5), (0.0, 0.0)], cut_slope: [0.0, 0.0] },
    Timbre { shapes: NOSE, balance_db: Some(1.0), scale: 1.0, frac: [0.27, 0.31], gap1: 0.17, env: ENV_PILLOW, wind_db: -8.0, wind_fc: 36.0, wind_q: 0.74, wind_lp1: 4000.0, rough: [0.7, 0.7], pause: 0.0, click: (5.0, 3000.0, 2.0), vary: [1.0, 1.0], dur_db: [2.0, 10.0], fall: 3200.0, hf: [(0.0, 0.0), (0.0, 0.0)], cut_slope: [0.0, 0.0] },
    // 低沉：「枕边」的频谱整体降到男声的共振位置
    Timbre { shapes: PILLOW, balance_db: None, scale: 0.86, frac: [0.27, 0.31], gap1: 0.17, env: ENV_PILLOW, wind_db: 0.0, wind_fc: 44.5, wind_q: 0.74, wind_lp1: 700.0, rough: [1.0, 1.0], pause: 0.0, click: (11.0, 2000.0, 8.0), vary: [1.0, 1.0], dur_db: [2.0, 10.0], fall: 2040.0, hf: [(0.0, 0.0), (0.0, -0.5)], cut_slope: [0.0, 0.0] },
    // 轻柔：一轮约 6.5 s，吸气 1.5 s、停 0.4 s、呼气 2.8 s，每一口的长短差得很多；气流很轻（呼气时近耳 15–150 Hz
    // 只比 250 Hz–4 kHz 高 3 dB，别的几种是 25–34 dB），谱也平得多：73 Hz 以下平坦，往上每倍频程 −6 dB，400 Hz 以上才陡降
    Timbre { shapes: SOFT, balance_db: None, scale: 1.0, frac: [0.225, 0.45], gap1: 0.10, env: ENV_SOFT, wind_db: -21.5, wind_fc: 399.0, wind_q: 0.98, wind_lp1: 73.0, rough: [0.65, 0.7], pause: 0.0, click: (10.0, 4200.0, 0.0), vary: [2.5, 1.0], dur_db: [6.0, 6.0], fall: 2090.0, hf: [(-3.5, 0.8), (0.0, 0.5)], cut_slope: [0.0, 0.0] },
];

fn timbre(t: BlowTimbre) -> &'static Timbre {
    &TIMBRES[t.index()]
}

/// 「明暗」（0–1，0.5 = 这种音色本来的样子）换成高频那一段整体上移多少个倍频程：最亮 +2（「枕边」2 kHz 的陡降移到 8 kHz），最暗 −0.8。
fn tone_oct(tone: f32) -> f32 {
    let d = 2.0 * (tone.clamp(0.0, 1.0) - 0.5);
    if d >= 0.0 {
        2.0 * d
    } else {
        0.8 * d
    }
}

/// 一口气自己的音色：相对这种音色的平均，各个峰的频率、增益和陡降处的频率偏多少。
#[derive(Clone, Copy)]
struct Var {
    /// 各个峰的频率偏移（自然对数）和增益偏移（dB）。
    f: [f32; N_PEAK],
    g: [f32; N_PEAK],
    /// 陡降处（两个低通）的频率偏移（自然对数）。
    cut: f32,
}

const VAR0: Var = Var { f: [0.0; N_PEAK], g: [0.0; N_PEAK], cut: 0.0 };

/// 按音色的频率倍数 `scale`、「明暗」和这一口自己的音色 `var` 算出一路气声的滤波器和增益。
fn sections(shape: &Shape, scale: f32, tone: f32, var: &Var) -> ([Biquad; N_SEC], f32) {
    let k = tone_oct(tone);
    let hf = 2f32.powf(k);
    let bright = (k / 2.0).max(0.0);
    let mut s = [Biquad::default(); N_SEC];
    s[0] = Biquad::highpass(shape.hp * scale, BUTTER_Q);
    for (i, pk) in shape.pk.iter().enumerate() {
        let (mut fc, mut g) = (pk.0 * scale, pk.2);
        if pk.0 >= 1500.0 {
            fc *= hf;
        }
        fc *= var.f[i].exp();
        g += var.g[i];
        if shape.hump == Some(i) {
            // 亮的时候低频那一团收一点，暗的时候再鼓一点
            g -= if k >= 0.0 { 3.0 * k } else { 3.75 * k };
        }
        s[1 + i] = Biquad::peaking(fc.clamp(40.0, 18_000.0), pk.1, g.clamp(-20.0, 20.0));
    }
    for (j, &(fc, q)) in shape.lp.iter().enumerate() {
        // 陡降处的那个共振（q > 1）在实录里是 1.7–1.9 kHz 的一个小峰；移到高处时收掉，不然成了刺耳的"嘶"
        let q = if q > 1.0 { q - (q - 0.8) * bright } else { q };
        s[1 + N_PEAK + j] = Biquad::lowpass((fc * scale * hf * var.cut.exp()).min(16_000.0), q);
    }
    (s, db_to_lin(shape.gain_db))
}

/// 一串滤波器在 300 Hz–5 kHz 的功率增益（白噪声进去，对数频率上取 24 个点）：一口气换了音色之后按它把响度拉回来，
/// 口与口之间响度差多少仍旧只由"深浅"决定。
fn mid_power(s: &[Biquad; N_SEC]) -> f32 {
    const N: usize = 24;
    let step = (5000f32 / 300.0).ln() / (N - 1) as f32;
    (0..N)
        .map(|i| {
            let f = 300.0 * (step * i as f32).exp();
            f * s.iter().map(|b| b.mag2(f)).product::<f32>()
        })
        .sum()
}

/// 搁架滤波器（RBJ，斜率 1）：`high` = 高搁架，否则低搁架。
pub(crate) fn shelf(fc: f32, gain_db: f32, high: bool) -> Biquad {
    let a = 10f32.powf(gain_db / 40.0);
    let w0 = 2.0 * PI * fc / FS;
    let (s, c) = w0.sin_cos();
    let al = s / 2.0 * std::f32::consts::SQRT_2;
    let k = 2.0 * a.sqrt() * al;
    if high {
        Biquad::from_coeffs(
            [a * ((a + 1.0) + (a - 1.0) * c + k), -2.0 * a * ((a - 1.0) + (a + 1.0) * c), a * ((a + 1.0) + (a - 1.0) * c - k)],
            [(a + 1.0) - (a - 1.0) * c + k, 2.0 * ((a - 1.0) - (a + 1.0) * c), (a + 1.0) - (a - 1.0) * c - k],
        )
    } else {
        Biquad::from_coeffs(
            [a * ((a + 1.0) - (a - 1.0) * c + k), 2.0 * a * ((a - 1.0) - (a + 1.0) * c), a * ((a + 1.0) - (a - 1.0) * c - k)],
            [(a + 1.0) + (a - 1.0) * c + k, -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - k],
        )
    }
}

// ---------------------------------------------------------------- 一口气的包络

/// 包络低到这个数（dB）就算没声了。
const ENV_FLOOR: f32 = -60.0;

impl EnvShape {
    #[inline]
    fn db(&self, u: f32) -> f32 {
        if u < 0.0 && self.edge[0] > 0.0 {
            return -self.a + self.edge[0] * u;
        }
        if u > 1.0 && self.edge[1] > 0.0 {
            return -self.b - self.edge[1] * (u - 1.0);
        }
        if u < self.up {
            -self.a * (1.0 - u / self.up).powf(self.p)
        } else {
            -self.b * ((u - self.up) / (1.0 - self.up)).powf(self.q)
        }
    }

    /// 包络从哪个 u 开始、到哪个 u 结束（两头都是 [`ENV_FLOOR`]）。
    fn span(&self) -> (f32, f32) {
        let u0 = if self.edge[0] > 0.0 { -(-ENV_FLOOR - self.a).max(0.0) / self.edge[0] } else { self.up * (1.0 - (-ENV_FLOOR / self.a).powf(1.0 / self.p)) };
        let u1 = if self.edge[1] > 0.0 { 1.0 + (-ENV_FLOOR - self.b).max(0.0) / self.edge[1] } else { self.up + (1.0 - self.up) * (-ENV_FLOOR / self.b).powf(1.0 / self.q) };
        (u0, u1)
    }

    /// u = 0…1 这一段的平均功率（相对峰值）。
    fn mean_power(&self) -> f32 {
        const N: usize = 64;
        (0..N).map(|i| 10f32.powf(self.db((i as f32 + 0.5) / N as f32) / 10.0)).sum::<f32>() / N as f32
    }
}

// ---------------------------------------------------------------- 标定用的常数

/// 吸气、呼气最短 / 最长多少秒（频率拉得很低时多出来的时间都算停顿）。
const DUR_LIM: [(f32, f32); 2] = [(0.4, 3.6), (0.45, 5.5)];
/// 平均多少秒叹一口气（「不规则」50 时）：静息时几分钟一次（Vlemincx 等 2010，Severs 等 2022）。
const SIGH_EVERY_S: f32 = 330.0;
/// 气声起伏的四个时间尺度（秒）和各自在对数幅度上的标准差（奈培）：[吸气, 呼气]。
/// 实录里 500 Hz–2 kHz 的波形峰度吸气约 4、呼气约 9（平稳高斯噪声是 3），呼气更"一阵一阵"。
const MOD_TAU: [f32; 4] = [0.25, 0.06, 0.015, 0.004];
const MOD_SIGMA: [[f32; 4]; 2] = [[0.16, 0.14, 0.13, 0.12], [0.24, 0.22, 0.21, 0.20]];
/// 音色随气流变：[吸气, 呼气] 各一组（低搁架的频率、包络每低 1 dB 低频相对多留多少 dB；高搁架的频率、
/// 一口气的后半段包络每低 1 dB 高频再多掉多少 dB）。实录里一口气的尾巴上，吸气的 300 Hz 比 1 kHz 少掉约 4 dB、
/// 2 kHz 多掉约 4 dB；呼气的 250 Hz 掉 10 dB 时 1 kHz 以上掉 15 dB。
const TILT: [(f32, f32, f32, f32); 2] = [(700.0, 0.4, 1500.0, 0.3), (700.0, 0.0, 600.0, 0.45)];
/// 每一口气的音色都不一样，但不是哪里都变。四段实录里（每段 150–290 口，只看最响的三分之一，免得底噪搅进来）：
/// - 主体（500 Hz–1.9 kHz）里各段的相对声级很稳，口与口之间只差 1–2.5 dB；共振峰的位置也只动 4–9 %（量的误差就占一半）；
/// - 陡降以上（2.2–6 kHz）有多少"气"差得很多：相对主体的声级标准差 5–10 dB，这几段一起涨落（相关 0.6–0.8）；
/// - 300–500 Hz 那一头差 2.5–4.5 dB；
/// - 相邻两口有一半是连着的（一阶自相关 0.3–0.6）。
/// 也就是每一口"亮不亮"差别很大，嗓子（共振）还是那一副。只按平均谱做，每一口都是同一个声音——听起来就是机器；
/// 把共振峰本身乱动，又不像同一个人。
/// 「不规则」50 时：主体里各个峰的频率偏移（自然对数上的标准差）、增益偏移（dB；陡降以上的峰加倍）、陡降处的频率偏移、
/// 主体的倾斜（高搁架）和低频那一头（低搁架）的偏移（dB）、陡降以上整体亮多少（dB）。
const VAR_F: f32 = 0.05;
const VAR_G: f32 = 1.5;
const VAR_CUT: f32 = 0.05;
const VAR_TILT: f32 = 1.0;
const VAR_LO: f32 = 3.0;
const VAR_BRIGHT: f32 = 9.0;
/// 响的那一口低频那一头相对少一点：这一口每响 1 dB，低搁架少这么多 dB（四段实录里，最响的三分之一那些口
/// 300–500 Hz 相对主体都比按平均谱做出来的低 2–5 dB——低频那点声音不怎么跟着气声涨）。
const LO_PER_DB: f32 = 0.5;
/// 频率偏移里各个峰共同的那一份（嘴张大了，所有共振一起上移）。
const VAR_COMMON: f32 = 0.6;
/// 相邻两口的音色有多像。
const VAR_RHO: f32 = 0.6;
/// 一口气的音色用到的随机量个数：共同的一个、每个峰的频率和增益、陡降、高搁架、低搁架、亮度。
const N_VAR: usize = 2 * N_PEAK + 5;

/// 口水声 / 唇齿声：嘴唇分开、舌头离开上颚、口水的小泡破掉时的"嗒"。三段实录里都很多（「喘息」那段平均每分钟
/// 70 下、「枕边」46 下），成簇出现：一半是单独一下，其余连着几下到十几下，簇内相隔的中位数约 30 ms；一下只有 2–5 ms，
/// 是一个共振上的几个周期（实录的中位数 2.5 kHz，20 dB 的衰减 0.4–1.4 ms），近耳比远耳高约 19 dB——就在嘴的位置上。
/// 一簇里再多一下的概率（一簇不止一下时）。
const CLICK_MORE: f32 = 0.78;
/// 一簇最多几下、排队最多几下、同时响的最多几下。
const CLICK_MAX: usize = 14;
const N_CLICK_Q: usize = 64;
const N_CLICK_V: usize = 3;

/// 环境底噪：真的录音在两口气之间不是绝对的静音，而是房间和话筒的底噪（实录里比吸气的气声低 33 dB 上下，
/// 低频多，每倍频程掉约 6 dB），两耳不相关。一口气是从它里面浮出来、再沉回去的；远耳里的气声也和它差不多响，
/// 所以真录音两耳的相关很低。白噪声过 50 Hz 高通和 200 Hz 一阶低通，再掺一点点原样的白噪声（话筒的"嘶"）。
const ROOM_HP: f32 = 50.0;
const ROOM_LP: f32 = 200.0;
const ROOM_AIR: f32 = 0.02;

/// 一口气"听得出"的那一段比排的时长长一点（尾巴拖着）：排的时候先除掉，量出来的时长才和实录一样。[吸气, 呼气]
const DUR_TRIM: [f32; 2] = [1.08, 1.27];

/// 气流（风噪）：白噪声过 20 Hz 高通和各音色自己的低通。「枕边」实录的中位谱：45 Hz 以下平坦，往上每倍频程 −12 dB；
/// 强的时候转折频率高一点（49 Hz）、弱的时候低一点（37 Hz）；吹得猛的「喘息」「吹气」在 64–67 Hz——
/// 转折频率随流速上移（van den Berg 2006：fc ≈ V / 3D）。
const WIND_HP: f32 = 20.0;
/// 气流每强 37 dB 转折频率高一个倍频程（实录：强弱两半差 15.5 dB，转折频率 37 → 49 Hz）。
const WIND_FC_DB_PER_OCT: f32 = 37.0;
/// 「气流」滑块 → 呼气时近耳 15–150 Hz 的功率比气声（250 Hz–4 kHz）高多少 dB：1 → −4.6，75 → +25（实录的中位），100 → +35。
fn air_ratio_db(air: f32) -> f32 {
    -5.0 + 0.4 * air.clamp(0.0, 100.0)
}
/// 气声响的那一口气流反而弱一点：这一口的气声每响 1 dB，气流少这么多 dB（三段实录里最响的三分之一那些呼气，
/// 150–300 Hz 相对主体比按平均做出来的低 5–7 dB——要么是对着耳朵吹，要么是张着嘴"哈"，两样此消彼长）。
const WIND_VS_LOUD: f32 = 0.6;
/// 气流的功率跟着气声包络的这个幂次走（实录：气声掉 18 dB 时气流掉约 13 dB；
/// 文献里风噪 ∝ 流速的 4–5 次方、湍流声 ∝ 流速的 6 次方，比值也是 0.7 上下）。
const WIND_EXP: f32 = 0.7;
/// 气流阵阵起伏的两个时间尺度（秒）和对数幅度上的标准差（奈培）：实录的低频包络在 1–8 Hz 比平稳噪声多 6 dB 起伏。
const GUST_TAU: [f32; 2] = [0.25, 0.06];
const GUST_SIGMA: [f32; 2] = [0.17, 0.17];
/// 气流的均方根最高到"人声的目标响度 + 这么多 dB"（dBFS），再强就收住：实录归一到 −26 LUFS 时气流的均方根
/// 中位约 −22 dBFS、最强的四分之一约 −17 dBFS，峰值已经到满刻度；这里还要给人声留余量。
const WIND_CAP_DB: f32 = -2.0;
/// 射流的势核长度（米）：离嘴这么远以内流速基本不变（约 5 倍口径），再远按 1/距离 衰减；
/// 风噪功率 ∝ 流速的 4.67 次方（van den Berg 2006：低于转折频率的 1/3 倍频程级 ∝ 46.7·log V）。
const JET_CORE: f32 = 0.06;
const JET_EXP: f32 = 2.33;

/// 贴着耳朵时，远耳比"点声源过 HRIR"还要轻这么多 dB：实录里 250 Hz–2.3 kHz 近耳比远耳高 28–44 dB（减掉各耳的底噪），
/// 按 HRIR 把点声源放在离耳 2 cm 处只有 26–31 dB（嘴贴着耳廓时和耳甲腔连成一个小腔，近耳的声压比自由场里的点声源高）。
/// 离耳 2 cm 以内补足，到 8 cm 不再补。
const FAR_TRIM_DB: f32 = 9.0;

/// 换耳朵时从中间经过，离头中心至少这么远（米）。
const PASS_R: f32 = 0.20;
/// 贴耳时的方位角（度，顺时针，右耳一侧；左耳是 360 − 它）。
const EAR_AZ: f32 = 92.0;
/// 位置慢慢晃动的时间常数（秒）：方位、高度、距离。
const WANDER_TAU: [f32; 3] = [3.0, 4.0, 2.5];
/// 均匀分布随机数（−0.5…0.5）乘上它，方差是 1。
const SQRT_12: f32 = 3.464_101_6;
/// 停了这么多个样本之后不再做 HRIR 卷积（HRIR 和时延线里的尾巴都出完了）。
const QUIET_AFTER: usize = 4 * NTAP + 1024;

/// 一阶自回归的系数：时间常数 `tau` 秒、每个控制块走一步。
fn ou_coef(tau: f32) -> f32 {
    (-CTRL_DT / tau).exp()
}

#[inline]
fn ou_step(x: &mut f32, a: f32, n: f32) {
    *x = a * *x + (1.0 - a * a).sqrt() * n;
}

/// 气流滤波器（转折频率 `fc`、Q、再加一个一阶低通 `lp1`）的功率增益（白噪声方差 1 → 输出方差）。
fn wind_power(fc: f32, q: f32, lp1: f32) -> f32 {
    let (hp, lp, l1) = (Biquad::highpass(WIND_HP, BUTTER_Q), Biquad::lowpass(fc, q), Biquad::lowpass1(lp1));
    let df = 2.0;
    let mut acc = 0.0;
    let mut f = 1.0;
    while f < 1200.0 {
        acc += hp.mag2(f) * lp.mag2(f) * l1.mag2(f) * df;
        f += df;
    }
    acc * 2.0 / FS
}

// ---------------------------------------------------------------- 一份设置（在界面线程里算好）

/// 由参数算好的呼吸音设置：节律、位置、音色的参数，和定响度用的期望功率。在界面线程里算（不到 1 ms），交给音频线程。
pub struct BreathSetup {
    /// 气声比人声的目标响度低多少（dB，负数）。
    pub level_db: f32,
    timbre: &'static Timbre,
    rate: f32,
    random: f32,
    /// 气流比气声高多少 dB；「气流」为 0 时 None。
    air_db: Option<f32>,
    /// 两路气声各自再乘的增益（线性）：[吸气, 呼气]。
    kind_gain: [f32; 2],
    tone: f32,
    /// 基准位置到头中心的距离（米）。
    r0: f32,
    /// 平均每分钟换几次耳朵。
    moves: f32,
    /// 偏向哪一边（−1 左 … 1 右）。
    side: f32,
    /// 气声增益 1、基准位置、呼吸着的时候（吸气和呼气里响的那一路为主，吸气声按 50 算）两耳之和的 K 加权平均功率。
    p_unit: f32,
    /// 同样口径下呼气的气声在近耳 250 Hz–4 kHz 的平均功率——气流按它定。
    p_mid: f32,
    /// 平均的一口呼气的包络功率（相对峰值）。
    m_ex: f32,
    /// 离远了整体轻一点（线性）。
    trim: f32,
    /// 口水声；「口水声」为 0 时 None。
    mouth: Option<Mouth>,
    /// 吸气的气声在包络最高处的均方根（声源处，增益 1）：口水声的响度按它定。
    src_rms: f32,
    /// 环境底噪的幅度（增益 1 时每只耳朵）；「环境底噪」为 0 时是 0。
    room: f32,
}

/// 口水声的设置：每秒几簇、整体响多少 dB、吸气之前来一簇的概率。
#[derive(Clone, Copy)]
struct Mouth {
    rate: f32,
    db: f32,
    pre: f32,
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

impl BreathSetup {
    /// 音量为 0 时 None（不生成呼吸音）。`playback`：回放补偿 FIR（呼吸音和人声过同一个）。
    pub fn new(p: &Params, playback: Option<&[f32]>) -> Option<BreathSetup> {
        if p.blow_level <= 0.0 {
            return None;
        }
        let tab = tables();
        let tb = timbre(p.blow_timbre);
        let tone = (p.blow_tone / 100.0).clamp(0.0, 1.0);
        let r0 = (HEAD_A + 0.01 * p.blow_dist.clamp(0.5, 30.0)).max(R_MIN);
        let mut h = Hrir::default();
        tab.lookup((360.0 - EAR_AZ).rem_euclid(360.0), r0, &mut h);
        let kw = KWeight::new();
        let secs = [sections(&tb.shapes[0], tb.scale, tone, &VAR0), sections(&tb.shapes[1], tb.scale, tone, &VAR0)];
        // 对数频率网格上的梯形积分：白噪声（方差 1）的单边功率谱密度是 2 / FS
        const NF: usize = 200;
        let (f_lo, f_hi) = (40f32, 18_000f32);
        let step = (f_hi / f_lo).ln() / (NF - 1) as f32;
        let mut pk = [0f32; 2];
        let mut p_mid = 0f32;
        let (mut p_src, mut p_room) = (0f32, 0f32);
        let (room_hp, room_lp) = (Biquad::highpass(ROOM_HP, BUTTER_Q), Biquad::lowpass1(ROOM_LP));
        for i in 0..NF {
            let f = f_lo * (step * i as f32).exp();
            let w = f * step * if i == 0 || i == NF - 1 { 0.5 } else { 1.0 };
            let (near, far) = (fir_mag2(&h.h[1], f), fir_mag2(&h.h[0], f));
            let out = kw.mag2(f) * playback.map_or(1.0, |pb| fir_mag2(pb, f));
            // 底噪：滤过的那一路和原样的那一点点是同一个噪声，按复数相加
            let ((ar, ai), (br, bi)) = (room_hp.response(f), room_lp.response(f));
            let (re, im) = (ar * br - ai * bi + ROOM_AIR, ar * bi + ai * br);
            p_room += w * (re * re + im * im) * out;
            for (k, (s, g)) in secs.iter().enumerate() {
                let c = g * g * s.iter().map(|b| b.mag2(f)).product::<f32>();
                if k == 0 {
                    p_src += w * c;
                }
                pk[k] += w * c * (near + far) * out;
                if k == 1 && (250.0..=4000.0).contains(&f) {
                    p_mid += w * c * near;
                }
            }
        }
        let m = [tb.env[0].mean_power(), tb.env[1].mean_power()];
        // 没有实录可依的音色：吸气和呼气谁响多少按给定的差值定（实录拟合的那种，两套频谱自己带着）
        let bal = tb.balance_db.map_or(1.0, |b| (10f32.powf(b / 10.0) * pk[1] / pk[0].max(1e-30)).sqrt());
        // 吸气和呼气按时长加权，再按各自的功率加权：两路差不多响时就是平均，一路响得多时（「喘息」的吸气比呼气
        // 高 15 dB）以响的那一路为准——响度计的门限也是这样只算进响的那些
        let pw = [tb.frac[0] * pk[0] * bal * bal * m[0], tb.frac[1] * pk[1] * m[1]];
        let p_unit = (pw[0] * pw[0] / tb.frac[0] + pw[1] * pw[1] / tb.frac[1]) / (pw[0] + pw[1]).max(1e-30) * 2.0 / FS;
        let p_mid = p_mid * m[1] * 2.0 / FS;
        let x = p.blow_inhale.clamp(0.0, 100.0);
        let inhale = if x < 50.0 { (x / 50.0).powi(2) } else { db_to_lin(0.2 * (x - 50.0)) };
        let cm = (r0 - HEAD_A) * 100.0;
        let p_unit = p_unit.max(1e-30);
        let mouth = (p.blow_mouth / 50.0).clamp(0.0, 2.0);
        // 底噪的响度（两耳、K 加权）= 气声的响度 + 这么多 dB：1 → −49.6，40 → −34（实录），100 → −10
        let room_db = -50.0 + 0.4 * p.blow_room.clamp(0.0, 100.0);
        Some(BreathSetup {
            level_db: -40.0 + 0.4 * p.blow_level.min(100.0),
            timbre: tb,
            rate: p.blow_rate.clamp(2.0, 60.0),
            random: (p.blow_random / 100.0).clamp(0.0, 1.0),
            air_db: (p.blow_air > 0.0).then(|| air_ratio_db(p.blow_air) + tb.wind_db),
            kind_gain: [bal * inhale, 1.0],
            tone,
            r0,
            moves: p.blow_move.max(0.0),
            side: (p.blow_side / 100.0).clamp(-1.0, 1.0),
            p_unit,
            mouth: (mouth > 0.0).then(|| Mouth { rate: tb.click.0 / 60.0 * mouth, db: 0.12 * (p.blow_mouth.clamp(0.0, 100.0) - 50.0), pre: (0.25 * mouth).min(0.5) }),
            src_rms: bal * (p_src * 2.0 / FS).sqrt(),
            room: if p.blow_room > 0.0 { (p_unit * 10f32.powf(room_db / 10.0) / (2.0 * (p_room * 2.0 / FS).max(1e-30))).sqrt() } else { 0.0 },
            p_mid: p_mid.max(1e-30),
            m_ex: m[1],
            // 位置本身带来的响度变化已经归一掉（音量说的就是这个位置上的响度）；离远了只再轻一点点
            trim: db_to_lin(-7.0 * (cm / 2.0).max(1.0).log10()),
        })
    }
}

/// 音色的名字。
pub fn timbre_name(t: BlowTimbre, english: bool) -> &'static str {
    match (t, english) {
        (BlowTimbre::Pillow, false) => "枕边",
        (BlowTimbre::Pant, false) => "喘息",
        (BlowTimbre::Blow, false) => "吹气",
        (BlowTimbre::Nose, false) => "鼻息",
        (BlowTimbre::Deep, false) => "低沉",
        (BlowTimbre::Soft, false) => "轻柔",
        (BlowTimbre::Pillow, true) => "Pillow",
        (BlowTimbre::Pant, true) => "Panting",
        (BlowTimbre::Blow, true) => "Blowing",
        (BlowTimbre::Nose, true) => "Nose",
        (BlowTimbre::Deep, true) => "Deep",
        (BlowTimbre::Soft, true) => "Soft",
    }
}

/// 写进文件转换完成说明里的一句话；呼吸音关着时是空串。
pub fn describe(p: &Params, english: bool) -> String {
    let Some(db) = p.blow_db() else { return String::new() };
    let name = timbre_name(p.blow_timbre, english);
    if english {
        format!("Breathing: {name}, {:.0} dB below the voice ({:.0} breaths/min, airflow {:.0}, inhale {:.0}, tone {:.0}, irregularity {:.0}, {:.1} cm from the ear, {:.1} ear changes/min, mouth sounds {:.0}, room tone {:.0})", -db, p.blow_rate, p.blow_air, p.blow_inhale, p.blow_tone, p.blow_random, p.blow_dist, p.blow_move, p.blow_mouth, p.blow_room)
    } else {
        format!("呼吸音：{name}，比人声低 {:.0} dB（每分钟 {:.0} 次，气流 {:.0}，吸气声 {:.0}，明暗 {:.0}，不规则 {:.0}，离耳 {:.1} cm，每分钟换耳 {:.1} 次，口水声 {:.0}，环境底噪 {:.0}）", -db, p.blow_rate, p.blow_air, p.blow_inhale, p.blow_tone, p.blow_random, p.blow_dist, p.blow_move, p.blow_mouth, p.blow_room)
    }
}

// ---------------------------------------------------------------- 运行时

/// 排好的一口气。
#[derive(Clone, Copy)]
struct Ev {
    /// u = 0 的时刻（样本）和 u 从 0 到 1 的时长（样本）。
    t0: f64,
    dur: f32,
    /// 从哪个时刻开始出声（样本）。
    start: f64,
    u_end: f32,
    env: EnvShape,
    /// 这一口比平均响多少 dB。
    gain_db: f32,
    /// 这一口自己的音色：各个峰和陡降处的偏移，高搁架（整体亮多少 dB）和低搁架的偏移。
    var: Var,
    tilt_db: f32,
    lo_db: f32,
    /// 陡降以上整体亮多少 dB。
    bright_db: f32,
    /// 气流这一口吹得准不准（dB），和这一口气流的转折频率、滤波器的功率增益。
    aim_db: f32,
    wind_fc: f32,
    wind_norm: f32,
}

/// 一路气声（吸气一路、呼气一路：一口气的尾巴和下一口的开头可以叠在一起）。
struct Voice {
    kind: usize,
    /// 这一路自己的噪声源（和气流各用各的：一块里先算谁、分几次算，结果都一样）。
    rng: Rng,
    ev: Option<Ev>,
    pend: Option<Ev>,
    f: [Biquad; N_SEC],
    lo: Biquad,
    hi: Biquad,
    /// 这一口有多亮：陡降以上的高搁架（一口气之内不变）。
    br: Biquad,
    base: f32,
    ou: [f32; 4],
    /// 这个控制块开头 / 结尾的幅度。
    a0: f32,
    a1: f32,
    /// 这个控制块结尾的包络（dB，含这一口的深浅）；没声时远低于 [`ENV_FLOOR`]。
    e_db: f32,
}

impl Voice {
    fn new(kind: usize, s: &BreathSetup, seed: u64) -> Self {
        let (f, base) = sections(&s.timbre.shapes[kind], s.timbre.scale, s.tone, &VAR0);
        Voice { kind, rng: Rng::new(seed ^ (0x0042_5245_4154_4E30 + kind as u64)), ev: None, pend: None, f, lo: Biquad::default(), hi: Biquad::default(), br: Biquad::default(), base, ou: [0.0; 4], a0: 0.0, a1: 0.0, e_db: -200.0 }
    }

    #[inline]
    fn live(&self) -> bool {
        self.a0 != 0.0 || self.a1 != 0.0
    }

    #[inline]
    fn sample(&mut self, w: f32) -> f32 {
        let mut v = (self.rng.unit() - 0.5) * SQRT_12;
        for b in self.f.iter_mut() {
            v = b.process(v);
        }
        v = self.br.process(self.hi.process(self.lo.process(v)));
        v * (self.a0 + (self.a1 - self.a0) * w)
    }
}

/// 一只耳朵上的气流。
struct Wind {
    rng: Rng,
    hp: Biquad,
    lp: Biquad,
    lp1: Biquad,
    gust: [f32; 2],
    a0: f32,
    a1: f32,
}

/// 排好的一下口水声。
#[derive(Clone, Copy, Default)]
struct Click {
    /// 第几个样本响。
    t: u64,
    /// 峰值（声源处）。
    amp: f32,
    /// 共振频率（Hz）和幅度的衰减时间常数（秒）；第二个共振的频率和相对幅度（没有时为 0），衰减快一倍。
    f1: f32,
    tau: f32,
    f2: f32,
    a2: f32,
    /// 激励有多少个样本：1 = 一个脉冲（干脆的"嗒"），更长 = 一小段加窗的噪声（湿一点的"啧"）。
    burst: u32,
}

/// 正在响的一下：激励打在两个两极点的谐振器上。
#[derive(Clone, Copy, Default)]
struct ClickVoice {
    /// 还要算多少个样本（0 = 空着）。
    left: u32,
    n: u32,
    burst: u32,
    g: [f32; 2],
    c: [[f32; 2]; 2],
    y: [[f32; 2]; 2],
}

impl ClickVoice {
    fn start(&mut self, ck: &Click) {
        let burst = ck.burst.max(1);
        let one = |f: f32, tau: f32, amp: f32| {
            let (r, w) = ((-1.0 / (tau * FS)).exp(), 2.0 * PI * f / FS);
            // 脉冲响应是 rⁿ·sin((n+1)w)/sin w：乘上 sin w 峰值就是 1。噪声激励时输出的方差约为
            // min(窗的能量, 1/(1−r²)) / (2 sin²w)，峰值按均方根的 2.2 倍算
            let norm = if burst == 1 { w.sin() } else { w.sin() * std::f32::consts::SQRT_2 / (2.2 * (0.375 * burst as f32).min(1.0 / (1.0 - r * r)).sqrt()) };
            ([2.0 * r * w.cos(), -r * r], amp * norm)
        };
        let (c1, g1) = one(ck.f1, ck.tau, ck.amp);
        let (c2, g2) = one(ck.f2.max(100.0), 0.5 * ck.tau, ck.amp * ck.a2);
        *self = ClickVoice { left: burst + (9.2 * ck.tau * FS) as u32 + 1, n: 0, burst, g: [g1, g2], c: [c1, c2], y: [[0.0; 2]; 2] };
    }

    #[inline]
    fn sample(&mut self, rng: &mut Rng) -> f32 {
        let x = if self.n >= self.burst {
            0.0
        } else if self.burst == 1 {
            1.0
        } else {
            (0.5 - 0.5 * (2.0 * PI * (self.n as f32 + 0.5) / self.burst as f32).cos()) * (rng.unit() - 0.5) * SQRT_12
        };
        self.n += 1;
        self.left -= 1;
        let mut out = 0.0;
        for k in 0..2 {
            let y = self.g[k] * x + self.c[k][0] * self.y[k][0] + self.c[k][1] * self.y[k][1];
            self.y[k][1] = self.y[k][0];
            self.y[k][0] = y;
            out += y;
        }
        out
    }
}

/// 一只耳朵里的环境底噪。
struct Room {
    rng: Rng,
    hp: Biquad,
    lp: Biquad,
}

impl Room {
    fn new(seed: u64) -> Self {
        Room { rng: Rng::new(seed), hp: Biquad::highpass(ROOM_HP, BUTTER_Q), lp: Biquad::lowpass1(ROOM_LP) }
    }

    #[inline]
    fn sample(&mut self) -> f32 {
        let x = (self.rng.unit() - 0.5) * SQRT_12;
        self.hp.process(self.lp.process(x)) + ROOM_AIR * x
    }
}

/// 换耳朵的一次移动。
#[derive(Clone, Copy)]
struct Move {
    t0: f64,
    dur: f32,
    /// 从哪一边（±1）到哪一边，从脑后绕不绕。
    from: f32,
    to: f32,
    back: bool,
}

/// 呼吸音发生器。[`Breath::render_add`] 把加了增益的呼吸音（两耳）加到给的缓冲上。
pub struct Breath {
    s: Arc<BreathSetup>,
    tab: &'static Tables,
    off: bool,
    pos: u64,
    /// 各用各的随机数：节律、噪声、起伏、位置——调一个滑块不会打乱别的。
    rng: Rng,
    rng_m: Rng,
    rng_p: Rng,
    voices: [Voice; 2],
    /// 下一轮吸气 u = 0 的时刻（样本）。
    next_cycle: f64,
    /// 相邻两口之间有相关的那部分：深浅、快慢。
    ar_depth: f32,
    ar_scale: f32,
    /// 现在在哪一边（1 = 右，−1 = 左）、排好 / 正在进行的移动、离下一次换耳还差多少。
    side: f32,
    mv: Option<Move>,
    mv_acc: f32,
    mv_thr: f32,
    wander: [f32; 3],
    mod_a: [f32; 4],
    gust_a: [f32; 2],
    wander_a: [f32; 3],
    hr: Hrir,
    hr_tmp: Hrir,
    direct: DirectRenderer,
    src: [f32; CTRL],
    dl: [f32; CTRL],
    dr: [f32; CTRL],
    wind: [Wind; 2],
    /// 相邻两口之间连着的那部分音色：[吸气, 呼气]。
    var_ar: [[f32; N_VAR]; 2],
    /// 口水声：排好的（按时间先后）、正在响的；排的时候和发声的时候各用各的随机数。
    rng_c: Rng,
    rng_cn: Rng,
    clicks: [Click; N_CLICK_Q],
    ck_len: usize,
    cv: [ClickVoice; N_CLICK_V],
    room: [Room; 2],
    room_a: f32,
    pb: Option<[Fir; 2]>,
    pb_src: Option<Arc<Vec<f32>>>,
    gain: f32,
    gain_t: f32,
    off_from: f32,
    /// 多久没有出声了（样本）。
    quiet: usize,
    /// 统计：开始了多少轮呼吸、换了几次耳朵、叹了几口气。
    pub n_breaths: u64,
    pub n_moves: u64,
    pub n_sighs: u64,
    pub n_pauses: u64,
    /// 排了多少下口水声。
    pub n_clicks: u64,
}

impl Breath {
    pub fn new(s: Arc<BreathSetup>, seed: u64, playback: Option<&Arc<Vec<f32>>>) -> Self {
        let mut rng = Rng::new(seed ^ 0x0042_5245_4154_4831);
        let mut rng_p = Rng::new(seed ^ 0x0042_5245_4154_4850);
        let side = if s.side > 0.0 {
            1.0
        } else if s.side < 0.0 {
            -1.0
        } else if rng_p.unit() < 0.5 {
            -1.0
        } else {
            1.0
        };
        let wind = |e: u64| Wind { rng: Rng::new(seed ^ (0x0042_5245_4154_5730 + e)), hp: Biquad::highpass(WIND_HP, BUTTER_Q), lp: Biquad::lowpass(s.timbre.wind_fc, s.timbre.wind_q), lp1: Biquad::lowpass1(s.timbre.wind_lp1), gust: [0.0; 2], a0: 0.0, a1: 0.0 };
        // 打开后一秒上下来第一口
        let next_cycle = (rng.uniform(0.7, 1.4) * FS) as f64;
        let mv_acc = rng_p.unit() * 0.5;
        let mut b = Breath {
            tab: tables(),
            off: false,
            pos: 0,
            rng,
            rng_m: Rng::new(seed ^ 0x0042_5245_4154_484D),
            rng_p,
            voices: [Voice::new(0, &s, seed), Voice::new(1, &s, seed)],
            next_cycle,
            ar_depth: 0.0,
            ar_scale: 0.0,
            side,
            mv: None,
            mv_acc,
            mv_thr: 1.0,
            wander: [0.0; 3],
            mod_a: MOD_TAU.map(ou_coef),
            gust_a: GUST_TAU.map(ou_coef),
            wander_a: WANDER_TAU.map(ou_coef),
            hr: Hrir::default(),
            hr_tmp: Hrir::default(),
            direct: DirectRenderer::new(),
            src: [0.0; CTRL],
            dl: [0.0; CTRL],
            dr: [0.0; CTRL],
            wind: [wind(0), wind(1)],
            var_ar: [[0.0; N_VAR]; 2],
            rng_c: Rng::new(seed ^ 0x0042_5245_4154_4843),
            rng_cn: Rng::new(seed ^ 0x0042_5245_4154_434E),
            clicks: [Click::default(); N_CLICK_Q],
            ck_len: 0,
            cv: [ClickVoice::default(); N_CLICK_V],
            room: [Room::new(seed ^ 0x0042_5245_4154_5230), Room::new(seed ^ 0x0042_5245_4154_5231)],
            room_a: 0.0,
            pb: None,
            pb_src: None,
            gain: 0.0,
            gain_t: 0.0,
            off_from: 0.0,
            quiet: QUIET_AFTER,
            n_breaths: 0,
            n_moves: 0,
            n_sighs: 0,
            n_pauses: 0,
            n_clicks: 0,
            s,
        };
        b.set_playback(playback);
        b
    }

    /// 换一份设置（音频线程里调用，不分配内存）：节律、音色从下一口气起按新的来，音量慢慢跟过去。
    pub fn set_setup(&mut self, s: Arc<BreathSetup>) {
        self.s = s;
        self.off = false;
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

    /// 关掉：约 0.12 秒的时间常数淡出，淡完之后 [`Breath::silent`] 为真，调用方可以丢掉它。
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
        self.room_a = self.s.room;
    }

    fn target_gain(&self, ref_lufs: f32) -> f32 {
        if self.off {
            return 0.0;
        }
        (10f32.powf((ref_lufs + self.s.level_db + 0.691) / 10.0) / self.s.p_unit).sqrt() * self.s.trim
    }

    /// 现在在哪一边（−1 左 … 1 右，换耳途中在中间）。
    pub fn side(&self) -> f32 {
        match self.mv {
            Some(m) => m.from + (m.to - m.from) * (((self.pos as f64 - m.t0) / m.dur as f64) as f32).clamp(0.0, 1.0),
            None => self.side,
        }
    }

    /// 排下一轮：吸气、呼气各一口，和这一轮呼完之后要不要换耳朵。
    fn plan(&mut self) {
        let s = self.s.clone();
        let tb = s.timbre;
        let x = s.random;
        let period = 60.0 / s.rate;
        // 相邻两口的快慢、深浅是连着的（实录的一阶自相关：呼气时长 0.58、响度 0.5 上下）
        let rho = 0.75f32;
        self.ar_scale = rho * self.ar_scale + (1.0 - rho * rho).sqrt() * self.rng.normal();
        self.ar_depth = 0.8 * self.ar_depth + 0.6 * self.rng.normal();
        // 偶尔叹一口气：吸得更深更长，呼得更长，之后多停一会儿
        let sigh = self.rng.unit() < period / SIGH_EVERY_S * 2.0 * x;
        // 这一口的音色：一半接着上一口，一半是新的
        for st in self.var_ar.iter_mut() {
            for v in st.iter_mut() {
                *v = VAR_RHO * *v + (1.0 - VAR_RHO * VAR_RHO).sqrt() * self.rng.normal();
            }
        }
        // 各个对数正态的随机量都按平均值是 1 来取（exp(σn − σ²/2)）：「不规则」怎么调，平均频率不变
        let dv = tb.vary[0];
        let lim = dv.max(1.0).sqrt();
        let c = (0.26 * dv * x * self.ar_scale - 0.5 * (0.26 * dv * x).powi(2)).exp().clamp(0.6 / lim, 1.7 * lim);
        let jit = [0.20 * dv * x, 0.16 * dv * x];
        let mut dur = [0f32; 2];
        for k in 0..2 {
            let d = tb.frac[k] * period * c * (jit[k] * self.rng.normal()).exp() * if sigh { [1.45, 1.35][k] } else { 1.0 };
            dur[k] = d.clamp(DUR_LIM[k].0, DUR_LIM[k].1) / DUR_TRIM[k];
        }
        let gap1 = (tb.gap1 * period * c * (0.6 * x * self.rng.normal() - 0.18 * x * x).exp()).max(0.12);
        let rest = (period * c - dur[0] - dur[1] - tb.gap1 * period * c).max(0.15);
        let mut gap2 = (rest * (0.7 * x * self.rng.normal() - 0.245 * x * x).exp() * if sigh { 1.6 } else { 1.0 }).max(0.15);
        // 连着呼吸几口就停一下
        if self.rng.unit() < tb.pause * 2.0 * x {
            gap2 += self.rng.uniform(0.5, 2.0) * period;
            self.n_pauses += 1;
        }
        let t_in = self.next_cycle;
        let t_ex = t_in + ((dur[0] + gap1) * FS) as f64;
        let t_end = t_ex + (dur[1] * FS) as f64;
        self.next_cycle = t_end + (gap2 * FS) as f64;
        let common = 7.2 * x * self.ar_depth;
        let t0s = [t_in, t_ex];
        for k in 0..2 {
            let mut env = tb.env[k];
            env.up = (env.up + 0.14 * x * self.rng.normal()).clamp([0.2, 0.15][k], [0.65, 0.5][k]);
            env.p *= (0.3 * x * self.rng.normal()).exp();
            env.q *= (0.3 * x * self.rng.normal()).exp();
            let nominal = (tb.frac[k] * period).clamp(DUR_LIM[k].0, DUR_LIM[k].1) / DUR_TRIM[k];
            // 长的那一口也响一点（实录里呼气的时长和响度相关 0.55，吸气 0.21）
            let mut gain_db = common + [4.4, 3.0][k] * x * self.rng.normal() + tb.dur_db[k] * (dur[k] / nominal).ln().clamp(-0.6 * lim, 0.6 * lim) * (2.0 * x).min(1.0);
            if sigh {
                gain_db += [4.0, 3.0][k];
            }
            // 深浅是对数正态的：越不规则，平均功率比中位的那一口高得越多（0.115·σ² dB），响度计的门限又只留下
            // 响的那些口（实测再高一点）。这里一起减掉，「不规则」怎么调，量出来的响度大致不变
            let var = (7.2 * x).powi(2) + ([4.4, 3.0][k] * x).powi(2) + if dv > 1.0 { (tb.dur_db[k] * (2.0 * x).min(1.0)).powi(2) * ((0.26 * dv * x).powi(2) + jit[k] * jit[k]) } else { 0.0 };
            // 这一口比"中等的一口"响多少（陡降以上那一段跟着它变）
            let louder = gain_db.clamp(-12.0, 12.0);
            let gain_db = (gain_db - 0.14 * var).clamp(-18.0, 9.0);
            let (u0, u1) = env.span();
            let d = dur[k] * FS;
            let aim_db = ((14.0 * x * self.rng.normal()).clamp(-18.0, 9.0) - WIND_VS_LOUD * louder).clamp(-22.0, 12.0);
            // 这一口气流的转折频率：吹得越强越高
            let wind_fc = (tb.wind_fc * 2f32.powf((s.air_db.unwrap_or(25.0) - 25.0 - tb.wind_db + aim_db) / WIND_FC_DB_PER_OCT)).clamp(0.55 * tb.wind_fc, 1.9 * tb.wind_fc);
            let (z, x2, ind) = (self.var_ar[k], 2.0 * x * tb.vary[1], (1.0 - VAR_COMMON * VAR_COMMON).sqrt());
            let shape = &tb.shapes[k];
            let mut var = VAR0;
            for i in 0..N_PEAK {
                // 主体里的峰（共振）位置只动一点；陡降以上的峰位置不动（那是耳朵这一头的结构），高度动得多一点
                let (low, high) = (shape.pk[i].0 < 450.0, shape.pk[i].0 >= tb.fall);
                if !low && !high {
                    var.f[i] = (VAR_F * x2 * (VAR_COMMON * z[0] + ind * z[1 + i])).clamp(-0.2, 0.2);
                }
                var.g[i] = (VAR_G * x2 * if high { 2.0 } else { 1.0 } * z[1 + N_PEAK + i]).clamp(-9.0, 9.0);
            }
            var.cut = (VAR_CUT * x2 * (VAR_COMMON * z[0] + ind * z[1 + 2 * N_PEAK]) + tb.cut_slope[k] * louder).clamp(-0.3, 0.3);
            // 紧挨着陡降的那个峰跟着陡降一起移（它就是那道边）
            for i in 0..N_PEAK {
                if (0.8 * tb.fall..tb.fall).contains(&shape.pk[i].0) {
                    var.f[i] = var.cut;
                }
            }
            let ev = Ev {
                t0: t0s[k],
                dur: d,
                start: t0s[k] + (u0 * d) as f64,
                u_end: u1,
                env,
                gain_db,
                var,
                tilt_db: (VAR_TILT * x2 * z[2 + 2 * N_PEAK]).clamp(-8.0, 8.0),
                lo_db: (VAR_LO * x2 * z[3 + 2 * N_PEAK] - LO_PER_DB * louder).clamp(-10.0, 10.0),
                bright_db: (tb.hf[k].0 + tb.hf[k].1 * louder + VAR_BRIGHT * x2 * z[4 + 2 * N_PEAK]).clamp(-20.0, 16.0),
                aim_db,
                wind_fc,
                wind_norm: if k == 1 && s.air_db.is_some() { wind_power(wind_fc, tb.wind_q, tb.wind_lp1).sqrt() } else { 1.0 },
            };
            self.voices[k].pend = Some(ev);
        }
        self.n_breaths += 1;
        self.n_sighs += sigh as u64;
        // 口水声：这一轮里随机来几簇；张嘴吸气之前多半还有一下
        if let Some(m) = s.mouth {
            let fs = FS as f64;
            let (mut t, end) = (t_in - 0.3 * fs, self.next_cycle - 0.3 * fs);
            loop {
                t += (-self.rng_c.unit().max(1e-6).ln() / m.rate) as f64 * fs;
                if t >= end {
                    break;
                }
                self.cluster(t, m.db);
            }
            if self.rng_c.unit() < m.pre {
                let lead = self.rng_c.uniform(0.04, 0.25) as f64;
                self.cluster(t_in - lead * fs, m.db);
            }
        }
        // 换耳朵：这一轮呼完之后、下一轮吸气之前走过去
        let pref = s.side;
        let go = if pref.abs() >= 0.999 {
            self.side != pref.signum()
        } else if s.moves > 0.0 {
            let cycle = ((self.next_cycle - t_in) / FS as f64) as f32;
            // 偏向的那一边待得久：离开它的机会按 (1 − 偏向) 缩小
            self.mv_acc += s.moves * cycle / 60.0 * (1.0 - pref * self.side);
            self.mv_acc >= self.mv_thr
        } else {
            false
        };
        if go && self.mv.is_none() {
            self.mv_acc = 0.0;
            self.mv_thr = (0.8 * x * self.rng_p.normal() - 0.32 * x * x).exp().clamp(0.25, 3.0);
            let travel = (0.55 * gap2).clamp(0.5, 1.4);
            let t0 = t_end + ((0.12 * gap2 + 0.1 * dur[1]) * FS) as f64;
            self.mv = Some(Move { t0, dur: travel * FS, from: self.side, to: -self.side, back: self.rng_p.unit() < 0.3 });
            self.n_moves += 1;
        }
    }

    /// 排一簇口水声：从 `t0`（样本）起一下，或者连着几下。同一簇是同一张嘴的同一个动作，响度和共振都差不多。
    fn cluster(&mut self, t0: f64, db: f32) {
        let (tb, src) = (self.s.timbre, self.s.src_rms);
        let r = &mut self.rng_c;
        let n = if r.unit() < 0.5 { 1 } else { (2 + (r.unit().max(1e-6).ln() / CLICK_MORE.ln()) as usize).min(CLICK_MAX) };
        let f_base = r.lognormal(tb.click.1 * tb.scale, 0.5);
        let base_db = tb.click.2 + db + (7.0 * r.normal()).min(14.0);
        let mut t = t0.max(0.0);
        for i in 0..n {
            let level = base_db + if i > 0 { (4.0 * r.normal()).clamp(-10.0, 8.0) } else { 0.0 };
            let f1 = (f_base * (0.2 * r.normal()).exp()).clamp(600.0, 8000.0);
            let ck = Click {
                t: t as u64,
                amp: src * db_to_lin(level),
                f1,
                tau: r.uniform(0.12e-3, 0.6e-3),
                f2: (f1 * r.uniform(2.2, 4.2)).min(15_000.0),
                a2: if r.unit() < 0.5 { db_to_lin(r.uniform(-12.0, -3.0)) } else { 0.0 },
                burst: if r.unit() < 0.4 { 1 } else { r.uniform(24.0, 120.0) as u32 },
            };
            t += r.lognormal(0.030, 1.0).clamp(0.004, 0.35) as f64 * FS as f64;
            if self.ck_len < N_CLICK_Q {
                // 按时间先后插进去
                let mut j = self.ck_len;
                while j > 0 && self.clicks[j - 1].t > ck.t {
                    self.clicks[j] = self.clicks[j - 1];
                    j -= 1;
                }
                self.clicks[j] = ck;
                self.ck_len += 1;
                self.n_clicks += 1;
            }
        }
    }

    /// 每 64 个样本：排气、算两路气声这一块结尾的幅度和音色、位置和 HRIR、两只耳朵上的气流。
    fn control(&mut self, ref_lufs: f32) {
        let now = self.pos as f64;
        self.gain_t = self.target_gain(ref_lufs);
        if !self.off && now >= self.next_cycle - 0.6 * FS as f64 && self.voices.iter().all(|v| v.pend.is_none()) {
            self.plan();
        }
        let end = now + CTRL as f64;
        let s = self.s.clone();
        let x = s.random;
        let mut any = false;
        for v in self.voices.iter_mut() {
            v.a0 = v.a1;
            if let Some(p) = v.pend {
                if p.start <= end {
                    v.ev = Some(p);
                    v.pend = None;
                    let (f, base) = sections(&s.timbre.shapes[v.kind], s.timbre.scale, s.tone, &p.var);
                    let (f0, _) = sections(&s.timbre.shapes[v.kind], s.timbre.scale, s.tone, &VAR0);
                    for (a, b) in v.f.iter_mut().zip(f.iter()) {
                        a.retune(b);
                    }
                    v.base = base * (mid_power(&f0) / mid_power(&f).max(1e-20)).sqrt();
                    let corner = (s.timbre.fall * s.timbre.scale * 2f32.powf(tone_oct(s.tone))).min(16_000.0);
                    v.br.retune(&shelf(corner, p.bright_db, true));
                }
            }
            for (k, o) in v.ou.iter_mut().enumerate() {
                ou_step(o, self.mod_a[k], self.rng_m.normal());
            }
            let Some(ev) = v.ev else {
                v.a1 = 0.0;
                v.e_db = -200.0;
                continue;
            };
            let u = ((end - ev.t0) / ev.dur as f64) as f32;
            let e = ev.env.db(u);
            if u >= ev.u_end || (u > ev.env.up && e < ENV_FLOOR) {
                v.ev = None;
                v.a1 = 0.0;
                v.e_db = -200.0;
                continue;
            }
            let sg = &MOD_SIGMA[v.kind];
            let (mut g, mut var) = (0f32, 0f32);
            for k in 0..4 {
                let sk = sg[k] * s.timbre.rough[v.kind];
                g += sk * v.ou[k];
                var += sk * sk;
            }
            v.e_db = e + ev.gain_db;
            v.a1 = v.base * s.kind_gain[v.kind] * 10f32.powf(v.e_db / 20.0) * (g - var).exp();
            // 气流小的时候低频相对留得多，后半口高频掉得更多；响的那一口整体亮一点
            let depth = (-e).clamp(0.0, 30.0);
            let (lo_fc, lo_k, hi_fc, hi_k) = TILT[v.kind];
            v.lo.retune(&shelf(lo_fc * s.timbre.scale, lo_k * depth + ev.lo_db, false));
            v.hi.retune(&shelf(hi_fc * s.timbre.scale, ev.tilt_db - if u > ev.env.up { hi_k * depth } else { 0.0 }, true));
            any = true;
        }
        // 位置：贴着一只耳朵，带一点慢慢的晃动；换耳时从脸前（或脑后）绕过去，中间离远一点
        for (k, w) in self.wander.iter_mut().enumerate() {
            ou_step(w, self.wander_a[k], self.rng_p.normal());
        }
        let ear_az = |side: f32| if side > 0.0 { EAR_AZ } else { 360.0 - EAR_AZ };
        let (mut az, mut r) = (ear_az(self.side), s.r0);
        if let Some(m) = self.mv {
            let t = ((end - m.t0) / m.dur as f64) as f32;
            if t >= 1.0 {
                self.side = m.to;
                self.mv = None;
                az = ear_az(self.side);
            } else if t > 0.0 {
                let sm = t * t * (3.0 - 2.0 * t);
                az = if m.back {
                    // 92° → 180° → 268°
                    ear_az(m.from) + (ear_az(m.to) - ear_az(m.from)) * sm
                } else {
                    // 右耳 +92° → 脸前 0° → 左耳 −92°
                    (EAR_AZ * (m.from + (m.to - m.from) * sm)).rem_euclid(360.0)
                };
                r = s.r0 + (PASS_R - s.r0).max(0.0) * (PI * t).sin();
            }
        }
        az = (az + 10.0 * x * self.wander[0]).rem_euclid(360.0);
        let el = (12.0 * x * self.wander[1]).clamp(-30.0, 30.0);
        let r = (HEAD_A + (r - HEAD_A) * (0.36 * x * self.wander[2]).exp()).max(R_MIN);
        // 气流：只有呼气有；吹到哪只耳朵、有多强看嘴离那只耳朵多远
        let ex = &self.voices[1];
        let mut wind_pow = 0f32;
        let (mut fc, mut norm) = (s.timbre.wind_fc, 1.0);
        if let (Some(air), Some(ev)) = (s.air_db, ex.ev) {
            if ex.e_db > ENV_FLOOR {
                // 相对"平均的一口呼气"的气声功率（包络的平均已经算在 p_mid 里）。只跟着这一口气里包络的起落走，
                // 不跟这一口的气声整体有多响：实录里最响的那些口，低频相对气声反而低 5 dB 上下（气流大小另有"吹得准不准"管）
                let rel = 10f32.powf((ex.e_db - ev.gain_db) / 10.0) / s.m_ex;
                wind_pow = s.p_mid * 10f32.powf((air + ev.aim_db) / 10.0) * rel.powf(WIND_EXP);
                (fc, norm) = (ev.wind_fc, ev.wind_norm);
            }
        }
        let (sx, cy) = az.to_radians().sin_cos();
        let (se, ce) = el.to_radians().sin_cos();
        let (px, py, pz) = (r * sx * ce, r * cy * ce, r * se);
        let cap = db_to_lin(ref_lufs + WIND_CAP_DB);
        for (e, w) in self.wind.iter_mut().enumerate() {
            w.a0 = w.a1;
            for (k, o) in w.gust.iter_mut().enumerate() {
                ou_step(o, self.gust_a[k], self.rng_m.normal());
            }
            if wind_pow <= 0.0 {
                w.a1 = 0.0;
                continue;
            }
            let sign = if e == 1 { 1.0 } else { -1.0 };
            let d = ((px - sign * HEAD_A).powi(2) + py * py + pz * pz).sqrt().max(1e-3);
            // 嘴在这只耳朵的这一侧才吹得到
            let lateral = (sign * px / r).clamp(0.0, 1.0);
            let jet = (JET_CORE / d).min(1.0).powf(JET_EXP) * lateral * lateral;
            let (g, var) = (GUST_SIGMA[0] * w.gust[0] + GUST_SIGMA[1] * w.gust[1], GUST_SIGMA[0].powi(2) + GUST_SIGMA[1].powi(2));
            let rms = wind_pow.sqrt() * jet;
            // 太强时收住（收的是响度，不是把波形削平）
            let post = self.gain_t * rms;
            let rms = rms / (1.0 + (post / cap).powi(2)).sqrt();
            w.a1 = rms / norm * (g - var).exp();
            if w.a1 < 1e-9 {
                w.a1 = 0.0;
            } else if w.a0 == 0.0 {
                w.lp.retune(&Biquad::lowpass(fc, s.timbre.wind_q));
                w.lp1.retune(&Biquad::lowpass1(s.timbre.wind_lp1));
            }
        }
        // 没声了多久按控制块数（绝对时间），不按调用方每次给多少个样本：不然"哪一块最后更新了位置"会随分块变，
        // 安静里冒出来的那一下口水声就差最后一位
        if any || self.voices.iter().any(|v| v.a0 != 0.0) || self.cv.iter().any(|c| c.left > 0) || (self.ck_len > 0 && (self.clicks[0].t as f64) < end) {
            self.quiet = 0;
        } else {
            self.quiet = self.quiet.saturating_add(CTRL);
        }
        if self.quiet < QUIET_AFTER {
            let az_sofa = (360.0 - az).rem_euclid(360.0);
            self.tab.lookup3(az_sofa, el, r, &mut self.hr, &mut self.hr_tmp);
            // 贴耳时远耳再轻一点（见 FAR_TRIM_DB）；经过脸前、离远了就不动
            let close = (1.0 - ((r - HEAD_A) - 0.02) / 0.06).clamp(0.0, 1.0);
            for (e, h) in self.hr.h.iter_mut().enumerate() {
                let sign = if e == 1 { 1.0 } else { -1.0 };
                let far = (-sign * px / r).clamp(0.0, 1.0);
                let g = db_to_lin(-FAR_TRIM_DB * close * far);
                if g < 0.999 {
                    for v in h.iter_mut() {
                        *v *= g;
                    }
                }
            }
            let d = [r / C * FS + self.hr.tau[0] + BASE_DELAY, r / C * FS + self.hr.tau[1] + BASE_DELAY];
            self.direct.set_target(&self.hr.h, d);
        }
    }

    /// 生成 `out_l.len()` 个样本的呼吸音，**加到** `out_l` / `out_r` 上。`ref_lufs`：人声的目标响度
    /// （气声比它低"音量"那么多 dB）。结果与每次给多长无关（内部按绝对时间每 64 个样本安排一次）。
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
            if self.quiet < QUIET_AFTER {
                let live = [self.voices[0].live(), self.voices[1].live()];
                let mut clicking = self.cv.iter().any(|c| c.left > 0);
                for k in 0..m {
                    let w = (phase + k + 1) as f32 / CTRL as f32;
                    let mut v = 0.0;
                    for (vi, voice) in self.voices.iter_mut().enumerate() {
                        if live[vi] {
                            v += voice.sample(w);
                        }
                    }
                    // 口水声和气声在同一个位置（嘴），一起过 HRIR
                    while self.ck_len > 0 && self.clicks[0].t <= self.pos + k as u64 {
                        let ck = self.clicks[0];
                        self.clicks.copy_within(1..self.ck_len, 0);
                        self.ck_len -= 1;
                        // 都占着时顶掉快响完的那一个
                        let slot = (0..N_CLICK_V).min_by_key(|&i| self.cv[i].left).unwrap_or(0);
                        self.cv[slot].start(&ck);
                        clicking = true;
                    }
                    if clicking {
                        for c in self.cv.iter_mut() {
                            if c.left > 0 {
                                v += c.sample(&mut self.rng_cn);
                            }
                        }
                    }
                    self.src[k] = v;
                }
                self.direct.process(&self.src[..m], phase, &mut self.dl[..m], &mut self.dr[..m]);
            } else {
                self.dl[..m].fill(0.0);
                self.dr[..m].fill(0.0);
            }
            for (e, w) in self.wind.iter_mut().enumerate() {
                if w.a0 == 0.0 && w.a1 == 0.0 {
                    continue;
                }
                let d = if e == 0 { &mut self.dl } else { &mut self.dr };
                for (k, o) in d[..m].iter_mut().enumerate() {
                    let wk = (phase + k + 1) as f32 / CTRL as f32;
                    let x = (w.rng.unit() - 0.5) * SQRT_12;
                    *o += w.lp1.process(w.lp.process(w.hp.process(x))) * (w.a0 + (w.a1 - w.a0) * wk);
                }
            }
            let room_t = self.s.room;
            for k in 0..m {
                let (mut l, mut r) = (self.dl[k], self.dr[k]);
                self.room_a += kg * (room_t - self.room_a);
                if self.room_a > 1e-9 {
                    l += self.room_a * self.room[0].sample();
                    r += self.room_a * self.room[1].sample();
                }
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

    /// 只生成呼吸音（每次 `chunk` 个样本），人声的目标响度按 −16 LUFS，增益直接到位。
    pub fn render(p: &Params, secs: f32, chunk: usize) -> (Vec<f32>, Vec<f32>, Breath) {
        let s = Arc::new(BreathSetup::new(p, None).expect("呼吸音没打开"));
        let mut b = Breath::new(s, p.seed, None);
        b.prime_gain(-16.0);
        let n = (secs * FS) as usize;
        let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
        let mut i = 0;
        while i < n {
            let m = chunk.min(n - i);
            b.render_add(-16.0, &mut l[i..i + m], &mut r[i..i + m]);
            i += m;
        }
        (l, r, b)
    }

    pub fn band_db(x: &[f32], lo: f32, hi: f32) -> f32 {
        let (mut a, mut b) = ([Biquad::highpass(lo, BUTTER_Q); 2], [Biquad::lowpass(hi, BUTTER_Q); 2]);
        let mut acc = 0f64;
        for &v in x {
            let mut y = v;
            for f in a.iter_mut().chain(b.iter_mut()) {
                y = f.process(y);
            }
            acc += (y * y) as f64;
        }
        10.0 * (acc / x.len().max(1) as f64).max(1e-30).log10() as f32
    }

    /// 「枕边呼吸」预设，不带口水声和底噪（量气声、气流的那些测试用）。
    fn pillow() -> Params {
        Params { blow_mouth: 0.0, blow_room: 0.0, ..Params::default().blow_pillow() }
    }

    #[test]
    fn off_by_default_and_presets_turn_it_on() {
        assert!(BreathSetup::new(&Params::default(), None).is_none());
        assert!(describe(&Params::default(), false).is_empty());
        for p in [Params::default().blow_pillow(), Params::default().blow_ear()] {
            assert!(BreathSetup::new(&p, None).is_some());
            assert!(describe(&p, false).starts_with("呼吸音：") && describe(&p, true).starts_with("Breathing:"));
        }
        assert!(BreathSetup::new(&Params { blow_level: 0.0, ..pillow() }, None).is_none());
    }

    #[test]
    fn output_does_not_depend_on_the_chunk_size_and_follows_the_seed() {
        // 口水声、底噪都开着（口水声拉大一点，保证这 12 秒里有）
        let p = Params { blow_move: 6.0, blow_mouth: 100.0, ..Params::default().blow_pillow() };
        let (l0, r0, b) = render(&p, 30.0, 64);
        assert!(b.n_clicks > 0);
        assert!(l0.iter().chain(&r0).any(|v| v.abs() > 1e-4), "应当有声音");
        for chunk in [1000, 37, 4096] {
            let (l, r, _) = render(&p, 30.0, chunk);
            assert!(l == l0 && r == r0, "每次给 {chunk} 个样本时结果变了");
        }
        let (l1, _, _) = render(&Params { seed: 2, ..p.clone() }, 30.0, 64);
        assert!(l1 != l0, "换了种子应当是另一套呼吸");
    }

    /// 气声的响度 = 人声的目标响度 + 音量（dB），各种音色、明暗、距离都一样（气流在它之上，这里关掉）。
    #[test]
    fn hiss_loudness_follows_the_volume_slider() {
        for t in BlowTimbre::ALL {
            // 完全规律时最准
            for (tone, dist, level) in [(50.0, 2.0, 50.0), (90.0, 2.0, 30.0), (15.0, 1.0, 70.0)] {
                let p = Params { blow_side: 100.0, blow_timbre: t, blow_air: 0.0, blow_tone: tone, blow_dist: dist, blow_level: level, blow_random: 0.0, ..pillow() };
                let (l, r, _) = render(&p, 90.0, 4096);
                let (got, want) = (crate::dsp::testsig::lufs(&l, &r), -16.0 + p.blow_db().unwrap());
                // 一口气里音色随气流的变化没有算进标定：拉得很亮 / 很暗时误差大一点
                let tol = if tone == 50.0 { 1.5 } else { 3.0 };
                assert!((got - want).abs() < tol, "{t:?} 明暗 {tone} 距离 {dist}：{got:.1} LUFS，应约为 {want:.1}");
            }
            // 默认的不规则程度：深浅慢慢起伏（一段时间响、一段时间轻），量得久一点才稳；一口气短于 1 秒时
            // 响度计（400 ms 一块）读数还会偏低 2 dB 上下（听起来并不更轻，所以不去补它）
            let p = Params { blow_side: 100.0, blow_timbre: t, blow_air: 0.0, ..pillow() };
            let (l, r, _) = render(&p, 600.0, 4096);
            let (got, want) = (crate::dsp::testsig::lufs(&l, &r), -16.0 + p.blow_db().unwrap());
            assert!((got - want).abs() < 4.0, "{t:?}：{got:.1} LUFS，应约为 {want:.1}");
        }
        // 离远了只轻一点点
        let far = Params { blow_side: 100.0, blow_air: 0.0, blow_dist: 12.0, blow_random: 0.0, ..pillow() };
        let (l, r, _) = render(&far, 90.0, 4096);
        let d = crate::dsp::testsig::lufs(&l, &r) - (-16.0 + far.blow_db().unwrap());
        assert!((-9.0..-0.5).contains(&d), "离耳 12 cm 时比标称轻 {d:.1} dB");
    }

    #[test]
    fn sits_at_one_ear_and_changes_sides_irregularly() {
        // 只在右耳 / 只在左耳：近耳比远耳高 30 dB 以上（实录 28–44 dB），不换边
        for side in [100.0f32, -100.0] {
            let p = Params { blow_side: side, blow_move: 6.0, ..pillow() };
            let (l, r, b) = render(&p, 60.0, 4096);
            let ild = band_db(&r, 250.0, 4000.0) - band_db(&l, 250.0, 4000.0);
            assert!(ild * side.signum() > 30.0, "左右 {side}：右耳比左耳高 {ild:.1} dB");
            assert_eq!(b.n_moves, 0);
            assert_eq!(b.side(), side.signum());
        }
        // 两边一样、每分钟换 4 次：三分钟里换了十来次，两只耳朵都轮到
        let p = Params { blow_move: 4.0, ..pillow() };
        let (l, r, b) = render(&p, 180.0, 4096);
        assert!((7..=18).contains(&b.n_moves), "换耳 {} 次", b.n_moves);
        let d = band_db(&r, 250.0, 4000.0) - band_db(&l, 250.0, 4000.0);
        assert!(d.abs() < 8.0, "两只耳朵的气声差 {d:.1} dB");
        // 不换
        let (_, _, b) = render(&Params { blow_move: 0.0, ..pillow() }, 180.0, 4096);
        assert_eq!(b.n_moves, 0);
        // 偏向右边：右耳待得久
        let p = Params { blow_move: 4.0, blow_side: 60.0, ..pillow() };
        let (l, r, _) = render(&p, 300.0, 4096);
        let d = band_db(&r, 250.0, 4000.0) - band_db(&l, 250.0, 4000.0);
        assert!(d > 2.0, "偏向右边时右耳只比左耳高 {d:.1} dB");
    }

    /// 气流只在呼气时、只在被吹的那只耳朵里，是 150 Hz 以下的低频；「气流」为 0 时没有，离远了很快消失。
    #[test]
    fn airflow_is_low_frequency_and_only_in_the_near_ear() {
        // 音量调低一点：离"太强时收住"的上限远，气流和滑块是线性的
        let base = Params { blow_side: 100.0, blow_random: 0.0, blow_level: 25.0, ..pillow() };
        let lf = |p: &Params| {
            let (l, r, _) = render(p, 60.0, 4096);
            (band_db(&l, 20.0, 90.0), band_db(&r, 20.0, 90.0), band_db(&r, 250.0, 4000.0))
        };
        let (l0, r0, m0) = lf(&Params { blow_air: 0.0, ..base.clone() });
        let (l1, r1, m1) = lf(&Params { blow_air: 40.0, ..base.clone() });
        let (_, r2, _) = lf(&Params { blow_air: 60.0, ..base.clone() });
        assert!(r1 - r0 > 15.0, "气流 40 时近耳低频只多了 {:.1} dB", r1 - r0);
        assert!((l1 - l0).abs() < 1.0, "远耳的低频变了 {:.1} dB", l1 - l0);
        assert!((m1 - m0).abs() < 2.5, "气声跟着变了 {:.1} dB", m1 - m0);
        assert!((r2 - r1) > 4.0 && (r2 - r1) < 9.0, "气流 40 → 60 低频多了 {:.1} dB（每格 0.4 dB）", r2 - r1);
        // 离耳 12 cm：射流散开，气流比贴耳时弱得多（气声只轻一点）
        let (_, r_far, m_far) = lf(&Params { blow_air: 40.0, blow_dist: 12.0, ..base.clone() });
        assert!((r1 - m1) - (r_far - m_far) > 8.0, "离远了气流相对气声只弱了 {:.1} dB", (r1 - m1) - (r_far - m_far));
        // 只有呼气有气流：吸气声开到最大、关掉气流和打开气流相比，多出来的低频都在呼气那几段
        // （完全规律时一轮 7.5 秒，吸气在前 2 秒上下）
        let (_, r, _) = render(&Params { blow_air: 60.0, ..base.clone() }, 30.0, 4096);
        let n = FS as usize;
        let first_inhale = band_db(&r[(1.2 * FS) as usize..(2.6 * FS) as usize], 20.0, 90.0);
        let whole = band_db(&r[..30 * n], 20.0, 90.0);
        assert!(whole - first_inhale > 15.0, "吸气时也有气流：{first_inhale:.1} 对 {whole:.1}");
    }

    #[test]
    fn rate_regularity_and_sighs() {
        // 完全规律：每一轮一样长
        let p = Params { blow_rate: 12.0, blow_random: 0.0, ..pillow() };
        let (_, _, b) = render(&p, 121.0, 4096);
        assert!((23..=25).contains(&b.n_breaths), "两分钟 {} 轮", b.n_breaths);
        assert_eq!(b.n_sighs, 0);
        // 不规则：平均频率差不多，偶尔叹气（半小时里有几次）
        let p = Params { blow_rate: 12.0, blow_random: 100.0, ..pillow() };
        let (_, _, b) = render(&p, 1800.0, 4096);
        let per_min = b.n_breaths as f32 / 30.0;
        assert!((10.0..14.5).contains(&per_min), "每分钟 {per_min:.1} 轮");
        assert!((3..=30).contains(&b.n_sighs), "叹气 {} 次", b.n_sighs);
    }

    /// 音色之间确实不一样：哈气、吹气、鼻息比枕边亮，低沉比枕边暗；「明暗」往两头拉也是。
    #[test]
    fn timbres_and_tone_change_the_spectrum() {
        let hf = |p: &Params| {
            let (_, r, _) = render(&Params { blow_side: 100.0, blow_air: 0.0, blow_random: 0.0, ..p.clone() }, 40.0, 4096);
            band_db(&r, 2000.0, 8000.0) - band_db(&r, 250.0, 1000.0)
        };
        let pillow_hf = hf(&pillow());
        for t in [BlowTimbre::Pant, BlowTimbre::Nose] {
            let v = hf(&Params { blow_timbre: t, ..pillow() });
            assert!(v - pillow_hf > 5.0, "{t:?} 的高频只比枕边多 {:.1} dB", v - pillow_hf);
        }
        assert!(hf(&Params { blow_timbre: BlowTimbre::Deep, ..pillow() }) < pillow_hf - 1.0);
        let (dark, bright) = (hf(&Params { blow_tone: 0.0, ..pillow() }), hf(&Params { blow_tone: 100.0, ..pillow() }));
        assert!(dark < pillow_hf - 3.0 && bright > pillow_hf + 6.0, "明暗 0 / 50 / 100：{dark:.1} / {pillow_hf:.1} / {bright:.1}");
        // 吸气声拉到 0：只剩呼气
        let (_, r, _) = render(&Params { blow_side: 100.0, blow_air: 0.0, blow_random: 0.0, blow_inhale: 0.0, ..pillow() }, 9.0, 4096);
        assert!(r[(1.0 * FS) as usize..(2.8 * FS) as usize].iter().all(|v| v.abs() < 1e-7), "吸气声为 0 时吸气那一段应当没有声音");
        assert!(r.iter().any(|v| v.abs() > 1e-4));
    }

    /// 每一口气的音色都不一样，但变的是"亮不亮"（高频陡降以上有多少），主体里各段的比例基本不动——实录里前者的
    /// 标准差 5–10 dB，后者 1–2.5 dB。「不规则」为 0 时每一口都一样。
    #[test]
    fn every_breath_has_its_own_brightness_but_the_same_body() {
        let spread = |random: f32| {
            let p = Params { blow_side: 100.0, blow_air: 0.0, blow_rate: 12.0, blow_inhale: 100.0, blow_random: random, ..pillow() };
            let s = Arc::new(BreathSetup::new(&p, None).unwrap());
            let mut b = Breath::new(s, 3, None);
            b.prime_gain(-16.0);
            let n = (240.0 * FS) as usize;
            let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
            b.render_add(-16.0, &mut l, &mut r);
            // 半秒一段，只留响的那些段（吸气的中间；吸气声开到最大，呼气低 10 dB 以上，进不来）
            let seg = (0.5 * FS) as usize;
            let all: Vec<f32> = r.chunks_exact(seg).map(|c| band_db(c, 400.0, 3200.0)).collect();
            // 比"第 85 百分位"低不到 6 dB 的那些段（偶尔特别响的一口不算数）
            let mut sorted = all.clone();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let top = sorted[sorted.len() * 85 / 100];
            // 每段两个数：陡降以上（2.4–4.5 kHz）相对主体（500 Hz–1.9 kHz），主体里低的一半相对高的一半
            let mut rows: Vec<[f32; 2]> = Vec::new();
            for (c, &lv) in r.chunks_exact(seg).zip(&all) {
                if lv > top - 6.0 {
                    rows.push([band_db(c, 2400.0, 4500.0) - band_db(c, 500.0, 1900.0), band_db(c, 500.0, 900.0) - band_db(c, 900.0, 1900.0)]);
                }
            }
            assert!(rows.len() >= 20, "只有 {} 段", rows.len());
            let sd = |k: usize| {
                let m = rows.iter().map(|x| x[k]).sum::<f32>() / rows.len() as f32;
                (rows.iter().map(|x| (x[k] - m).powi(2)).sum::<f32>() / rows.len() as f32).sqrt()
            };
            (sd(0), sd(1))
        };
        let (regular, default, wild) = (spread(0.0), spread(50.0), spread(100.0));
        // 完全规律时只剩一口气之内的那点变化（气流小的时候高频少）
        assert!(regular.0 < 2.5 && regular.1 < 1.0, "完全规律时还差 {regular:?} dB");
        // 这里的"亮度"量的是 2.4–4.5 kHz 一整段，比分成窄段量的（实录 5–10 dB）小一些
        assert!((3.0..11.0).contains(&default.0), "默认时亮度差 {:.1} dB", default.0);
        assert!(default.1 < 3.2 && default.1 < 0.8 * default.0, "默认时主体里各段的比例差了 {:.1} dB（实录 1–2.5），亮度 {:.1} dB", default.1, default.0);
        assert!(wild.0 > 1.3 * default.0, "不规则拉满时亮度差 {:.1} dB，默认 {:.1} dB", wild.0, default.0);
    }

    /// 口水声：很短、成簇、和气声在同一只耳朵；滑块为 0 时没有，越大越多。
    #[test]
    fn mouth_sounds_are_short_clicks_at_the_mouth() {
        // 吸气声、气流都关掉，只留口水声：输出里只有一下一下的"嗒"
        let quiet = Params { blow_side: 100.0, blow_air: 0.0, blow_inhale: 0.0, blow_rate: 6.0, ..pillow() };
        let count = |mouth: f32| {
            let (_, _, b) = render(&Params { blow_mouth: mouth, ..quiet.clone() }, 600.0, 4096);
            b.n_clicks
        };
        let (none, some, many) = (count(0.0), count(50.0), count(100.0));
        assert_eq!(none, 0);
        // 「枕边」50 时每分钟约 11 簇、一簇平均 3 下上下
        assert!((150..600).contains(&some), "十分钟 {some} 下");
        assert!(many as f32 > 1.6 * some as f32, "拉满 {many} 下，50 时 {some} 下");
        // 只有呼气的气声时，3 kHz 以上基本是空的；口水声在那里冒出很短的尖峰，而且近耳比远耳响得多
        let hf = |x: &[f32]| {
            let (mut a, mut env) = ([Biquad::highpass(3000.0, BUTTER_Q); 2], Vec::new());
            for c in x.chunks_exact(48) {
                env.push(c.iter().map(|&v| a.iter_mut().fold(v, |y, f| f.process(y)).powi(2)).sum::<f32>() / 48.0);
            }
            env
        };
        let (l, r, _) = render(&Params { blow_mouth: 100.0, ..quiet.clone() }, 120.0, 4096);
        let (el, er) = (hf(&l), hf(&r));
        let mut sorted = er.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let (median, peak) = (sorted[sorted.len() / 2].max(1e-14), sorted[sorted.len() - 1]);
        assert!(peak > 3000.0 * median, "高频里的尖峰只比中位数高 {:.0} dB", 10.0 * (peak / median).log10());
        // 响的那些毫秒只占很小一部分（每下几毫秒）
        let loud = er.iter().filter(|&&v| v > 0.01 * peak).count() as f32 / er.len() as f32;
        assert!(loud < 0.02, "响的时间占 {:.1} %", 100.0 * loud);
        let (pl, pr) = (el.iter().sum::<f32>(), er.iter().sum::<f32>());
        assert!(pr > 10.0 * pl, "近耳只比远耳高 {:.1} dB", 10.0 * (pr / pl.max(1e-20)).log10());
    }

    /// 环境底噪：两口气之间不是绝对的静音，两耳不相关，响度跟着滑块走，远低于气声。
    #[test]
    fn room_tone_fills_the_gaps_between_breaths() {
        let base = Params { blow_side: 100.0, blow_random: 0.0, blow_air: 0.0, ..pillow() };
        let (l0, r0, _) = render(&base, 9.0, 4096);
        // 底噪为 0 时两口气之间是绝对的静音：找出第 3 秒之后头一段 0.4 秒的静音（同一个种子，别的设置下也是这一段）
        let w = (0.4 * FS) as usize;
        let at = (3 * FS as usize..l0.len() - w).step_by(480).find(|&i| l0[i..i + w].iter().chain(&r0[i..i + w]).all(|v| v.abs() < 1e-6)).expect("底噪为 0 时两口气之间应当没有声音");
        let gap = |x: &[f32]| x[at..at + w].to_vec();
        let (l1, r1, _) = render(&Params { blow_room: 40.0, ..base.clone() }, 9.0, 4096);
        let (l2, r2, _) = render(&Params { blow_room: 80.0, ..base.clone() }, 9.0, 4096);
        let p = |x: &[f32]| x.iter().map(|v| (v * v) as f64).sum::<f64>() / x.len() as f64;
        let (gl, gr) = (gap(&l1), gap(&r1));
        assert!(p(&gl) > 1e-12 && p(&gr) > 1e-12);
        let d = 10.0 * (p(&gap(&l2)) / p(&gl)).log10();
        assert!((14.0..18.0).contains(&d), "底噪 40 → 80 响了 {d:.1} dB（每格 0.4 dB）");
        // 两耳各是各的噪声
        let c = gl.iter().zip(&gr).map(|(a, b)| (a * b) as f64).sum::<f64>() / gl.len() as f64 / (p(&gl) * p(&gr)).sqrt();
        assert!(c.abs() < 0.1, "两耳底噪的相关系数 {c:.2}");
        // 比气声低得多：整段的响度基本不变
        let d = crate::dsp::testsig::lufs(&l1, &r1) - crate::dsp::testsig::lufs(&l0, &r0);
        assert!(d.abs() < 0.5, "加了底噪响度变了 {d:.2} dB");
        // K 加权后比气声低 34 dB 上下（气声 −36 LUFS）
        let n = 9 * FS as usize;
        let only: (Vec<f32>, Vec<f32>) = ((0..n).map(|i| gl[i % gl.len()]).collect(), (0..n).map(|i| gr[i % gr.len()]).collect());
        let room_lufs = crate::dsp::testsig::lufs(&only.0, &only.1);
        assert!((-74.0..-66.0).contains(&room_lufs), "底噪 {room_lufs:.1} LUFS，应约为 −70");
    }

    #[test]
    fn turning_it_off_fades_out_and_changing_settings_keeps_going() {
        let p = pillow();
        let mut b = Breath::new(Arc::new(BreathSetup::new(&p, None).unwrap()), 1, None);
        let (mut l, mut r) = (vec![0f32; 4800], vec![0f32; 4800]);
        for _ in 0..60 {
            b.render_add(-16.0, &mut l, &mut r);
        }
        assert!(!b.silent() && b.n_breaths >= 1);
        // 改设置：不重来，接着呼吸
        let n0 = b.n_breaths;
        b.set_setup(Arc::new(BreathSetup::new(&Params { blow_rate: 20.0, blow_timbre: BlowTimbre::Pant, ..p.clone() }, None).unwrap()));
        // 「喘息」每分钟 20 轮，时不时停一下：20 秒里至少再来三轮
        for _ in 0..200 {
            b.render_add(-16.0, &mut l, &mut r);
        }
        assert!(b.n_breaths > n0 + 2);
        b.set_off();
        for _ in 0..20 {
            l.fill(0.0);
            r.fill(0.0);
            b.render_add(-16.0, &mut l, &mut r);
        }
        assert!(b.silent());
        assert!(l.iter().chain(&r).all(|v| v.abs() < 1e-6));
    }
}
