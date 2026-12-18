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
//! 3. **气声**（嘴和声道里的湍流声）。按频谱合成：一帧 1024 个样本，各格的幅度是这一口气的谱、相位随机，相邻两帧
//!    重叠相加——出来的是"谱正好是它"的噪声。谱不是拟合出来的滤波器，而是实录里一口气的细谱（46.875 Hz 一格）：
//!    每种音色的吸气、呼气各两三种（把几百口气按谱聚类，各取中位数，见 [`super::breath_tpl`]）。共振之间的谷、
//!    2–3 kHz 的陡降、陡降后面那道暗的谷、4.5–5.6 kHz 另外的一小段，都照原样。一口气的谱取的是各格随时间的
//!    中位数：口水声、气流打在话筒上的爆裂声又稀又响，取平均会把它们摊成一层其实不存在的、持续的"嘶"。
//!    湍流声不是平稳的噪声：实录的包络在 2–250 Hz 的各个时间尺度上都比平稳高斯噪声起伏更大，这里用四个时间尺度的
//!    随机起伏（对数幅度上的 Ornstein–Uhlenbeck 过程）乘上去。气流小的时候（一口气的开头和结尾）高频掉得更多；
//!    一口气之内整个谱还在慢慢平移（嘴形、舌位在变，实录里重心从头到尾移动 0.1–0.15 个八度）。
//! 4. **气流**（吹气感、热气）。呼气时气流直接打在耳朵里的话筒上：低频平坦、往上掉，比气声高 20–34 dB，带阵阵起伏，
//!    并且只在被吹的那只耳朵里（两耳之间不相关）。它不是声波，所以不经过 HRTF，直接加到近耳；离耳朵远了按射流的
//!    速度衰减很快消失。谱形按音色取：吹得猛而短的几种集中在 60 Hz 以下（往上每倍频程 −12 dB），听着是闷闷的"咚"；
//!    「热气」的宽得多（26 Hz 以上每倍频程 −6 dB，300 Hz 以上才陡降），150–500 Hz 那一段的"呼——"才是听得见的热气。
//!    气流分 180 Hz 上下两段，上面那一段另有自己更急的阵阵起伏。吹在、哈在耳朵上的那些呼气基本只有气流：
//!    实录里它们 1–4 kHz 持续的气声比吸气低 20–35 dB（见 [`PUFF_HISS_DB`]）。
//! 5. **位置**。气声当作一个点声源，按 KU100 近场 HRIR 放在耳边（默认离耳 2 cm），带一点慢慢的晃动（模板是近耳处
//!    的谱，先除掉晃动范围内近耳 HRIR 的平均响应，放回耳边才正好是它）；贴耳时远耳
//!    再压低 9 dB（实录里近耳比远耳高 28–44 dB，点声源过 HRIR 只有 26–31 dB）；按「移动频率」不定时地在两口气
//!    之间换到另一只耳朵（从脸前或脑后绕过去）。
//! 6. **音色**（[`BlowTimbre`]）。每种音色是一个人、一种呼吸的方式：吸气 / 呼气各自的频谱、一轮里各段的长短、
//!    包络的形状、气流的强弱和频谱。「枕边」「喘息」「吹气」各按一段 KU100 实录标定，「轻柔」按一段贴耳的纯呼吸音，
//!    「热气」按一段贴耳的热气吐息录音，「鼻息」按一段贴耳的鼻息录音：
//!    - 热气：对着耳朵"哈——"。每分钟约 20 轮，吸气明亮（峰在 1.0 和 1.65 kHz）；呼气一半上下是哈在耳朵上的——
//!      只有一座又强又宽的气流的"山"（峰值前后各约 0.45 秒落 20 dB，比吸气的气声高 20 dB），几乎没有气声；
//!      其余的是有气声而没什么气流的；
//!    - 轻柔：纯粹的呼吸，没有吹气。每分钟约 9 轮，呼气的气声比吸气响，气流只比气声高 3 dB（别的三种 25–34 dB），
//!      每一口的长短差得很多（变异系数 43 %），长的那一口也响；
//!    - 枕边：慢而暗，每分钟约 8 轮，吸气的峰在 1 kHz，2 kHz 以上掉得很快；
//!    - 喘息：快而亮，连着呼吸时每分钟约 20 轮（时不时停一下），吸气短而响（峰在 1.1 和 1.8 kHz，2.6 kHz 以上才掉），紧接着呼气，
//!      呼气几乎全是打在耳朵上的气流（比气声高 34 dB，转折频率 64 Hz）；
//!    - 吹气：连着呼吸时每分钟约 18 轮（时不时停一下），吸气轻，然后一小口很强的气流吹在耳朵上（转折频率 67 Hz，
//!      往上掉得更陡）；这口气里几乎没有气声（持续的那部分比吸气低 26–33 dB），听到的是气流和零星的口水声；
//!    - 鼻息：闭着嘴用鼻子呼吸，每分钟约 7 轮。吸气短而轻（约 1.4 s）；呼气是一口 3–5 s 的长气，鼻孔里出来的气流
//!      平平稳稳地吹在耳朵上（一段"平顶"），气声里有几条很窄、不怎么动的共振（0.95、1.55、2.8 kHz），比用嘴呼吸亮；
//!      气流比气声高 36 dB（别的几段 20–34 dB），所以这种音色的气声比「音量」说的再低 10 dB。
//!    吸气的峰在 1–1.1 kHz 和 1.6–1.8 kHz 两处，和文献一致（Hanna 等 2018：吸气时声门大开，声道连着气管像一根
//!    长管，女声的共振在 1020、1490、1820 Hz；Werner 等 2024、Nakano 等 2008：换气声的主峰在 1.6–1.85 kHz）。
//!    「低沉」是把「枕边」的共振整体降到男声的位置（Hanna 等 2018：880 / 1020 ≈ 0.86）。
//! 8. **每一口自己的音色**。四段实录里，口与口之间主体（500 Hz–1.9 kHz）里各段的比例只差 1–2.5 dB，共振峰的位置几乎
//!    不动；陡降以上有多少"气"差得很多（5–10 dB），但该暗的地方始终是暗的。所以每一口从那两三种实录里真有的谱里挑一种
//!    （按各自出现的比例），再加一点平滑的偏移；偏多少跟「不规则」走。一口气之内音色慢慢地动（见第 3 条）。
//! 9. **口水声**。嘴唇分开、舌头离开上颚、口水的小泡破掉时的"嗒"：三段实录里每分钟几十下，成簇出现，每下 2–5 ms，
//!    是口腔的一个共振上的几个周期。这里是一个脉冲或一两毫秒的噪声打在一两个谐振器上，和气声在同一个位置过 HRIR。
//! 10. **环境底噪**。真的录音在两口气之间是房间和话筒的底噪，不是绝对的静音；两耳不相关，远耳里的气声和它差不多响
//!    （所以真录音两耳的相关很低：吸气 0.45，呼气 0.15 上下）。这里两耳各加一路很轻的噪声。
//! 7. **响度**。按气声的期望功率（各格的幅度² × 这个位置的 HRIR × 回放补偿 × K 加权 × 包络的平均）解析地算出
//!    增益：呼吸着的时候气声的响度 = 人声的目标响度 + 音量（dB）。气流在它之上，按「气流」滑块定比例（相对吸气的气声）；
//!    太响时自动收住，免得限制器把人声一起压低。

use super::breath_tpl::{self as tpl, Tpl, TPL_BINS};
use super::direct::{DirectRenderer, BASE_DELAY};
use super::dynamics::KWeight;
use super::filters::{Biquad, Fir, BUTTER_Q};
use super::params::{BlowTimbre, Params};
use super::rng::Rng;
use super::rotate::{self, Rotor};
use super::tables::{tables, Hrir, Tables};
use super::{db_to_lin, C, CTRL, CTRL_DT, FS, HEAD_A, NTAP, R_MIN};
use realfft::{num_complex::Complex32, ComplexToReal, RealFftPlanner};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

// ---------------------------------------------------------------- 气声的频谱

/// 气声按频谱合成：一帧 1024 个样本（46.875 Hz 一格），相邻两帧各重叠一半。每一帧各格的幅度就是这一口气的谱，
/// 相位随机——出来的是"谱正好是它"的噪声。比起白噪声过一串滤波器，想要什么样的谱就是什么样：共振之间的谷、
/// 陡降、陡降以上那一段暗的地方，都照实录里一口气的样子来。
const N_FFT: usize = 1024;
const HOP: usize = N_FFT / 2;
const NB: usize = N_FFT / 2 + 1;
/// 每种气（吸气 / 呼气）最多几种"一口气的谱"。
const N_TPL: usize = 3;
/// 一口气自己的那点偏移用几项余弦（150 Hz–6 kHz 的对数频率上）。
const N_EQ: usize = 5;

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
    /// 吸气、呼气的气声频谱：按参考录音量出来的细谱模板（近耳处的谱，见 [`super::breath_tpl`]），每种气几种
    /// "一口气的谱"，每一口挑一种；吸气和呼气谁响多少，两套模板自己带着。
    spec: [&'static [Tpl]; 2],
    /// 所有频率整体乘上这个数（「低沉」用）。
    scale: f32,
    /// 吸气、呼气各占一轮的比例，吸气后的停顿占多少（其余是呼气后的停顿）。
    frac: [f32; 2],
    gap1: f32,
    /// 吸气、呼气的包络。
    env: [EnvShape; 2],
    /// 气流：「气流」75 时比吸气的气声高 25 dB，再加这么多；转折频率（Hz）和 Q；再往上多一个一阶低通（Hz）。
    wind_db: f32,
    wind_fc: f32,
    wind_q: f32,
    wind_lp1: f32,
    /// 气流 180 Hz 以上那一段一阵一阵的程度（对数幅度上的标准差，奈培），和每一口"吹得准不准"差多少的倍数。
    wind_up: f32,
    aim: f32,
    /// 气流自己的包络（功率的 dB 随时间是一座"山"：直线起、直线落）：峰值在一口呼气的哪里（u），u = 0、u = 1 处比峰值
    /// 低多少 dB。None = 跟着气声的包络走（[`WIND_EXP`] 次方）。
    wind_env: Option<EnvShape>,
    /// 气声起伏的幅度倍数：[吸气, 呼气]。
    rough: [f32; 2],
    /// 连着呼吸几口就停一下：「不规则」50 时每一轮之后多停一会儿的概率（多停 0.5–2 轮那么久）。
    /// 「枕边」的实录一口接一口、很匀；「喘息」「吹气」的实录里四分之一的间隔明显更长。
    pause: f32,
    /// 口水声：「口水声」50 时每分钟几簇、共振频率的中位数（Hz，声源处；过了近耳的 HRIR 量出来约低三分之一）、
    /// 峰值比吸气气声的均方根高多少 dB（中位数，声源处）。
    click: (f32, f32, f32),
    /// 一口气的长短在口与口之间差多少的倍数：「轻柔」「热气」的实录里差得很多（变异系数 43–52 %，其余几段 15–18 %）。
    dur_vary: f32,
    /// 长的那一口响多少：时长每长 e 倍响这么多 dB，[吸气, 呼气]。
    dur_db: [f32; 2],
    /// 呼气里"只有气流、没有气声"的那种占多少（见 [`PUFF_HISS_DB`]）：「热气」的"哈——"是这样的。
    puff: f32,
    /// 一口气之内共振滑动、明暗漂移的倍数（见 [`GLIDE_OCT`]）。
    glide: f32,
    /// 这种音色的气声比「音量」说的再低多少 dB（气流不跟着低）。别的都是 0；「鼻息」的录音里气声本来就轻得多——
    /// 气流比气声高 36 dB（别的几段 20–34 dB），照「音量」的口径放出来，气声会比录音响 10 dB，听着发嘶。
    trim_db: f32,
}

/// 实录的中位包络。枕边：吸气慢慢起、中间最响、慢慢落，呼气起得快、前三分之一最响、拖一个长尾；
/// 喘息：两头陡、中间平；吹气：吸气越吸越响、戛然而止。
const ENV_PILLOW: [EnvShape; 2] = [EnvShape { up: 0.45, a: 20.4, p: 5.4, b: 22.0, q: 2.3, edge: [0.0, 0.0] }, EnvShape { up: 0.33, a: 18.7, p: 6.3, b: 19.8, q: 2.1, edge: [0.0, 0.0] }];
const ENV_PANT: [EnvShape; 2] = [EnvShape { up: 0.49, a: 18.8, p: 5.8, b: 21.1, q: 3.9, edge: [0.0, 0.0] }, EnvShape { up: 0.30, a: 13.8, p: 4.1, b: 15.5, q: 3.8, edge: [0.0, 0.0] }];
/// 轻柔：吸气慢慢地越吸越响、到头戛然而止；呼气是一个对称的鼓包（前一半渐起、后一半渐落）。两头只比峰值低 6 / 13 dB，
/// 再往外按直线落下去（吸气约 0.25 秒、呼气约 0.5 秒落到听不见）。
const ENV_SOFT: [EnvShape; 2] = [EnvShape { up: 0.57, a: 5.9, p: 1.5, b: 6.6, q: 7.0, edge: [320.0, 320.0] }, EnvShape { up: 0.56, a: 13.3, p: 2.5, b: 13.9, q: 2.1, edge: [250.0, 250.0] }];
/// 鼻息：吸气是轻轻的一小段；呼气的气声和气流一个形状，是一段"平顶"——十分之一的时间起来、平着走、最后五分之一
/// 落下去（录音里气声的包络和气流的相差 1–2 dB），两头再往外按直线落。
const ENV_NOSE: [EnvShape; 2] = [EnvShape { up: 0.5, a: 14.0, p: 2.0, b: 14.0, q: 2.5, edge: [450.0, 300.0] }, NOSE_FLAT];
const NOSE_FLAT: EnvShape = EnvShape { up: 0.45, a: 14.3, p: 5.2, b: 7.8, q: 4.0, edge: [100.0, 100.0] };
/// 鼻息的气流：同一段平顶，两头落得比气声快一点——气声收住的时候气流已经先没了（不然会被齐齐切掉一小截）。
const NOSE_WIND: EnvShape = EnvShape { up: 0.45, a: 14.3, p: 5.2, b: 7.8, q: 4.0, edge: [130.0, 140.0] };
const ENV_BLOW: [EnvShape; 2] = [EnvShape { up: 0.62, a: 20.0, p: 4.5, b: 21.0, q: 4.0, edge: [0.0, 0.0] }, EnvShape { up: 0.45, a: 16.0, p: 4.0, b: 18.0, q: 3.0, edge: [0.0, 0.0] }];
/// 热气：吸气、呼气的气声都是起得快、中间平、落得快，两头比峰值低 16–19 dB，再往外按直线落下去（呼气落得缓，
/// 好让气流那座"山"的两脚出得来）。
const ENV_HOT: [EnvShape; 2] = [EnvShape { up: 0.55, a: 15.8, p: 3.2, b: 18.7, q: 4.5, edge: [220.0, 260.0] }, EnvShape { up: 0.54, a: 17.2, p: 3.0, b: 17.6, q: 3.4, edge: [120.0, 120.0] }];

static TIMBRES: [Timbre; 7] = [
    // 枕边：每轮约 7.5 s，呼气比吸气长，风压集中在低频
    Timbre { spec: [&tpl::PILLOW_IN, &tpl::PILLOW_EX], scale: 1.0, frac: [0.27, 0.34], gap1: 0.17, env: ENV_PILLOW, wind_db: -9.4, wind_fc: 33.5, wind_q: 0.74, wind_lp1: 215.0, wind_up: 0.25, aim: 1.0, wind_env: None, rough: [1.0, 1.0], pause: 0.0, click: (8.0, 2000.0, 8.0), dur_vary: 1.40, dur_db: [2.0, 8.0], puff: 0.0, glide: 1.0, trim_db: 0.0 },
    // 喘息：连着呼吸时一轮约 3 s，吸气短、呼气长，风压的基准转折频率 53 Hz
    Timbre { spec: [&tpl::PANT_IN, &tpl::PANT_EX], scale: 1.0, frac: [0.29, 0.475], gap1: 0.09, env: ENV_PANT, wind_db: -4.4, wind_fc: 53.0, wind_q: 0.88, wind_lp1: 250.0, wind_up: 0.33, aim: 1.0, wind_env: None, rough: [1.06, 0.9], pause: 0.22, click: (14.0, 3800.0, 2.0), dur_vary: 2.0, dur_db: [2.0, 5.0], puff: 0.0, glide: 1.0, trim_db: 0.0 },
    // 吹气：连着呼吸时一轮约 3.3 s，送气时长分散，风压比喘息滚降更陡
    Timbre { spec: [&tpl::BLOW_IN, &tpl::BLOW_EX], scale: 1.0, frac: [0.285, 0.29], gap1: 0.22, env: ENV_BLOW, wind_db: 3.0, wind_fc: 53.0, wind_q: 0.91, wind_lp1: 110.0, wind_up: 0.50, aim: 1.0, wind_env: None, rough: [1.08, 1.0], pause: 0.28, click: (14.0, 3300.0, 2.0), dur_vary: 2.35, dur_db: [2.0, 4.0], puff: 0.0, glide: 1.0, trim_db: 0.0 },
    // 鼻息：闭着嘴用鼻子呼吸。一轮约 8.6 s：吸气短而轻（约 1.4 s），停一下，然后一口 3–5 s 的长呼气——鼻孔里出来的气流一直
    // 吹在耳朵上，是一段"平顶"（十分之一的时间起来、平着走、最后五分之一落下去）：41 Hz 以下平坦，往上先每倍频程 −12 dB，
    // 400 Hz 以上再陡（拟合误差 1.3 dB）。气声里有几条很窄、不怎么动的共振（0.95、1.55、2.8 kHz），比用嘴呼吸亮得多
    Timbre { spec: [&tpl::NOSE_IN, &tpl::NOSE_EX], scale: 1.0, frac: [0.24, 0.50], gap1: 0.17, env: ENV_NOSE, wind_db: 8.0, wind_fc: 40.6, wind_q: 0.40, wind_lp1: 409.0, wind_up: 0.25, aim: 0.4, wind_env: Some(NOSE_WIND), rough: [0.8, 0.8], pause: 0.0, click: (3.0, 3000.0, -8.0), dur_vary: 2.6, dur_db: [2.0, 4.0], puff: 0.0, glide: 0.4, trim_db: -10.0 },
    // 低沉：「枕边」的频谱整体降到男声的共振位置
    Timbre { spec: [&tpl::PILLOW_IN, &tpl::PILLOW_EX], scale: 0.86, frac: [0.27, 0.34], gap1: 0.17, env: ENV_PILLOW, wind_db: -9.4, wind_fc: 33.5, wind_q: 0.74, wind_lp1: 215.0, wind_up: 0.25, aim: 1.0, wind_env: None, rough: [1.0, 1.0], pause: 0.0, click: (8.0, 2000.0, 8.0), dur_vary: 1.40, dur_db: [2.0, 8.0], puff: 0.0, glide: 1.0, trim_db: 0.0 },
    // 轻柔：一轮约 6.5 s，吸气 1.5 s、停 0.4 s、呼气 2.8 s，每一口的长短差得很多；气流很轻（呼气时近耳 15–150 Hz
    // 只比 250 Hz–4 kHz 高 3 dB，别的几种是 25–34 dB），谱也平得多：73 Hz 以下平坦，往上每倍频程 −6 dB，400 Hz 以上才陡降
    Timbre { spec: [&tpl::SOFT_IN, &tpl::SOFT_EX], scale: 1.0, frac: [0.225, 0.45], gap1: 0.10, env: ENV_SOFT, wind_db: -17.0, wind_fc: 399.0, wind_q: 0.98, wind_lp1: 73.0, wind_up: 0.3, aim: 1.0, wind_env: None, rough: [0.65, 0.7], pause: 0.0, click: (8.0, 4200.0, 0.0), dur_vary: 2.5, dur_db: [6.0, 6.0], puff: 0.0, glide: 1.0, trim_db: 0.0 },
    // 热气：对着耳朵"哈——"。一轮约 3 s，吸气 1.0 s、停 0.3 s、呼气 1.2 s；气流又强又宽：26 Hz 以上每倍频程 −6 dB，
    // 300 Hz 以上才陡降（拟合误差 0.35 dB）——相对它自己的低频，150–500 Hz 比别的几种多 10 dB 上下，听得见的是这一段的
    // "呼——"，不只是闷闷的低频。气流的起落是一座山：峰值前后各约 0.45 秒落 20 dB
    Timbre { spec: [&tpl::HOT_IN, &tpl::HOT_EX], scale: 1.0, frac: [0.33, 0.50], gap1: 0.13, env: ENV_HOT, wind_db: -2.2, wind_fc: 244.0, wind_q: 0.92, wind_lp1: 26.0, wind_up: 0.5, aim: 1.0, wind_env: Some(EnvShape { up: 0.55, a: 30.0, p: 1.7, b: 21.0, q: 2.3, edge: [0.0, 0.0] }), rough: [1.0, 1.0], pause: 0.15, click: (12.0, 3500.0, 3.0), dur_vary: 2.7, dur_db: [4.0, 3.0], puff: 0.5, glide: 2.5, trim_db: 0.0 },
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

/// 各格的频率（Hz）。
#[inline]
fn bin_hz(k: usize) -> f32 {
    k as f32 * FS / N_FFT as f32
}

/// 模板在频率 `f` 处的声级（dB）：格与格之间线性插值，模板以外（12 kHz 以上）是暗的。
fn tpl_db(t: &Tpl, f: f32) -> f32 {
    let x = f * N_FFT as f32 / FS;
    if x < 0.0 || x >= (TPL_BINS - 1) as f32 {
        return -70.0;
    }
    let (i, fr) = (x as usize, x.fract());
    t.db[i] + (t.db[i + 1] - t.db[i]) * fr
}

/// 「明暗」和音色的频率倍数把输出的频率 `f` 对到模板上的哪个频率：1 kHz 以上那一段在对数频率上拉长 / 压短
///（最亮时 2 kHz 的陡降到 3.2 kHz，4.5–5.6 kHz 那一段出去到 10 kHz 以上），整体再除以 `scale`。
fn tpl_freq(f: f32, scale: f32, tone: f32) -> f32 {
    let f = f / scale;
    let k = tone_oct(tone);
    if f <= 1000.0 || k == 0.0 {
        return f;
    }
    1000.0 * 2f32.powf((f / 1000.0).log2() * 3.0 / (3.0 + k))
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
/// 主体（500 Hz–1.9 kHz）里各段的相对声级很稳，口与口之间只差 1–2.5 dB，共振峰的位置几乎不动；陡降以上有多少"气"
/// 差得很多（5–10 dB），但不是整片一起抬——陡降后面那道谷、5.6 kHz 以上始终是暗的，变的是陡降的位置和 4.5–5.6 kHz
/// 那一小段的高矮。所以这里不用滤波器去"调亮"（上一版在陡降以上加一个高搁架，连该暗的地方一起抬亮，听着像白噪声），
/// 而是每种气备两三种实录里真有的"一口气的谱"（见 [`super::breath_tpl`]），每一口挑一种，再加一点平滑的偏移：
/// `N_EQ` 项余弦，每项的标准差 [`EQ_SD`] dB（合起来约 2 dB）；主体的倾斜（高搁架）1 dB，低频那一头（低搁架）3 dB。
/// 以上是「不规则」50 时的数；「不规则」为 0 时每一口都用最常见的那一种、不加偏移。
const EQ_SD: f32 = 1.3;
const VAR_TILT: f32 = 1.0;
const VAR_LO: f32 = 3.0;
/// 响的那一口低频那一头相对少一点：这一口每响 1 dB，低搁架少这么多 dB（四段实录里，最响的三分之一那些口
/// 300–500 Hz 相对主体都比按平均谱做出来的低 2–5 dB——低频那点声音不怎么跟着气声涨）。
const LO_PER_DB: f32 = 0.5;
/// 相邻两口的那点偏移有多像。
const VAR_RHO: f32 = 0.6;
/// 一口气的偏移用到的随机量个数：各项余弦、高搁架、低搁架。
const N_VAR: usize = N_EQ + 2;

/// 只有气流的呼气。「热气」「吹气」的实录里，气流打在耳朵上的那些呼气（"哈——""呼——"）几乎没有持续的气声：
/// 1.1–1.9 kHz 按时间取中位数，比不带气流的那些口低 21–35 dB——张大嘴慢慢哈气，湍流声本来就小。上一版给每一口呼气
/// 都配了一层气声，比真实的高 15–30 dB，听着是一层"嘶——"的电流声。「吹气」的呼气模板本身就量得这么低；
/// 「热气」的实录里两种呼气都有（哈在耳朵上的、有气声而没什么气流的），按 [`Timbre::puff`] 的比例来：
/// 哈气的那种气声压低 [`PUFF_HISS_DB`]，另一种气流弱 [`PUFF_ELSE_DB`] 这么多 dB（均匀分布）。
const PUFF_HISS_DB: f32 = -30.0;
const PUFF_ELSE_DB: (f32, f32) = (-40.0, -8.0);
/// 一口气之内音色在动。五段实录里，一口吸气从头到尾 600 Hz–3.2 kHz 的重心移动的标准差 0.10–0.15 个八度（「热气」
/// 那段 0.35），往上往下都有——嘴形、舌位、离话筒的远近在一口气里都在变；谱钉死不动的噪声一听就是合成的。
/// 这里每一口随机取一个滑动量：整个谱在对数频率上从头到尾平移这么多个八度（标准差，「不规则」50 时），
/// 高频那一头的多少再漂 [`DRIFT_DB`] dB。
const GLIDE_OCT: f32 = 0.09;
const DRIFT_DB: f32 = 3.0;

/// 口水声 / 唇齿声：嘴唇分开、舌头离开上颚、口水的小泡破掉时的"嗒"。三段实录里都很多（「喘息」那段平均每分钟
/// 70 下、「枕边」46 下），成簇出现：一半是单独一下，其余连着几下到十几下，簇内相隔的中位数约 30 ms；一下只有 2–5 ms，
/// 是一个共振上的几个周期（实录的中位数 2.5 kHz，20 dB 的衰减 0.4–1.4 ms），近耳比远耳高约 19 dB——就在嘴的位置上。
/// 一簇里再多一下的概率（一簇不止一下时）。实录里一簇的中位数是 1–2 下；连着十来下、间隔又匀的一串听着像棘轮，
/// 这里取小一点（不止一下时平均再多 1.6 下）。
const CLICK_MORE: f32 = 0.62;
/// 一簇最多几下、排队最多几下、同时响的最多几下。
const CLICK_MAX: usize = 8;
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
/// 这里的"气声"按吸气的算（各音色再加自己的 `wind_db`）：吹气、哈气的呼气里没有多少气声可比。
fn air_ratio_db(air: f32) -> f32 {
    -5.0 + 0.4 * air.clamp(0.0, 100.0)
}
/// 气声响的那一口气流反而弱一点：这一口的气声每响 1 dB，气流少这么多 dB（三段实录里最响的三分之一那些呼气，
/// 150–300 Hz 相对主体比按平均做出来的低 5–7 dB——要么是对着耳朵吹，要么是张着嘴"哈"，两样此消彼长）。
const WIND_VS_LOUD: f32 = 0.6;
/// 气流的功率跟着气声包络的这个幂次走（实录：气声掉 18 dB 时气流掉约 13 dB；
/// 文献里风噪 ∝ 流速的 4–5 次方、湍流声 ∝ 流速的 6 次方，比值也是 0.7 上下）。
const WIND_EXP: f32 = 0.7;
/// 气流分上下两段（一阶分频）。「热气」那段实录里，气流 300 Hz–1.2 kHz 那一段比 25–120 Hz 更"一阵一阵"
///（包络的变异系数 0.62–0.73 对 0.53），和低的那一段只有一点联动（3–40 Hz 的起伏相关 0.15–0.2），相邻的高段之间
/// 联动多一些（0.3–0.5）。所以高的那一段另有自己的阵阵起伏（时间常数 30 ms，深浅按音色取）。
const WIND_XO: f32 = 180.0;
const WIND_UP_TAU: f32 = 0.03;
/// 气流的增益每 64 个样本算一次，中间按直线走；折线的拐角乘在很强的低频上会溅出一层每秒 750 下的宽带"滋滋"
///（比低频低 90 dB 上下，很轻，但那里本该什么都没有）。增益再过两个这个频率的一阶低通，拐角就圆了。
const WIND_SMOOTH_HZ: f32 = 300.0;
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
    /// 各种"一口气的谱"：[吸气, 呼气] × 几种 × 各格的幅度（声源处；「明暗」和音色的频率倍数已经算进去）。
    spec: Box<[[[f32; NB]; N_TPL]; 2]>,
    n_tpl: [usize; 2],
    share: [[f32; N_TPL]; 2],
    /// 一口气自己的那点偏移用的余弦（各项在各格上的值）。
    eq_basis: Box<[[f32; NB]; N_EQ]>,
    /// 基准位置到头中心的距离（米）。
    r0: f32,
    /// 平均每分钟换几次耳朵。
    moves: f32,
    /// 偏向哪一边（−1 左 … 1 右）。
    side: f32,
    /// 气声增益 1、基准位置、呼吸着的时候（吸气和呼气里响的那一路为主，吸气声按 50 算）两耳之和的 K 加权平均功率。
    p_unit: f32,
    /// 同样口径下吸气的气声（吸气声按 50 算）在近耳 250 Hz–4 kHz 的平均功率——气流按它定。
    p_mid: f32,
    /// 一口气流的参考包络功率（相对峰值），在配置阶段积分。
    m_ex: f32,
    /// 呼气时长独立于整轮节奏的对数标准差（不规则为 100 时）。
    exhale_jitter: f32,
    /// 离远了整体轻一点（线性）。
    trim: f32,
    /// 口水声；「口水声」为 0 时 None。
    mouth: Option<Mouth>,
    /// 吸气的气声在包络最高处的均方根（声源处，增益 1）：口水声的响度按它定。
    src_rms: f32,
    /// 环境底噪的幅度（增益 1 时每只耳朵）；「环境底噪」为 0 时是 0。
    room: f32,
    /// 是哪种音色。
    pub kind: BlowTimbre,
    /// 轮换：平均多少秒换一次（0 = 不轮换），和备好的那几份设置（见 [`super::rotate`]；备好的那几份自己不再带）。
    rotate_s: f32,
    pool: Vec<Arc<BreathSetup>>,
}

/// 口水声的设置：每秒几簇、整体响多少 dB、吸气之前来一簇的概率。
#[derive(Clone, Copy)]
struct Mouth {
    rate: f32,
    db: f32,
    pre: f32,
}

/// 算到第几格为止（16 kHz）：再往上没有气声。
const NB_TOP: usize = 342;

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
    /// 开着「轮换」时把要轮换的那几份设置也一起算好。
    pub fn new(p: &Params, playback: Option<&[f32]>) -> Option<BreathSetup> {
        let mut s = Self::one(p, playback)?;
        s.pool = rotate::blow_pool(p).iter().filter_map(|q| Self::one(q, playback)).map(Arc::new).collect();
        s.rotate_s = if s.pool.is_empty() { 0.0 } else { p.blow_rotate };
        Some(s)
    }

    /// 第 `i` 份：0 = 用户自己设的这一份，1… = 轮换用的。
    fn variant(self: &Arc<Self>, i: usize) -> &Arc<BreathSetup> {
        if i == 0 {
            self
        } else {
            self.pool.get(i - 1).unwrap_or(self)
        }
    }

    /// 一份设置（不带轮换）。
    fn one(p: &Params, playback: Option<&[f32]>) -> Option<BreathSetup> {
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
        // ---- 各种"一口气的谱"（声源处各格的幅度）
        let mut spec = Box::new([[[0f32; NB]; N_TPL]; 2]);
        let (mut n_tpl, mut share) = ([1usize; 2], [[0f32; N_TPL]; 2]);
        {
            let sets = &tb.spec;
        // 模板是近耳处的谱：除掉近耳 HRIR 的功率响应得到声源处的谱，之后按 HRIR 放回耳边正好是它。嘴不是钉在一个点上
        //（方位、高度、距离都在慢慢晃，见 `Breath::control`），HRIR 高频的谷跟着位置挪：只按基准位置去补，谷一挪开，
        // 补上去的那一截就成了 7–8.5 kHz 多出来的一条窄带（上一版比实录高 5–10 dB，到 8.5 kHz 又戛然而止）。
        // 这里按晃动的范围取平均（每一维三个点的高斯求积，共 27 个位置），再按 3 格平滑、最多补 15 dB
        let x = (p.blow_random / 100.0).clamp(0.0, 1.0);
        let fwd = RealFftPlanner::<f32>::new().plan_fft_forward(N_FFT);
        let (mut tin, mut tout) = (fwd.make_input_vec(), fwd.make_output_vec());
        let (mut href, mut htmp) = (Hrir::default(), Hrir::default());
        let mut pw = [0f32; NB_TOP];
        const GH: [(f32, f32); 3] = [(-1.224_744_9, 1.0 / 6.0), (0.0, 2.0 / 3.0), (1.224_744_9, 1.0 / 6.0)];
        for (za, wa) in GH {
            for (ze, we) in GH {
                for (zr, wr) in GH {
                    let az = (360.0 - EAR_AZ - 10.0 * x * za).rem_euclid(360.0);
                    let el = (12.0 * x * ze).clamp(-30.0, 30.0);
                    let r = (HEAD_A + 0.02 * (0.36 * x * zr).exp()).max(R_MIN);
                    tab.lookup3(az, el, r, &mut href, &mut htmp);
                    tin.fill(0.0);
                    tin[..NTAP].copy_from_slice(&href.h[1]);
                    if fwd.process(&mut tin, &mut tout).is_ok() {
                        for (a, c) in pw.iter_mut().zip(tout.iter()) {
                            *a += wa * we * wr * c.norm_sqr();
                        }
                    }
                }
            }
        }
        let (lo, hi) = ((500.0 * N_FFT as f32 / FS) as usize, (1900.0 * N_FFT as f32 / FS) as usize);
        let mean = pw[lo..=hi].iter().map(|v| 10.0 * v.max(1e-12).log10()).sum::<f32>() / (hi - lo + 1) as f32;
        let mut corr = [0f32; NB_TOP];
        for (k, c) in corr.iter_mut().enumerate() {
            let (a, b) = (k.max(2) - 1, (k + 1).min(NB_TOP - 1));
            *c = (10.0 * (pw[a..=b].iter().sum::<f32>() / (b - a + 1) as f32).max(1e-12).log10() - mean).clamp(-15.0, 15.0);
        }
        for kind in 0..2 {
            let set = sets[kind];
            n_tpl[kind] = set.len().clamp(1, N_TPL);
            let total: f32 = set.iter().take(N_TPL).map(|t| t.share).sum();
            for (v, t) in set.iter().take(N_TPL).enumerate() {
                share[kind][v] = t.share / total.max(1e-6);
                for k in 1..NB_TOP {
                    let db = tpl_db(t, tpl_freq(bin_hz(k), tb.scale, tone));
                    spec[kind][v][k] = if db <= -65.0 { 0.0 } else { db_to_lin(db - corr[k]) };
                }
            }
        }
        }
        let mut eq_basis = Box::new([[0f32; NB]; N_EQ]);
        let span = (6000f32 / 150.0).ln();
        for k in 1..NB {
            let u = ((bin_hz(k) / 150.0).ln() / span).clamp(0.0, 1.0);
            for (m, row) in eq_basis.iter_mut().enumerate() {
                row[k] = (PI * (m + 1) as f32 * u).cos();
            }
        }
        // ---- 期望功率。白噪声（方差 1）在各格上的幅度是 1、每格占功率 2 / N_FFT：各格幅度² 加起来再乘它
        let per_bin = 2.0 / N_FFT as f32;
        let mut pk = [0f32; 2];
        let (mut p_mid, mut p_src) = (0f32, 0f32);
        // 各种谱按实际用到的比例算（完全规律时只用最常见的那一种，见 `Breath::plan`）：「不规则」怎么调，响度都对
        let pick = (2.0 * (p.blow_random / 100.0).clamp(0.0, 1.0)).min(1.0);
        let mixw = |kind: usize, v: usize| pick * share[kind][v] + if v == 0 { 1.0 - pick } else { 0.0 };
        for k in 1..NB_TOP {
            let c = [0, 1].map(|kind: usize| (0..n_tpl[kind]).map(|v| mixw(kind, v) * spec[kind][v][k].powi(2)).sum::<f32>());
            if c[0] <= 0.0 && c[1] <= 0.0 {
                continue;
            }
            let f = bin_hz(k);
            let (near, far) = (fir_mag2(&h.h[1], f), fir_mag2(&h.h[0], f));
            let out = kw.mag2(f) * playback.map_or(1.0, |pb| fir_mag2(pb, f));
            p_src += c[0];
            for kind in 0..2 {
                pk[kind] += c[kind] * (near + far) * out;
            }
            if (250.0..=4000.0).contains(&f) {
                p_mid += c[0] * near;
            }
        }
        // 底噪：对数频率网格上的梯形积分（白噪声的单边功率谱密度是 2 / FS）
        const NF: usize = 120;
        let (f_lo, f_hi) = (40f32, 18_000f32);
        let step = (f_hi / f_lo).ln() / (NF - 1) as f32;
        let mut p_room = 0f32;
        let (room_hp, room_lp) = (Biquad::highpass(ROOM_HP, BUTTER_Q), Biquad::lowpass1(ROOM_LP));
        for i in 0..NF {
            let f = f_lo * (step * i as f32).exp();
            let w = f * step * if i == 0 || i == NF - 1 { 0.5 } else { 1.0 };
            let out = kw.mag2(f) * playback.map_or(1.0, |pb| fir_mag2(pb, f));
            // 滤过的那一路和原样的那一点点是同一个噪声，按复数相加
            let ((ar, ai), (br, bi)) = (room_hp.response(f), room_lp.response(f));
            let (re, im) = (ar * br - ai * bi + ROOM_AIR, ar * bi + ai * br);
            p_room += w * (re * re + im * im) * out;
        }
        let m = [tb.env[0].mean_power(), tb.env[1].mean_power()];
        // 吸气和呼气按时长加权，再按各自的功率加权：两路差不多响时就是平均，一路响得多时（「喘息」的吸气比呼气
        // 高 15 dB）以响的那一路为准——响度计的门限也是这样只算进响的那些
        // 只有气流的那些呼气里气声低得多：呼气这一路的平均功率按两种呼气的比例算
        let hiss_mix = tb.puff * 10f32.powf(PUFF_HISS_DB / 10.0) + (1.0 - tb.puff);
        let pw = [tb.frac[0] * pk[0] * m[0], tb.frac[1] * pk[1] * m[1] * hiss_mix];
        let p_unit = (pw[0] * pw[0] / tb.frac[0] + pw[1] * pw[1] / tb.frac[1]) / (pw[0] + pw[1]).max(1e-30) * per_bin;
        let p_mid = p_mid * m[0] * per_bin;
        // 逐口时长变化和吸气后退会降低门限内的气声响度。按三个种子、各十分钟的
        // 无风压渲染补偿气声，风压、口水声和底噪的标定保持不变。
        let random = (p.blow_random / 100.0).clamp(0.0, 1.0);
        let offset = match p.blow_timbre {
            BlowTimbre::Pillow | BlowTimbre::Deep => 3.0,
            BlowTimbre::Nose | BlowTimbre::Soft => 1.5,
            _ => 2.5,
        };
        let hiss = db_to_lin(offset * (2.0 * random).min(1.0) + tb.trim_db);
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
            random,
            air_db: (p.blow_air > 0.0).then(|| air_ratio_db(p.blow_air) + tb.wind_db),
            kind_gain: [inhale * hiss, hiss],
            spec,
            n_tpl,
            share,
            eq_basis,
            r0,
            moves: p.blow_move.max(0.0),
            side: (p.blow_side / 100.0).clamp(-1.0, 1.0),
            p_unit,
            mouth: (mouth > 0.0).then(|| Mouth { rate: tb.click.0 / 60.0 * mouth, db: 0.12 * (p.blow_mouth.clamp(0.0, 100.0) - 50.0), pre: (0.25 * mouth).min(0.5) }),
            src_rms: (p_src * per_bin).sqrt(),
            room: if p.blow_room > 0.0 { (p_unit * 10f32.powf(room_db / 10.0) / (2.0 * (p_room * 2.0 / FS).max(1e-30))).sqrt() } else { 0.0 },
            p_mid: p_mid.max(1e-30),
            exhale_jitter: match p.blow_timbre {
                BlowTimbre::Blow => 1.08,
                BlowTimbre::Pant => 0.65,
                BlowTimbre::Pillow | BlowTimbre::Deep => 0.38,
                _ => 0.16 * tb.dur_vary,
            },
            m_ex: tb.wind_env.map_or(m[1], |w| w.mean_power()),
            // 位置本身带来的响度变化已经归一掉（音量说的就是这个位置上的响度）；离远了只再轻一点点
            trim: db_to_lin(-7.0 * (cm / 2.0).max(1.0).log10()),
            kind: p.blow_timbre,
            rotate_s: 0.0,
            pool: Vec::new(),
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
        (BlowTimbre::Hot, false) => "热气",
        (BlowTimbre::Pillow, true) => "Pillow",
        (BlowTimbre::Pant, true) => "Panting",
        (BlowTimbre::Blow, true) => "Blowing",
        (BlowTimbre::Nose, true) => "Nose",
        (BlowTimbre::Deep, true) => "Deep",
        (BlowTimbre::Soft, true) => "Soft",
        (BlowTimbre::Hot, true) => "Hot breath",
    }
}

/// 写进文件转换完成说明里的一句话；呼吸音关着时是空串。
pub fn describe(p: &Params, english: bool) -> String {
    let Some(db) = p.blow_db() else { return String::new() };
    let name = timbre_name(p.blow_timbre, english);
    let rot = p.blow_rotate.max(rotate::MIN_ROTATE_S);
    if english {
        let rotate = if p.blow_rotate > 0.0 { format!("; changing the manner or the timbre about every {rot:.0} s, irregularly") } else { String::new() };
        format!("Breathing: {name}, {:.0} dB below the voice ({:.0} breaths/min, airflow {:.0}, inhale {:.0}, tone {:.0}, irregularity {:.0}, {:.1} cm from the ear, {:.1} ear changes/min, mouth sounds {:.0}, room tone {:.0}{rotate})", -db, p.blow_rate, p.blow_air, p.blow_inhale, p.blow_tone, p.blow_random, p.blow_dist, p.blow_move, p.blow_mouth, p.blow_room)
    } else {
        let rotate = if p.blow_rotate > 0.0 { format!("；大约每 {rot:.0} 秒换一次手法或音色，长短不定") } else { String::new() };
        format!("呼吸音：{name}，比人声低 {:.0} dB（每分钟 {:.0} 次，气流 {:.0}，吸气声 {:.0}，明暗 {:.0}，不规则 {:.0}，离耳 {:.1} cm，每分钟换耳 {:.1} 次，口水声 {:.0}，环境底噪 {:.0}{rotate}）", -db, p.blow_rate, p.blow_air, p.blow_inhale, p.blow_tone, p.blow_random, p.blow_dist, p.blow_move, p.blow_mouth, p.blow_room)
    }
}

// ---------------------------------------------------------------- 运行时

/// 呼出的气不一定整口都正对耳朵。独立记录风压的起点、收束程度和中途偏开的轨迹。
/// 这里只改变局部风压，口鼻发出的声音仍走连续的双耳传播路径。
#[derive(Clone, Copy, Default)]
struct Jet {
    delay: f32,
    focus: f32,
    miss_at: f32,
    miss_width: f32,
    miss_db: f32,
}

impl Jet {
    fn plan(rng: &mut Rng, irregularity: f32, duration: f32) -> Self {
        let x = (2.0 * irregularity).min(1.5);
        Self {
            delay: (rng.uniform(0.012, 0.065) * FS / duration).min(0.14) * x,
            focus: x * rng.uniform(-0.30, 0.42),
            miss_at: rng.uniform(0.27, 0.73),
            miss_width: rng.uniform(0.11, 0.29),
            miss_db: if rng.unit() < 0.43 { x * rng.uniform(6.0, 23.0) } else { 0.0 },
        }
    }

    /// 返回相对于标定功率的倍数。时间偏移在两端渐退，避免呼气收尾突然切断。
    fn power(self, u: f32, envelope: EnvShape, mean: f32, exponent: f32) -> f32 {
        let t = u.clamp(0.0, 1.0);
        let shifted = u - 4.0 * t * (1.0 - t) * self.delay;
        let mut db = envelope.db(shifted).max(-80.0) * (1.0 + self.focus);
        if self.miss_db > 0.0 {
            let d = ((u - self.miss_at) / self.miss_width).abs().min(1.0);
            db -= self.miss_db * (1.0 - d * d).powi(2);
        }
        (10f32.powf(db * 0.1) / mean).powf(exponent)
    }
}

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
    /// 这一口用哪一种"一口气的谱"，和它自己的那点偏移（各项余弦的系数，dB）；主体的倾斜（高搁架）和低频那一头
    ///（低搁架）的偏移（dB）。
    variant: usize,
    eq: [f32; N_EQ],
    tilt_db: f32,
    lo_db: f32,
    /// 这一口的气声另外低多少 dB（只有气流的那种呼气，见 [`PUFF_HISS_DB`]；其余是 0）。
    hiss_db: f32,
    /// 这一口从头到尾整个谱在对数频率上平移多少个八度，高频那一头再漂多少 dB。
    glide: f32,
    drift_db: f32,
    /// 气流这一口吹得准不准（dB），和这一口气流的转折频率、滤波器的功率增益。
    aim_db: f32,
    wind_fc: f32,
    wind_norm: f32,
    jet: Jet,
}

/// 一路气声（吸气一路、呼气一路：一口气的尾巴和下一口的开头可以叠在一起）。
struct Voice {
    kind: usize,
    /// 这一路自己的噪声源（和气流各用各的：一块里先算谁、分几次算，结果都一样）。
    rng: Rng,
    ev: Option<Ev>,
    pend: Option<Ev>,
    /// 这一口气的谱：各格的幅度。
    mag: [f32; NB],
    /// 重叠相加的缓冲，和读到了第几个样本（读满半帧就合成下一帧）。
    ola: [f32; N_FFT],
    ph: usize,
    lo: Biquad,
    hi: Biquad,
    ou: [f32; 4],
    /// 这个控制块开头 / 结尾的幅度。
    a0: f32,
    a1: f32,
    /// 这个控制块结尾的包络（dB，含这一口的深浅）；没声时远低于 [`ENV_FLOOR`]。
    e_db: f32,
}

impl Voice {
    fn new(kind: usize, s: &BreathSetup, seed: u64) -> Self {
        Voice { kind, rng: Rng::new(seed ^ (0x0042_5245_4154_4E30 + kind as u64)), ev: None, pend: None, mag: s.spec[kind][0], ola: [0.0; N_FFT], ph: HOP, lo: Biquad::default(), hi: Biquad::default(), ou: [0.0; 4], a0: 0.0, a1: 0.0, e_db: -200.0 }
    }

    #[inline]
    fn live(&self) -> bool {
        self.a0 != 0.0 || self.a1 != 0.0
    }

    /// 合成下一帧：各格的实部、虚部各是一个正态数乘这一格的幅度，逆变换回时域、加窗、和上一帧的后半帧相加。
    /// 窗是根号汉宁（前后两帧的窗的平方和是 1），所以出来的是方差不随时间变的噪声，谱就是 `mag`。
    /// `warp`：这一帧整个谱的频率乘上它（一口气之内共振在滑动，见 [`GLIDE_OCT`]；1 = 不动）。
    fn frame(&mut self, fft: &dyn ComplexToReal<f32>, spec: &mut [Complex32], out: &mut [f32], scratch: &mut [Complex32], win: &[f32; N_FFT], warp: f32) {
        self.ola.copy_within(HOP.., 0);
        self.ola[HOP..].fill(0.0);
        spec[0] = Complex32::new(0.0, 0.0);
        spec[NB - 1] = Complex32::new(0.0, 0.0);
        for k in 1..NB - 1 {
            let m = if warp == 1.0 {
                self.mag[k]
            } else {
                let x = k as f32 / warp;
                let i = x as usize;
                if i + 1 >= NB {
                    0.0
                } else {
                    self.mag[i] + (self.mag[i + 1] - self.mag[i]) * (x - i as f32)
                }
            };
            spec[k] = if m > 0.0 {
                let r = (-2.0 * self.rng.unit().max(1e-7).ln()).sqrt() * m;
                let (sn, cs) = (TAU * self.rng.unit()).sin_cos();
                Complex32::new(r * cs, r * sn)
            } else {
                Complex32::new(0.0, 0.0)
            };
        }
        if fft.process_with_scratch(spec, out, scratch).is_ok() {
            for (o, (v, w)) in self.ola.iter_mut().zip(out.iter().zip(win.iter())) {
                *o += v * w;
            }
        }
        self.ph = 0;
    }

    /// 时刻 `now`（样本）这一口气的谱该平移到哪（频率的倍数）。
    fn warp(&self, now: f64) -> f32 {
        match self.ev {
            Some(ev) if ev.glide != 0.0 => 2f32.powf(ev.glide * ((((now - ev.t0) / ev.dur as f64) as f32).clamp(0.0, 1.0) - 0.5)),
            _ => 1.0,
        }
    }

    #[inline]
    fn sample(&mut self, w: f32) -> f32 {
        let v = self.ola[self.ph];
        self.ph += 1;
        self.hi.process(self.lo.process(v)) * (self.a0 + (self.a1 - self.a0) * w)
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
    /// 分频用的一阶低通的状态；180 Hz 以上那一段自己的阵阵起伏，和它在这个控制块开头 / 结尾的倍数。
    xo: f32,
    up: f32,
    u0: f32,
    u1: f32,
    /// 两个增益各过两个一阶低通之后的值（见 [`WIND_SMOOTH_HZ`]），和这个控制块要不要算这一路。
    g: [f32; 2],
    us: [f32; 2],
    on: bool,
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
    /// 现在用的那一份设置：不轮换时就是 `root`，轮换时是它备好的几份之一。
    s: Arc<BreathSetup>,
    /// 用户设的那一份（带着轮换用的几份）。
    root: Arc<BreathSetup>,
    rot: Rotor,
    tab: &'static Tables,
    off: bool,
    pos: u64,
    /// 各用各的随机数：节律、噪声、起伏、位置——调一个滑块不会打乱别的。
    rng: Rng,
    rng_m: Rng,
    rng_p: Rng,
    rng_jet: Rng,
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
    // 头部的惯性让随机游走和呼吸带来的前后移动连续。
    pose: [f32; 3],
    lean: f32,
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
    up_a: f32,
    xo_c: f32,
    smooth_c: f32,
    /// 完全规律时"只有气流的呼气"按固定的间隔来：攒够 1 就来一口。
    puff_acc: f32,
    /// 按频谱合成气声用的逆变换和它的缓冲、窗。
    fft: Arc<dyn ComplexToReal<f32>>,
    fft_in: Vec<Complex32>,
    fft_out: Vec<f32>,
    fft_scratch: Vec<Complex32>,
    win: Box<[f32; N_FFT]>,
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
    /// 多少口呼气是"只有气流"的那种。
    pub n_puffs: u64,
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
        let wind = |e: u64| Wind { rng: Rng::new(seed ^ (0x0042_5245_4154_5730 + e)), hp: Biquad::highpass(WIND_HP, BUTTER_Q), lp: Biquad::lowpass(s.timbre.wind_fc, s.timbre.wind_q), lp1: Biquad::lowpass1(s.timbre.wind_lp1), gust: [0.0; 2], a0: 0.0, a1: 0.0, xo: 0.0, up: 0.0, u0: 1.0, u1: 1.0, g: [0.0; 2], us: [1.0; 2], on: false };
        let fft = RealFftPlanner::<f32>::new().plan_fft_inverse(N_FFT);
        let (fft_in, fft_out, fft_scratch) = (fft.make_input_vec(), fft.make_output_vec(), fft.make_scratch_vec());
        // 根号汉宁窗；逆变换不带 1/N，各格的方差又该是 N/2 倍，合起来再除以 √(2N)
        let mut win = Box::new([0f32; N_FFT]);
        for (n, w) in win.iter_mut().enumerate() {
            *w = (PI * n as f32 / N_FFT as f32).sin() / (2.0 * N_FFT as f32).sqrt();
        }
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
            rng_jet: Rng::new(seed ^ 0x4252_4541_5448_4A54),
            voices: [Voice::new(0, &s, seed), Voice::new(1, &s, seed)],
            next_cycle,
            ar_depth: 0.0,
            ar_scale: 0.0,
            side,
            mv: None,
            mv_acc,
            mv_thr: 1.0,
            wander: [0.0; 3],
            pose: [0.0; 3],
            lean: 0.0,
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
            up_a: ou_coef(WIND_UP_TAU),
            xo_c: 1.0 - (-2.0 * PI * WIND_XO / FS).exp(),
            smooth_c: 1.0 - (-2.0 * PI * WIND_SMOOTH_HZ / FS).exp(),
            puff_acc: 0.0,
            fft,
            fft_in,
            fft_out,
            fft_scratch,
            win,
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
            n_puffs: 0,
            rot: Rotor::new(seed, s.rotate_s),
            root: s.clone(),
            s,
        };
        b.set_playback(playback);
        b
    }

    /// 换一份设置（音频线程里调用，不分配内存）：节律、音色从下一口气起按新的来，音量慢慢跟过去。
    /// 轮换着的时候：换了音色就回到用户自己设的那一份重新开始（马上听到选的那种），只动了滑块就留在当前这一份上。
    pub fn set_setup(&mut self, s: Arc<BreathSetup>) {
        self.off = false;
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

    /// 现在是哪种音色（轮换时会变）。
    pub fn timbre(&self) -> BlowTimbre {
        self.s.kind
    }

    /// 轮换了几次。
    pub fn n_rotations(&self) -> u64 {
        self.rot.count
    }

    /// 其中换了音色的有几次（其余的只换了手法）。
    pub fn n_timbre_changes(&self) -> u64 {
        self.rot.kinds
    }

    /// 轮换：换成另一份设置。只换手法（音色不变）时多半不停，接着呼吸；换音色时停一下（换个姿势、喘口气），
    /// 有时很快，偶尔停得久。
    fn rotate(&mut self, now: f64) {
        let root = self.root.clone();
        let step = self.rot.next(now, root.pool.len(), |i| root.variant(i).kind.index());
        self.s = root.variant(step.idx).clone();
        let pause = self.rot.pause(step.gap, 1.2, 3.2);
        self.next_cycle = self.next_cycle.max(now + (pause * FS) as f64);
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
        // 时长的对数正态随机量按平均值 1 来取，减少「不规则」对平均频率的影响
        let dv = tb.dur_vary;
        let lim = dv.max(1.0).sqrt();
        let c = (0.26 * dv * x * self.ar_scale - 0.5 * (0.26 * dv * x).powi(2)).exp().clamp(0.6 / lim, 1.7 * lim);
        // 两口之间的节奏仍有关联，单口的吸气、送气长短各有变化。吹气的风压时长尤其分散。
        let jit = [0.25 * dv * x, s.exhale_jitter * x];
        let mut dur = [0f32; 2];
        for k in 0..2 {
            let d = tb.frac[k] * period * c * (jit[k] * self.rng.normal() - 0.5 * jit[k].powi(2)).exp() * if sigh { [1.45, 1.35][k] } else { 1.0 };
            dur[k] = d.clamp(DUR_LIM[k].0 / lim, DUR_LIM[k].1) / DUR_TRIM[k];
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
            // 这一口比"中等的一口"响多少（低频那一头、气流跟着它变）
            let louder = gain_db.clamp(-12.0, 12.0);
            let gain_db = (gain_db - 0.14 * var).clamp(-18.0, 9.0);
            let (u0, u1) = env.span();
            let d = dur[k] * FS;
            // 这一口呼气是不是"只有气流"的那种：完全规律时按固定的间隔来，否则按比例随机
            let (mut hiss_db, mut wind_off) = (0.0, 0.0);
            if k == 1 && tb.puff > 0.0 {
                let puff = if x > 0.0 {
                    self.rng.unit() < tb.puff
                } else {
                    self.puff_acc += tb.puff;
                    self.puff_acc >= 1.0
                };
                if puff {
                    self.puff_acc = (self.puff_acc - 1.0).max(0.0);
                    hiss_db = PUFF_HISS_DB;
                    self.n_puffs += 1;
                } else {
                    wind_off = if x > 0.0 { self.rng.uniform(PUFF_ELSE_DB.0, PUFF_ELSE_DB.1) } else { 0.5 * (PUFF_ELSE_DB.0 + PUFF_ELSE_DB.1) };
                }
            }
            let aim_db = ((14.0 * tb.aim * x * self.rng.normal()).clamp(-18.0 * tb.aim, 9.0) - WIND_VS_LOUD * louder).clamp(-28.0, 12.0) + wind_off;
            // 这一口气流的转折频率：吹得越强越高
            let wind_fc = (tb.wind_fc * 2f32.powf((s.air_db.unwrap_or(25.0) - 25.0 - tb.wind_db + aim_db) / WIND_FC_DB_PER_OCT)).clamp(0.55 * tb.wind_fc, 1.9 * tb.wind_fc);
            let (z, x2) = (self.var_ar[k], 2.0 * x);
            // 这一口用哪一种谱：完全规律时总是最常见的那一种，越不规则越按实录里各种的比例来
            let variant = if self.rng.unit() < x2.min(1.0) {
                let (u, mut acc, mut pick) = (self.rng.unit(), 0f32, 0);
                for v in 0..s.n_tpl[k] {
                    acc += s.share[k][v];
                    pick = v;
                    if u < acc {
                        break;
                    }
                }
                pick
            } else {
                0
            };
            let mut eq = [0f32; N_EQ];
            for (m, e) in eq.iter_mut().enumerate() {
                *e = (EQ_SD * x2 * z[m]).clamp(-4.0, 4.0);
            }
            let jet = if k == 1 { Jet::plan(&mut self.rng_jet, x, d) } else { Jet::default() };
            let ev = Ev {
                t0: t0s[k],
                dur: d,
                start: t0s[k] + (u0 * d) as f64,
                u_end: u1,
                env,
                gain_db,
                variant,
                eq,
                tilt_db: (VAR_TILT * x2 * z[N_EQ]).clamp(-4.0, 4.0),
                lo_db: (VAR_LO * x2 * z[N_EQ + 1] - LO_PER_DB * louder).clamp(-10.0, 10.0),
                hiss_db,
                glide: (GLIDE_OCT * tb.glide * x2 * self.rng.normal()).clamp(-0.6, 0.6),
                drift_db: (DRIFT_DB * tb.glide.sqrt() * x2 * self.rng.normal()).clamp(-9.0, 9.0),
                aim_db,
                wind_fc,
                // 即使当前关闭，用户也可能在这一口的中途打开气流。
                wind_norm: if k == 1 { wind_power(wind_fc, tb.wind_q, tb.wind_lp1).sqrt() } else { 1.0 },
                // 中途没吹准的那一下有多深，也跟这种音色"吹得准不准"走（鼻子贴着耳朵呼气，气流是稳的）
                jet: if k == 1 { Jet { miss_db: jet.miss_db * tb.aim.min(1.0), ..jet } } else { Jet::default() },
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
            let f1 = (f_base * (0.4 * r.normal()).exp()).clamp(600.0, 9000.0);
            let ck = Click {
                t: t as u64,
                amp: src * db_to_lin(level),
                f1,
                tau: r.uniform(0.12e-3, 0.6e-3),
                f2: (f1 * r.uniform(2.2, 4.2)).min(15_000.0),
                a2: if r.unit() < 0.5 { db_to_lin(r.uniform(-12.0, -3.0)) } else { 0.0 },
                burst: if r.unit() < 0.4 { 1 } else { r.uniform(24.0, 120.0) as u32 },
            };
            t += r.lognormal(0.055, 0.9).clamp(0.006, 0.4) as f64 * FS as f64;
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
            if self.rot.due(now) && !self.root.pool.is_empty() {
                // 该轮换了：先不排下一轮，等这一口呼完（气声和吹在耳朵上的气流都收住）再换
                if self.voices.iter().all(|v| !v.live()) && self.wind.iter().all(|w| !w.on) {
                    self.rotate(now);
                }
            } else {
                self.plan();
            }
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
                    // 这一口气的谱：挑中的那一种，乘上它自己的那点平滑的偏移
                    let src = &s.spec[v.kind][p.variant.min(N_TPL - 1)];
                    for (k, m) in v.mag.iter_mut().enumerate() {
                        *m = if src[k] > 0.0 {
                            let e: f32 = (0..N_EQ).map(|i| p.eq[i] * s.eq_basis[i][k]).sum();
                            src[k] * (0.115_129 * e).exp()
                        } else {
                            0.0
                        };
                    }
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
            v.a1 = s.kind_gain[v.kind] * 10f32.powf((v.e_db + ev.hiss_db) / 20.0) * (g - var).exp();
            // 气流小的时候低频相对留得多，后半口高频掉得更多；响的那一口整体亮一点
            let depth = (-e).clamp(0.0, 30.0);
            let (lo_fc, lo_k, hi_fc, hi_k) = TILT[v.kind];
            v.lo.retune(&shelf(lo_fc * s.timbre.scale, lo_k * depth + ev.lo_db, false));
            v.hi.retune(&shelf(hi_fc * s.timbre.scale, ev.tilt_db + ev.drift_db * (u.clamp(0.0, 1.0) - 0.5) - if u > ev.env.up { hi_k * depth } else { 0.0 }, true));
            any = true;
        }
        // 位置：贴着一只耳朵，带一点慢慢的晃动；换耳时从脸前（或脑后）绕过去，中间离远一点
        for (k, w) in self.wander.iter_mut().enumerate() {
            ou_step(w, self.wander_a[k], self.rng_p.normal());
            self.pose[k] += (1.0 - ou_coef(0.075)) * (*w - self.pose[k]);
        }
        // 吸气略退、送气靠近，约 160 ms 跟上呼吸。完全规律模式下保持原位置。
        let effort = |v: &Voice| db_to_lin(0.5 * v.e_db.min(0.0));
        let target = 0.36 * effort(&self.voices[0]) - 0.16 * effort(&self.voices[1]);
        self.lean += (1.0 - ou_coef(0.16)) * (target - self.lean);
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
        az = (az + 10.0 * x * self.pose[0]).rem_euclid(360.0);
        let el = (12.0 * x * self.pose[1]).clamp(-30.0, 30.0);
        // 换耳必须等一口气结束。短暂探到非偏好侧时略退开，避免一口重呼吸盖过常驻侧。
        // 居中、固定单侧、经过脸前或脑后时不增加距离。
        let away = if s.moves > 0.0 { (-s.side * az.to_radians().sin()).max(0.0) } else { 0.0 };
        let gap = (r - HEAD_A) * (x * (0.36 * self.pose[2] + self.lean)).exp();
        let r = (HEAD_A + gap + (s.r0 - HEAD_A).min(0.03) * 0.55 * away).max(R_MIN);
        // 气流：只有呼气有；吹到哪只耳朵、有多强看嘴离那只耳朵多远
        let ex = &self.voices[1];
        let mut wind_pow = 0f32;
        let (mut fc, mut norm) = (s.timbre.wind_fc, 1.0);
        if let (Some(air), Some(ev)) = (s.air_db, ex.ev) {
            // 看这一口的包络本身（不带它整体有多响）。气声是在包络落到 −60 dB 时收住的，气流跟着包络的 0.7 次方走，
            // 那时还剩不少：包络最后（和最初）的 15 dB 里让气流先淡出去（淡进来），不然会被齐齐切掉一小截
            let e = ex.e_db - ev.gain_db;
            if e > ENV_FLOOR {
                // 相对"平均的一口呼气"的气声功率（包络的平均已经算在 p_mid 里）。只跟着这一口气里包络的起落走，
                // 不跟这一口的气声整体有多响：实录里最响的那些口，低频相对气声反而低 5 dB 上下（气流大小另有"吹得准不准"管）
                let u = ((end - ev.t0) / ev.dur as f64) as f32;
                let (env, exp) = s.timbre.wind_env.map_or((ev.env, WIND_EXP), |w| (w, 1.0));
                let shape = ev.jet.power(u, env, s.m_ex, exp);
                let edge = ((e - ENV_FLOOR) / 15.0).min(1.0);
                wind_pow = s.p_mid * 10f32.powf((air + ev.aim_db) / 10.0) * shape * edge * edge;
                // 一口之内强风带宽略宽，气息消退时先收高频。小范围变化用带宽比近似修正功率。
                let width = 0.82 + 0.22 * shape.sqrt().min(1.2);
                (fc, norm) = (ev.wind_fc * width, ev.wind_norm * width.sqrt());
            }
        }
        let (sx, cy) = az.to_radians().sin_cos();
        let (se, ce) = el.to_radians().sin_cos();
        let (px, py, pz) = (r * sx * ce, r * cy * ce, r * se);
        let cap = db_to_lin(ref_lufs + WIND_CAP_DB);
        for (e, w) in self.wind.iter_mut().enumerate() {
            w.a0 = w.a1;
            w.u0 = w.u1;
            for (k, o) in w.gust.iter_mut().enumerate() {
                ou_step(o, self.gust_a[k], self.rng_m.normal());
            }
            ou_step(&mut w.up, self.up_a, self.rng_m.normal());
            let su = s.timbre.wind_up;
            w.u1 = (su * w.up - su * su).exp();
            // 这一路这一块算不算：增益还没落到底就接着算（平滑过的增益比折线晚一点点到 0）
            w.on = w.a0 != 0.0 || wind_pow > 0.0 || w.g[1] > 1e-9;
            if !w.on {
                w.g = [0.0; 2];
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
            } else {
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
                            if voice.ph >= HOP {
                                let warp = voice.warp((self.pos + k as u64) as f64);
                                voice.frame(&*self.fft, &mut self.fft_in, &mut self.fft_out, &mut self.fft_scratch, &self.win, warp);
                            }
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
            let (xo_c, sc) = (self.xo_c, self.smooth_c);
            for (e, w) in self.wind.iter_mut().enumerate() {
                if !w.on {
                    continue;
                }
                let d = if e == 0 { &mut self.dl } else { &mut self.dr };
                for (k, o) in d[..m].iter_mut().enumerate() {
                    let wk = (phase + k + 1) as f32 / CTRL as f32;
                    let x = (w.rng.unit() - 0.5) * SQRT_12;
                    let n = w.lp1.process(w.lp.process(w.hp.process(x)));
                    // 180 Hz 以下、以上两段：上面那一段另乘它自己的阵阵起伏
                    w.xo += xo_c * (n - w.xo);
                    // 两个增益（整体的、180 Hz 以上那一段的）在块内按直线走，再磨圆拐角
                    w.g[0] += sc * (w.a0 + (w.a1 - w.a0) * wk - w.g[0]);
                    w.g[1] += sc * (w.g[0] - w.g[1]);
                    w.us[0] += sc * (w.u0 + (w.u1 - w.u0) * wk - w.us[0]);
                    w.us[1] += sc * (w.us[0] - w.us[1]);
                    *o += w.g[1] * (w.xo + w.us[1] * (n - w.xo));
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
                // 「鼻息」的气声有意比「音量」说的低（见 `Timbre::trim_db`）
                let (got, want) = (crate::dsp::testsig::lufs(&l, &r), -16.0 + p.blow_db().unwrap() + timbre(t).trim_db);
                // 一口气里音色随气流的变化没有算进标定：拉得很亮 / 很暗时误差大一点
                // 「喘息」的吸气不到一秒，响度计 400 ms 一块，读数偏低 2 dB 上下（见下）
                let tol = if tone == 50.0 { 2.5 } else { 3.0 };
                assert!((got - want).abs() < tol, "{t:?} 明暗 {tone} 距离 {dist}：{got:.1} LUFS，应约为 {want:.1}");
            }
            // 默认的不规则程度：深浅慢慢起伏（一段时间响、一段时间轻），十分钟的读数换一个种子能差 2–4 dB，
            // 取三个种子的平均；一口气短于 1 秒时响度计（400 ms 一块）读数还会偏低 2 dB 上下（听起来并不更轻，所以不去补它）
            let p = Params { blow_side: 100.0, blow_timbre: t, blow_air: 0.0, ..pillow() };
            let got = (1..=3u64).map(|seed| {
                let (l, r, _) = render(&Params { seed, ..p.clone() }, 600.0, 4096);
                crate::dsp::testsig::lufs(&l, &r)
            });
            let (got, want) = (got.sum::<f32>() / 3.0, -16.0 + p.blow_db().unwrap() + timbre(t).trim_db);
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

    #[test]
    fn jet_can_pass_the_ear_mid_exhale_and_preserves_regular_mode() {
        let env = ENV_BLOW[1];
        let mean = env.mean_power();
        let mut rng = Rng::new(351);
        let steady = Jet::plan(&mut rng, 0.0, FS);
        for u in [0.0, 0.2, 0.5, 0.8, 1.0] {
            let reference = (10f32.powf(env.db(u) / 10.0) / mean).powf(WIND_EXP);
            assert!((steady.power(u, env, mean, WIND_EXP) - reference).abs() < 1e-5);
        }
        let mut dips = 0;
        for _ in 0..80 {
            let jet = Jet::plan(&mut rng, 0.5, FS);
            let straight = Jet { miss_db: 0.0, ..jet };
            let ratio = |u| jet.power(u, env, mean, WIND_EXP) / straight.power(u, env, mean, WIND_EXP);
            if ratio(jet.miss_at) < 0.5 {
                dips += 1;
                for side in [-1.0, 1.0] {
                    assert!((ratio(jet.miss_at + side * jet.miss_width) - 1.0).abs() < 1e-4);
                }
            }
        }
        assert!((15..55).contains(&dips));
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
            // 每段两个数：陡降以上（2.6–4.4 kHz）相对主体（600 Hz–1.8 kHz），主体里低的一半相对高的一半。按一条条谱线量
            //（旁瓣低）：用带通滤波器的话，比它高三四十 dB 的主体会从滤波器的裙边漏过来，把亮度的差别盖掉
            let lines = |c: &[f32], fs: &[f32]| 10.0 * (fs.iter().map(|&f| 10f32.powf(line_db(c, f) / 10.0)).sum::<f32>() / fs.len() as f32).log10();
            let mut rows: Vec<[f32; 2]> = Vec::new();
            for (c, &lv) in r.chunks_exact(seg).zip(&all) {
                if lv > top - 6.0 {
                    let body = lines(c, &[1000.0, 1200.0, 1400.0, 1600.0, 1800.0]);
                    rows.push([lines(c, &[2600.0, 2900.0, 3200.0, 3500.0, 3800.0, 4100.0, 4400.0]) - body, lines(c, &[550.0, 650.0, 750.0, 850.0]) - body]);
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
        // 完全规律时只剩一口气之内的那点变化（气流小的时候高频少、低频相对留得多）和半秒一段的估计误差
        assert!(regular.0 < 2.5 && regular.1 < 2.0, "完全规律时还差 {regular:?} dB");
        assert!((3.0..11.0).contains(&default.0), "默认时亮度差 {:.1} dB（实录 5–10）", default.0);
        assert!(default.1 < 3.6 && default.1 < 0.8 * default.0, "默认时主体里各段的比例差了 {:.1} dB（实录 1–2.5），亮度 {:.1} dB", default.1, default.0);
        // 「不规则」过了 50，各种谱已经按实录的比例在用，再往上只是每一口自己的那点偏移更大
        assert!(wild.0 > 1.1 * default.0, "不规则拉满时亮度差 {:.1} dB，默认 {:.1} dB", wild.0, default.0);
    }

    /// 一个频率上的功率（dB）：2048 点汉宁窗的单格 DFT，各帧平均。旁瓣低，隔壁的强频段漏不过来。
    fn line_db(x: &[f32], f: f32) -> f32 {
        const N: usize = 2048;
        let w = 2.0 * PI * f / FS;
        let (mut acc, mut frames) = (0f64, 0u32);
        for c in x.chunks_exact(N) {
            let (mut re, mut im) = (0f32, 0f32);
            for (n, &v) in c.iter().enumerate() {
                let h = 0.5 - 0.5 * (2.0 * PI * n as f32 / N as f32).cos();
                let (sn, cs) = (w * n as f32).sin_cos();
                re += v * h * cs;
                im -= v * h * sn;
            }
            acc += (re * re + im * im) as f64;
            frames += 1;
        }
        10.0 * (acc / frames.max(1) as f64).max(1e-30).log10() as f32
    }

    /// 气声的谱照实录里一口气的样子：共振之间有谷，陡降后面那道谷和再往上都是暗的，4.5–5.6 kHz 另有一小段——
    /// 不是一片"嘶嘶"的白噪声（上一版在陡降以上加高搁架，把该暗的地方一起抬亮了）。
    #[test]
    fn breath_noise_keeps_the_dark_parts_of_the_recorded_spectrum() {
        // 「热气」，完全规律（每一口都是最常见的那种谱），气流、口水声、底噪都关，贴右耳
        let p = Params { blow_side: 100.0, blow_air: 0.0, blow_random: 0.0, blow_mouth: 0.0, blow_room: 0.0, ..Params::default().blow_hot() };
        let (_, r, _) = render(&p, 60.0, 4096);
        let at = |f: f32| line_db(&r, f);
        let (peak1, valley, peak2, gap, band, top) = (at(1030.0), at(1270.0), at(1650.0), at(3800.0), at(4900.0), at(8000.0));
        assert!(peak1 - valley > 3.0 && peak2 - valley > 3.0, "1 kHz / 1.65 kHz 两个峰之间的谷只有 {:.1} / {:.1} dB", peak1 - valley, peak2 - valley);
        assert!(peak2 - gap > 28.0, "陡降后面那道谷只比主体低 {:.1} dB", peak2 - gap);
        assert!(band - gap > 8.0, "4.9 kHz 那一小段只比谷高 {:.1} dB", band - gap);
        assert!(peak2 - top > 38.0, "8 kHz 只比主体低 {:.1} dB", peak2 - top);
        // 嘴的位置在晃的时候（默认的「不规则」），高频也是一路往下掉的：7–8.5 kHz 没有多出来的一条窄带，
        // 8.5 kHz 也没有断崖（上一版只按一个位置的 HRIR 去补，那里比实录高 5–10 dB，然后戛然而止）
        for q in [Params::default().blow_pant(), Params::default().blow_ear(), Params::default().blow_hot()] {
            let p = Params { blow_side: 100.0, blow_air: 0.0, blow_mouth: 0.0, blow_room: 0.0, ..q };
            let (_, r, _) = render(&p, 120.0, 4096);
            let avg = |lo: f32| (0..6).map(|i| line_db(&r, lo + 100.0 * i as f32)).sum::<f32>() / 6.0;
            let (a, b, c, d) = (avg(5600.0), avg(6600.0), avg(7600.0), avg(8800.0));
            assert!(b < a - 1.0 && c < b && d < c, "{:?}：5.6 / 6.6 / 7.6 / 8.8 kHz = {a:.1} / {b:.1} / {c:.1} / {d:.1} dB，应当一路往下", p.blow_timbre);
            assert!(c - d < 20.0, "{:?}：7.6 → 8.8 kHz 掉了 {:.1} dB，像断崖", p.blow_timbre, c - d);
        }
    }

    /// 一块一块（64 个样本）地生成，同时记下每一块里是吸气还是呼气（以及这一口呼气压低了多少气声）。
    /// 返回右耳的样本和每块的标记：0 = 两口气之间，1 = 只有吸气，2 = 只有呼气，3 = 叠着；呼气时的 `hiss_db`。
    fn render_labelled(p: &Params, secs: f32) -> (Vec<f32>, Vec<(u8, f32)>, Breath) {
        let s = Arc::new(BreathSetup::new(p, None).expect("呼吸音没打开"));
        let mut b = Breath::new(s, p.seed, None);
        b.prime_gain(-16.0);
        let blocks = (secs * FS) as usize / CTRL;
        let (mut out, mut lab) = (Vec::with_capacity(blocks * CTRL), Vec::with_capacity(blocks));
        let (mut l, mut r) = ([0f32; CTRL], [0f32; CTRL]);
        for _ in 0..blocks {
            l.fill(0.0);
            r.fill(0.0);
            b.render_add(-16.0, &mut l, &mut r);
            out.extend_from_slice(&r);
            let k = b.voices[0].ev.is_some() as u8 + 2 * b.voices[1].ev.is_some() as u8;
            lab.push((k, b.voices[1].ev.map_or(0.0, |e| e.hiss_db)));
        }
        (out, lab, b)
    }

    /// `x` 过 `lo`–`hi` 的带通之后，标记满足 `pick` 的那些块的平均功率（dB）。
    fn band_where(x: &[f32], lab: &[(u8, f32)], lo: f32, hi: f32, pick: impl Fn((u8, f32)) -> bool) -> f32 {
        let (mut a, mut b) = ([Biquad::highpass(lo, BUTTER_Q); 2], [Biquad::lowpass(hi, BUTTER_Q); 2]);
        let (mut acc, mut n) = (0f64, 0usize);
        for (c, &lb) in x.chunks_exact(CTRL).zip(lab) {
            let on = pick(lb);
            for &v in c {
                let y = a.iter_mut().chain(b.iter_mut()).fold(v, |y, f| f.process(y));
                if on {
                    acc += (y * y) as f64;
                    n += 1;
                }
            }
        }
        assert!(n > 4800, "只有 {n} 个样本");
        10.0 * (acc / n as f64).max(1e-30).log10() as f32
    }

    /// 吹气、哈气的呼气是气流，不是气声。实录里气流打在耳朵上的那些呼气，1–4 kHz 持续的气声比吸气低 20–35 dB
    ///（按时间取中位数；取平均会把零星的口水声算成一层"嘶"——上一版就是这样多出一层电流声的）。
    #[test]
    fn blowing_and_hot_breath_exhales_are_airflow_not_hiss() {
        // 「吹气」：每一口呼气都是这样
        let p = Params { blow_side: 100.0, blow_mouth: 0.0, blow_room: 0.0, ..Params::default().blow_ear() };
        let (r, lab, _) = render_labelled(&p, 120.0);
        let (hiss_in, hiss_ex) = (band_where(&r, &lab, 1000.0, 4000.0, |l| l.0 == 1), band_where(&r, &lab, 1000.0, 4000.0, |l| l.0 == 2));
        let flow_ex = band_where(&r, &lab, 20.0, 150.0, |l| l.0 == 2);
        assert!(hiss_in - hiss_ex > 18.0, "吹气：呼气时 1–4 kHz 只比吸气低 {:.1} dB", hiss_in - hiss_ex);
        assert!(flow_ex - hiss_ex > 40.0, "吹气：呼气时气流只比 1–4 kHz 高 {:.1} dB", flow_ex - hiss_ex);
        // 「热气」：一半上下是哈在耳朵上的（只有气流），其余的有气声而没什么气流
        let p = Params { blow_side: 100.0, blow_mouth: 0.0, blow_room: 0.0, ..Params::default().blow_hot() };
        let (r, lab, b) = render_labelled(&p, 600.0);
        let share = b.n_puffs as f32 / b.n_breaths as f32;
        assert!((0.38..0.62).contains(&share), "热气：{} 轮里 {} 口只有气流", b.n_breaths, b.n_puffs);
        let puff = |l: (u8, f32)| l.0 == 2 && l.1 < -1.0;
        let other = |l: (u8, f32)| l.0 == 2 && l.1 > -1.0;
        let (hiss_puff, hiss_other) = (band_where(&r, &lab, 1000.0, 4000.0, puff), band_where(&r, &lab, 1000.0, 4000.0, other));
        let (flow_puff, flow_other) = (band_where(&r, &lab, 20.0, 150.0, puff), band_where(&r, &lab, 20.0, 150.0, other));
        assert!(hiss_other - hiss_puff > 10.0, "热气：哈气的那种 1–4 kHz 只比另一种低 {:.1} dB", hiss_other - hiss_puff);
        assert!(flow_puff - flow_other > 8.0, "热气：哈气的那种气流只比另一种强 {:.1} dB", flow_puff - flow_other);
        // 完全规律时一口隔一口
        let (_, _, b) = render_labelled(&Params { blow_random: 0.0, ..p.clone() }, 120.0);
        assert!((2 * b.n_puffs as i64 - b.n_breaths as i64).abs() <= 1, "完全规律：{} 轮里 {} 口只有气流", b.n_breaths, b.n_puffs);
        // 别的音色没有这种呼气
        let (_, _, b) = render_labelled(&Params { blow_side: 100.0, ..Params::default().blow_pant() }, 60.0);
        assert_eq!(b.n_puffs, 0);
    }

    /// 鼻息照录音：呼气比吸气长得多，是一口平稳的气流，比气声高得多；气声里有几条窄的共振（0.95、2.8 kHz）。
    #[test]
    fn nose_breathing_is_a_long_steady_airflow_with_narrow_resonances() {
        let p = Params { blow_side: 100.0, blow_mouth: 0.0, blow_room: 0.0, ..Params::default().blow_nose() };
        assert!(p.blow_timbre == BlowTimbre::Nose && p.blow_rate == 7.0);
        let (r, lab, b) = render_labelled(&p, 300.0);
        assert_eq!(b.n_puffs, 0);
        // 呼气那一路响着的时间是吸气的两倍以上
        let (n_in, n_ex) = (lab.iter().filter(|l| l.0 == 1).count() as f32, lab.iter().filter(|l| l.0 == 2).count() as f32);
        assert!(n_ex > 2.0 * n_in, "呼气 {n_ex} 块，吸气 {n_in} 块");
        // 呼气时气流（20–150 Hz）比气声（900 Hz–3.3 kHz）高得多：录音里 36 dB，这里气流太强时会被收住一些
        let (flow, hiss) = (band_where(&r, &lab, 20.0, 150.0, |l| l.0 == 2), band_where(&r, &lab, 900.0, 3300.0, |l| l.0 == 2));
        assert!(flow - hiss > 24.0, "呼气时气流只比气声高 {:.1} dB", flow - hiss);
        // 气流是平稳的一段：一口呼气中间那一半里，0.1 秒一段的低频功率起伏不大（不是一座山）
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut start = None;
        for (i, l) in lab.iter().enumerate() {
            match (l.0 & 2 != 0, start) {
                (true, None) => start = Some(i),
                (false, Some(a)) => {
                    spans.push((a, i));
                    start = None;
                }
                _ => {}
            }
        }
        let mut flat = Vec::new();
        for &(a, c) in spans.iter().filter(|s| s.1 - s.0 > 1500) {
            let n = c - a;
            // 这一路从淡入算起到淡出为止；u = 0…1 大约是中间的一半，再取它的中段
            let (lo, hi) = ((a + n * 2 / 5) * CTRL, (a + n * 3 / 5) * CTRL);
            let seg: Vec<f32> = r[lo..hi].chunks_exact(4800).map(|x| band_db(x, 20.0, 150.0)).collect();
            let (mn, mx) = seg.iter().fold((f32::MAX, f32::MIN), |(u, v), &x| (u.min(x), v.max(x)));
            flat.push(mx - mn);
        }
        flat.sort_by(|a, b| a.total_cmp(b));
        assert!(flat.len() > 10 && flat[flat.len() / 2] < 9.0, "{} 口呼气，中段低频起伏的中位数 {:.1} dB", flat.len(), flat[flat.len() / 2]);
        // 窄的共振：关掉气流，只看呼气的气声
        let (r, lab, _) = render_labelled(&Params { blow_air: 0.0, ..p.clone() }, 300.0);
        let ex: Vec<f32> = r.chunks_exact(CTRL).zip(&lab).filter(|(_, l)| l.0 == 2).flat_map(|(c, _)| c.iter().copied()).collect();
        let at = |f: f32| 10.0 * ((-1..=1).map(|i| 10f32.powf(line_db(&ex, f + 50.0 * i as f32) / 10.0)).sum::<f32>() / 3.0).log10();
        let (p1, v1, v3a, p3, v3b) = (at(950.0), at(1300.0), at(2200.0), at(2800.0), at(3400.0));
        assert!(p1 - v1 > 5.0, "0.95 kHz 的峰只比 1.3 kHz 的谷高 {:.1} dB", p1 - v1);
        assert!(p3 - v3a > 6.0 && p3 - v3b > 6.0, "2.8 kHz 的峰只比两边高 {:.1} / {:.1} dB", p3 - v3a, p3 - v3b);
        // 别的音色的气声不压低，只有鼻息压 10 dB
        for t in BlowTimbre::ALL {
            assert_eq!(timbre(t).trim_db, if t == BlowTimbre::Nose { -10.0 } else { 0.0 });
        }
    }

    /// 一口气之内音色在动：整个谱在对数频率上慢慢平移（实录里一口吸气从头到尾重心移动的标准差 0.10–0.15 个八度）。
    /// 完全规律时不动。
    #[test]
    fn resonances_glide_inside_a_breath() {
        let glides = |random: f32| {
            let p = Params { blow_random: random, blow_rate: 20.0, ..pillow() };
            let s = Arc::new(BreathSetup::new(&p, None).unwrap());
            let mut b = Breath::new(s, 5, None);
            b.prime_gain(-16.0);
            let (mut l, mut r) = (vec![0f32; 4800], vec![0f32; 4800]);
            let mut g: Vec<f32> = Vec::new();
            for _ in 0..3000 {
                b.render_add(-16.0, &mut l, &mut r);
                if let Some(ev) = b.voices[0].ev {
                    if g.last() != Some(&ev.glide) {
                        g.push(ev.glide);
                    }
                }
            }
            g
        };
        assert!(glides(0.0).iter().all(|&g| g == 0.0));
        let g = glides(50.0);
        let sd = (g.iter().map(|v| v * v).sum::<f32>() / g.len() as f32).sqrt();
        assert!(g.len() > 40 && (0.05..0.16).contains(&sd), "{} 口气，滑动的标准差 {sd:.3} 个八度", g.len());
        assert!(g.iter().any(|&v| v > 0.03) && g.iter().any(|&v| v < -0.03), "应当往上往下都有");
        // 平移真的作用在合成出来的噪声上：只有 4.7 kHz 上下几格有能量的谱，乘 √2 之后能量到了 6.6 kHz
        let p = pillow();
        let s = Arc::new(BreathSetup::new(&p, None).unwrap());
        let b = Breath::new(s.clone(), 1, None);
        let mut v = Voice::new(0, &s, 1);
        v.mag = [0.0; NB];
        v.mag[99..=101].fill(1.0);
        let fft = RealFftPlanner::<f32>::new().plan_fft_inverse(N_FFT);
        let (mut fi, mut fo, mut fs) = (fft.make_input_vec(), fft.make_output_vec(), fft.make_scratch_vec());
        let mut out = Vec::new();
        for _ in 0..200 {
            v.frame(&*fft, &mut fi, &mut fo, &mut fs, &b.win, std::f32::consts::SQRT_2);
            out.extend_from_slice(&v.ola[..HOP]);
        }
        let (at_old, at_new) = (line_db(&out, 100.0 * FS / N_FFT as f32), line_db(&out, 141.4 * FS / N_FFT as f32));
        assert!(at_new - at_old > 30.0, "平移之后 6.6 kHz 只比 4.7 kHz 高 {:.1} dB", at_new - at_old);
        // 时刻到平移量：一口气的开头是 2^(−滑动量/2)，结尾是 2^(+滑动量/2)
        let ev = Ev { t0: 1000.0, dur: 48_000.0, start: 0.0, u_end: 1.0, env: ENV_PILLOW[0], gain_db: 0.0, variant: 0, eq: [0.0; N_EQ], tilt_db: 0.0, lo_db: 0.0, hiss_db: 0.0, glide: 0.2, drift_db: 0.0, aim_db: 0.0, wind_fc: 50.0, wind_norm: 1.0, jet: Jet::default() };
        v.ev = Some(ev);
        assert!((v.warp(1000.0) - 2f32.powf(-0.1)).abs() < 1e-4 && (v.warp(49_000.0) - 2f32.powf(0.1)).abs() < 1e-4 && (v.warp(25_000.0) - 1.0).abs() < 1e-4);
    }

    /// 「热气」的气流又强又宽：相对它自己的低频，150–450 Hz 比「喘息」多得多——听得见的"呼——"在这一段。
    #[test]
    fn hot_breath_airflow_reaches_the_audible_low_mids() {
        let spread = |q: Params| {
            // 只留呼气；音量调低，离"太强时收住"远
            let p = Params { blow_side: 100.0, blow_inhale: 0.0, blow_random: 0.0, blow_mouth: 0.0, blow_room: 0.0, blow_level: 25.0, ..q };
            let (l, r, _) = render(&p, 60.0, 4096);
            assert!(band_db(&r, 20.0, 90.0) - band_db(&l, 20.0, 90.0) > 25.0, "气流应当只在近耳");
            band_db(&r, 150.0, 450.0) - band_db(&r, 20.0, 90.0)
        };
        let (hot, pant) = (spread(Params::default().blow_hot()), spread(Params::default().blow_pant()));
        assert!(hot > pant + 5.0, "150–450 Hz 相对 20–90 Hz：热气 {hot:.1} dB，喘息 {pant:.1} dB");
        assert!(hot > -14.0, "热气的 150–450 Hz 只有低频的 {hot:.1} dB");
    }

    /// 口水声：很短、成簇、和气声在同一只耳朵；滑块为 0 时没有，越大越多。
    #[test]
    fn mouth_sounds_are_short_clicks_at_the_mouth() {
        // 吸气声、气流都关掉，只留口水声：输出里只有一下一下的"嗒"
        let quiet = Params { blow_side: 100.0, blow_air: 0.0, blow_inhale: 0.0, blow_rate: 6.0, ..pillow() };
        let count = |mouth: f32| {
            // 四个种子平均：一次十分钟只有一百来簇，偶尔会偏出两成
            let mut tot = 0;
            for seed in 1..=4 {
                let (_, _, b) = render(&Params { blow_mouth: mouth, seed, ..quiet.clone() }, 600.0, 4096);
                tot += b.n_clicks;
            }
            tot / 4
        };
        let (none, some, many) = (count(0.0), count(50.0), count(100.0));
        assert_eq!(none, 0);
        // 「枕边」50 时每分钟约 8 簇（吸气前还常有一簇）、一簇平均两下多
        assert!((120..400).contains(&some), "十分钟 {some} 下");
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
        let (l2, _, _) = render(&Params { blow_room: 80.0, ..base.clone() }, 9.0, 4096);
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

    /// 开着轮换渲染 `secs` 秒（每次 0.1 秒）：返回两耳的样本、每 0.1 秒是哪种音色和已经换了几次、发生器。
    fn render_rotating(p: &Params, secs: f32) -> (Vec<f32>, Vec<f32>, Vec<(BlowTimbre, u64)>, Breath) {
        let mut b = Breath::new(Arc::new(BreathSetup::new(p, None).expect("呼吸音没打开")), p.seed, None);
        b.prime_gain(-16.0);
        let n = (secs * FS) as usize;
        let (mut l, mut r, mut kinds) = (vec![0f32; n], vec![0f32; n], Vec::new());
        for (cl, cr) in l.chunks_mut(4800).zip(r.chunks_mut(4800)) {
            b.render_add(-16.0, cl, cr);
            kinds.push((b.timbre(), b.n_rotations()));
        }
        (l, r, kinds, b)
    }

    #[test]
    fn rotation_moves_between_timbres_and_manners_at_irregular_times() {
        let p = Params { blow_rotate: 20.0, ..Params::default().blow_pillow() };
        assert!(describe(&p, false).contains("大约每 20 秒换一次手法或音色，长短不定") && describe(&p, true).contains("about every 20 s"));
        assert!(!describe(&Params { blow_rotate: 0.0, ..p.clone() }, false).contains("换一次手法"));
        let (l, r, kinds, b) = render_rotating(&p, 600.0);
        // 从用户自己设的那一种开始
        assert_eq!(kinds[0], (BlowTimbre::Pillow, 0));
        // 十分钟、大约 20 秒一换（每次还要等一口气呼完，有的还要停一下）：二十来次，其中一部分只换手法、音色不变
        let (n, nt) = (b.n_rotations(), b.n_timbre_changes());
        assert!((14..=36).contains(&n) && nt >= 8 && nt + 2 <= n, "换了 {n} 次，其中换音色 {nt} 次");
        // 每一段的长短差得多：有只做几秒、十来秒的，也有做半分钟以上的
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
        // 七种音色大多轮到了，但不是平均分的：用得最多的那一种比用得最少的（轮到了的）久一倍以上
        let time = |t: BlowTimbre| kinds.iter().filter(|k| k.0 == t).count();
        let used: Vec<usize> = BlowTimbre::ALL.iter().map(|&t| time(t)).filter(|&v| v > 0).collect();
        assert!(used.len() >= 5 && used.iter().max().unwrap() > &(2 * used.iter().min().unwrap()), "{used:?}");
        // 一直在呼吸，响度还在各种音色单独放的范围里
        assert!(b.n_breaths > 80);
        let lu = crate::dsp::testsig::lufs(&l, &r);
        assert!((-36.0..-24.0).contains(&lu), "{lu:.1} LUFS");
        // 不开轮换：一直是自己设的那一种
        let (_, _, kinds, b) = render_rotating(&Params { blow_rotate: 0.0, ..p.clone() }, 60.0);
        assert!(b.n_rotations() == 0 && kinds.iter().all(|&k| k == (BlowTimbre::Pillow, 0)));
    }

    #[test]
    fn rotation_starts_from_your_own_settings_and_is_repeatable() {
        let p = Params { blow_rotate: 120.0, ..Params::default().blow_pillow() };
        // 第一段就是用户自己设的那一份：开不开轮换，换之前逐样本相同
        let (a, _, _) = render(&p, 20.0, 480);
        let (b, _, _) = render(&Params { blow_rotate: 0.0, ..p.clone() }, 20.0, 480);
        assert!(a == b);
        // 结果与每次给多长无关，跟着随机种子走
        let fast = Params { blow_rotate: 10.0, ..p.clone() };
        let (a, ar, x) = render(&fast, 60.0, 480);
        let (b, br, _) = render(&fast, 60.0, 7919);
        assert!(x.n_rotations() >= 2 && a == b && ar == br);
        let (c, _, _) = render(&Params { seed: 5, ..fast }, 60.0, 480);
        assert!(a != c);
    }

    #[test]
    fn rotation_changes_between_breaths_and_follows_the_sliders() {
        let p = Params { blow_rotate: 10.0, ..pillow() };
        let mut b = Breath::new(Arc::new(BreathSetup::new(&p, None).unwrap()), 3, None);
        b.prime_gain(-16.0);
        let (mut l, mut r) = (vec![0f32; 480], vec![0f32; 480]);
        // 换的那一刻没有声音（等上一口呼完才换）。换完静多久：换了音色的都要停一下，有快有慢；只换手法的多半接着呼吸
        let (mut after, mut open): (Vec<(bool, usize)>, Option<(bool, usize)>) = (Vec::new(), None);
        let mut was_silent = true;
        for i in 0..30000 {
            let (n0, t0) = (b.n_rotations(), b.n_timbre_changes());
            l.fill(0.0);
            r.fill(0.0);
            b.render_add(-16.0, &mut l, &mut r);
            let silent = l.iter().chain(&r).all(|v| v.abs() < 1e-5);
            if b.n_rotations() != n0 {
                // 换之前那一口已经完全收住；换了音色的还要停一下，只换手法的可以马上接下一口
                assert!(was_silent && (silent || b.n_timbre_changes() == t0), "第 {i} 块换的时候还有声音");
                after.extend(open.take());
                open = Some((b.n_timbre_changes() != t0, 0));
            } else if let Some((timbre, quiet)) = open {
                if silent {
                    open = Some((timbre, quiet + 1));
                } else {
                    after.push((timbre, quiet));
                    open = None;
                }
            }
            // 气流收尾时还有一点 −100 dB 上下的余量
            was_silent = l.iter().chain(&r).all(|v| v.abs() < 1e-4);
        }
        let gaps = |timbre: bool| after.iter().filter(|v| v.0 == timbre).map(|v| v.1 as f32 * 0.01).collect::<Vec<f32>>();
        let (new, kept) = (gaps(true), gaps(false));
        let (lo, hi) = new.iter().fold((f32::MAX, 0f32), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(new.len() >= 10 && kept.len() >= 3, "{} {}", new.len(), kept.len());
        assert!(lo >= 0.25 && lo < 1.3 && hi > 3.3 && hi < 9.0, "换音色后静了 {lo:.2}…{hi:.2} 秒");
        // 只换手法的多半接着呼吸：静的时间的中位数比换了音色的短得多（拿两边各自最短的那一次比的话，结果要看这一套
        // 随机序列的运气——换音色后最短可以只停 0.25 秒）
        let med = |v: &[f32]| {
            let mut s = v.to_vec();
            s.sort_by(|a, b| a.total_cmp(b));
            s[s.len() / 2]
        };
        assert!(med(&kept) < 0.6 * med(&new), "只换手法后静了 {kept:?}，换音色后的中位数 {:.2} 秒", med(&new));
        // 轮换到别的音色上时只动滑块：留在这一种上；换了音色：回到自己选的那一种重新开始
        while b.timbre() == BlowTimbre::Pillow {
            b.render_add(-16.0, &mut l, &mut r);
        }
        let (at, n) = (b.timbre(), b.n_rotations());
        b.set_setup(Arc::new(BreathSetup::new(&Params { blow_air: 30.0, blow_level: 70.0, ..p.clone() }, None).unwrap()));
        assert!(b.timbre() == at && b.n_rotations() == n);
        let hot = Arc::new(BreathSetup::new(&Params { blow_timbre: BlowTimbre::Hot, ..p.clone() }, None).unwrap());
        b.set_setup(hot.clone());
        assert_eq!(b.timbre(), BlowTimbre::Hot);
        // 同一份设置再给一次（引擎每次同步都会给）：什么都不变
        for _ in 0..30000 {
            b.render_add(-16.0, &mut l, &mut r);
            if b.timbre() != BlowTimbre::Hot {
                break;
            }
        }
        let at = b.timbre();
        assert_ne!(at, BlowTimbre::Hot);
        b.set_setup(hot);
        assert_eq!(b.timbre(), at);
        // 关掉轮换：回到自己设的那一种，不再换
        b.set_setup(Arc::new(BreathSetup::new(&Params { blow_timbre: BlowTimbre::Hot, blow_rotate: 0.0, ..p.clone() }, None).unwrap()));
        let n = b.n_rotations();
        for _ in 0..6000 {
            b.render_add(-16.0, &mut l, &mut r);
        }
        assert!(b.timbre() == BlowTimbre::Hot && b.n_rotations() == n);
    }
}
