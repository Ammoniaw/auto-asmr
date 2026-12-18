//! 所有可调参数。实时模式和文件模式共用；界面上每个滑块对应这里的一个字段。

use super::{db_to_lin, EAR_R, HEAD_A, R_MAX, R_MIN};
use serde::{Deserialize, Serialize};

/// 降噪强度的最大值：取这个值（或更大）表示不设上限，降到最干净。
pub const DENOISE_MAX_DB: f32 = 100.0;

/// 掏耳预设文件转换的目标响度（LUFS）：能量集中在低频，K 加权的响度读数偏低、峰值却很高，所以比人声的 −16 低。
/// 两段 KU100 掏耳实录是 −18.3 和 −20.8 LUFS（峰值已经削顶）。
pub const EARCLEAN_LUFS: f32 = -20.0;
/// 掏耳预设实时 / 试听的目标响度：实时的自动响度按"有声音时的平均"来拉，一下一下的摩擦声实际会比目标高 3–5 LU，
/// 所以定得再低一些，实际落在 −19 LUFS 上下，限制器不用压太多。
pub const EARCLEAN_LIVE_LUFS: f32 = -23.0;
/// 三份枕边呼吸参考整轨响度中位约 −26 LUFS。
pub const BREATH_LUFS: f32 = -26.0;
/// 听歌预设的目标响度：流媒体平台通行的 −14 LUFS（Spotify 的 Normal 档等；AES TD1008 按专辑归一化时最响的曲目也是 −14）。
/// 听歌时它是"上限"：原声比它轻就保持原声的响度，比它响才压到它（见 [`Params::level_match`]）。
pub const MUSIC_LUFS: f32 = -14.0;

/// 左右移动的方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionMode {
    /// 慢速穿梭：贴左耳停一会儿 → 慢慢移到右耳 → 停 → 移回，节奏规律、带一点随机。
    Sweep,
    /// 随机走位：停留多久、去哪一侧、落在耳边 / 侧前 / 侧后都随机。
    Random,
    /// 绕头转圈。
    Orbit,
    /// 固定在一个位置。
    Static,
    /// 手动：位置由用户在位置图上拖动决定，没有任何自动移动（穿梭、忽远忽近、自动上下、晃动都停掉）。
    Manual,
}

/// 换边时从哪里绕。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Via {
    Front,
    Back,
    Alternate,
    Random,
}

/// 呼吸音（自动生成）的音色：一个人、一种呼吸的方式（气声的频谱、一轮里各段的长短、气流的强弱）。
/// 各种音色的来历见 [`crate::dsp::breath`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlowTimbre {
    /// 枕边：慢而暗的枕边呼吸（按 KU100 实录标定；女声，吸气的峰在 1 kHz）。
    Pillow,
    /// 喘息：快而亮，吸气短而响，紧接着一口气流很足的呼气（按 KU100 实录标定）。
    Pant,
    /// 吹气：吸气轻，然后一小口很强的气流吹在耳朵上（按 KU100 实录标定）。
    Blow,
    /// 鼻息：闭着嘴用鼻子呼吸——吸气短而轻，呼气是一口长而平稳的气流吹在耳朵上，带一点细细的鼻音；气声比别的音色轻
    ///（按一段贴耳的鼻息录音标定）。
    Nose,
    /// 低沉：把「枕边」的共振整体降到男声的位置。
    Deep,
    /// 轻柔：纯粹的呼吸，没有吹气——气声为主，气流很轻，每一口的长短差得多（按一段贴耳的纯呼吸音标定）。
    Soft,
    /// 热气：对着耳朵“哈——”，气流又强又宽（听得见“呼——”的热气），吸气明亮（按一段贴耳的热气吐息录音标定）。
    Hot,
}

impl BlowTimbre {
    pub const ALL: [BlowTimbre; 7] = [BlowTimbre::Pillow, BlowTimbre::Pant, BlowTimbre::Blow, BlowTimbre::Nose, BlowTimbre::Deep, BlowTimbre::Soft, BlowTimbre::Hot];

    /// 在 [`BlowTimbre::ALL`] 里的序号。
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&t| t == self).unwrap_or(0)
    }
}

/// 自动掏耳用的工具：摩擦声的频谱、颗粒的多少、耳内低频的样子、常用的手法。各种工具的来历见 [`crate::dsp::earpick`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PickTool {
    /// 棉签：连续的、软的摩擦声，带耳道共鸣和隆隆的耳内低频（按 KU100 实录标定）。
    Swab,
    /// 挖耳勺：一下一下的刮，颗粒多而脆，每刮一下一个约 37 Hz 的闷响（按 KU100 实录标定）。
    Scoop,
    /// 手指：堵着耳道口揉，很暗、很连续，3 kHz 以上几乎没有（按 KU100 实录里这种声音标定）。
    Finger,
    /// 绒毛棒（梵天）：柔而匀，几乎没有颗粒（按 KU100 实录里这种声音标定）。
    Puff,
    /// 毛刷：亮、"沙沙"的，高频和摩擦声一起起落（按 KU100 实录里这种声音标定）。
    Brush,
}

impl PickTool {
    pub const ALL: [PickTool; 5] = [PickTool::Swab, PickTool::Scoop, PickTool::Finger, PickTool::Puff, PickTool::Brush];

    /// 在 [`PickTool::ALL`] 里的序号。
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&t| t == self).unwrap_or(0)
    }
}

/// 回放端补偿。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Playback {
    /// 通用扩散场补偿（KU100 CDFC）。
    Diffuse,
    /// 不补偿：KU100 原机音色，和真实 KU100 录音一样。
    Native,
    /// 按耳机型号补偿（TH Köln 在同一个 KU100 上实测），值为型号名。
    Headphone(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
    // ---- 贴耳感
    /// 贴耳时嘴到头中心的距离（米）。0.105 = 离耳约 1.7 cm。
    pub ear_dist: f32,
    /// 贴耳时远耳额外压低多少 dB（单耳独占感，0 = 纯物理）。
    pub isolation_db: f32,
    /// 贴耳时近耳的临场感 / 空气感，dB。
    pub presence_db: f32,
    /// 近耳音色用 KU100 实测标定的校正曲线（高频更收）。
    pub ku100_eq: bool,
    /// 贴耳时近耳 5 kHz 附近压低多少 dB（更"暗"的音色）。
    pub dark_db: f32,
    /// 凑近时两耳共同的低频温暖感，dB。
    pub warmth_db: f32,
    /// 贴耳时只给近耳加的低频，dB。
    pub ear_warmth_db: f32,
    /// 贴耳时远耳 320 Hz 以下再压低多少 dB。
    pub far_lf_cut_db: f32,
    /// 气声增强：贴耳时嗓音里轻的送气声 / 气息（2.5 kHz 以上）最多提高多少 dB；响的齿音不提。0 = 关闭。
    pub breath_db: f32,
    /// 近距离正面、侧前方也保留的气声增强比例（0–1）。从头中心 20 cm 到 65 cm 逐渐退去；0 = 只在贴耳时增强。
    pub breath_reach: f32,
    /// 气流扑耳：送气时气流扑到贴着的那只耳朵上的低频脉冲（50–130 Hz，由嗓音自己的送气声导出）。0 = 关闭，1 = 标准。
    pub puff: f32,
    /// 呼吸去闷：低中频相对中频突出时，最多压低 180 Hz 附近多少 dB。
    pub breath_deboom_db: f32,
    /// 薄声补偿，0–1。按非周期性活动声的频谱补充气流、柔化过亮的气声。
    pub breath_tone: f32,
    /// 耳甲共鸣：贴耳时近耳 4.3 kHz 的耳甲腔共振，dB。0 = 关闭。
    pub concha_db: f32,
    /// 嘴的大小（厘米）：嘴是约 2 cm 宽的开口而不是一个点，贴耳时耳廓的窄谷被平均变浅。0 = 点声源。
    pub mouth_cm: f32,
    /// 贴耳时远耳 6 kHz 以上再压低多少 dB（近处声源在远耳的高频头影比球头模型深）。0 = 关闭。
    pub far_shadow_db: f32,
    /// 贴耳轻声：凑到耳边时嗓音均衡成"放轻声音"（同 `soft_voice`，但只在贴耳时），退开时恢复。0 = 关闭。
    pub soft_near: f32,
    /// 耳廓选择："KU100" = 人工头自己的耳廓；"A"、"B"… = 真人耳廓（HUTUBS 实测，挑最像自己耳朵的那只）。
    pub pinna: String,

    // ---- 入耳（掏耳）：声源贴到耳朵上之后再伸进耳道。`inear_cm` 为 0 时这一组全部不起作用
    /// 入耳深度（厘米）：贴到耳朵上之后最深伸进耳道多少；0 = 不进耳道（关闭）。
    pub inear_cm: f32,
    /// 进出节奏：有声音时，一次"伸进去—退出来"大约几秒。
    pub inear_period: f32,
    /// 进出的随机程度（0 = 节奏和深浅固定，1 = 都随机）。
    pub inear_random: f32,
    /// 耳道共鸣：伸进耳道后，物体与话筒（鼓膜）之间那段耳道的共振峰，dB；伸得越深共振越高（约 3 → 11 kHz）。0 = 关闭。
    pub canal_db: f32,
    /// 耳内低频：伸进耳道时摩擦 / 触碰在耳道里形成的低频压力（25–170 Hz 的隆隆声），由输入自己的包络导出。0 = 关闭，1 = 标准。
    pub rumble: f32,
    /// 堵耳闷感：伸进耳道时近耳 2.5 kHz 以上压低多少 dB。0 = 关闭。
    pub muffle_db: f32,

    // ---- 左右移动
    pub mode: MotionMode,
    /// 每只耳朵边停留多少秒。
    pub hold_s: f32,
    /// 从一只耳朵移到另一只耳朵用多少秒。
    pub move_s: f32,
    /// 时长和落点的随机程度（0 = 完全规律，1 = 很不规律）。
    pub randomness: f32,
    /// 换边时改成"先退远再凑近"的概率。
    pub approach: f32,
    /// 随机走位：停在正前方（两耳听到的差不多）的比例。0.08 = 原来的比例。
    pub front: f32,
    pub via: Via,
    /// 贴耳的方位角（90 = 正侧方，100 = 略靠后）。
    pub ear_angle: f32,
    /// 穿过中间时离头中心的距离（米）。
    pub pass_dist: f32,
    /// 环绕模式：一圈的秒数、半径（米）。
    pub orbit_period: f32,
    pub orbit_radius: f32,
    /// 固定模式的方位角（0 前 90 右 180 后 270 左）。
    pub static_az: f32,
    /// 响度随位置变化的程度：1 = 物理真实，0 = 处处一样响。
    pub level_follow: f32,
    /// 手动模式的位置：方位角（度）、到头中心的距离（米）、高度（度，以耳朵为支点，含义同 `height`）。
    pub manual_az: f32,
    pub manual_dist: f32,
    pub manual_tilt: f32,

    // ---- 忽远忽近
    /// 随机凑近 / 退开的幅度（0 = 关闭）。
    pub sway: f32,
    /// 说话时一次凑近—退开的大致秒数。
    pub sway_period: f32,
    /// 凑近 / 退开的随机程度（0 = 固定节奏和深浅，1 = 时长和深浅都随机）。
    pub sway_random: f32,
    /// 跟着说话音量：声音大时往后让、轻声时更贴近（0 = 关闭）。
    pub sway_follow: f32,
    /// 退开时耳边音量保留物理衰减的比例。
    pub sway_level: f32,
    /// 停顿时动作的速度（相对说话时）；1 = 一直在动。
    pub pause_motion: f32,
    /// 穿梭时等待一组呼吸后的低电平间隙再换边。
    pub breath_pause_switch: bool,
    /// 自然晃动幅度倍数（1 约 1.2 cm）。
    pub micro: f32,

    // ---- 上下
    /// 高度：嘴相对耳朵向上（正）/ 向下（负）偏多少度，离耳朵的距离不变；0 = 与耳朵齐平。
    pub height: f32,
    /// 自动上下的幅度（度）：嘴在耳朵上方 / 下方之间慢慢换位置；0 = 关闭。
    pub updown: f32,
    /// 自动上下：说话时一个来回的大致秒数。
    pub updown_period: f32,
    /// 自动上下的随机程度（0 = 节奏和高低固定，1 = 时长和高低都随机）。
    pub updown_random: f32,
    /// 换耳时改成"从头顶绕过去"的概率（0 = 只从前 / 后绕，1 = 每次都从头顶绕）。
    pub over_top: f32,

    // ---- 房间与回放
    /// KU100 实测真实房间。
    pub room: bool,
    /// 房间声电平偏移，dB。
    pub wet_db: f32,
    /// 让原录音持续的环境底声留在固定双耳声场，人声仍按设定走位。
    pub static_ambience: bool,
    pub playback: Playback,

    // ---- 人声处理
    /// 输入降噪（RNNoise）。
    pub denoise: bool,
    /// 降噪强度，0–100：底噪最多压低多少 dB；[`DENOISE_MAX_DB`]（100）= 不设上限。
    /// 界面上是一个 0–100 的滑条，拖到 0 就是关闭（`denoise` 置为 false）。
    pub denoise_db: f32,
    /// 去齿音最多压低多少 dB（0 = 关闭）。
    pub deess_db: f32,
    /// 强辅音柔化：只在约 5 kHz 的频带突出且较响时局部衰减，dB；0 = 关闭。
    #[serde(default)] // 旧文件没有这项时仍关闭，避免给听歌或掏耳加上人声处理。
    pub sharp_soften_db: f32,
    /// 轻声化（ANSI S3.5 说话力度均衡），0 = 关闭。
    pub soft_voice: f32,

    // ---- 听歌（音乐）：默认都是"关"，这时输出和加入这一组之前逐样本相同
    /// 立体声宽度（度）：0 = 关，立体声输入先合成单声道，当成一个声源。大于 0 时左右声道各当一个声源，放在声源位置
    /// 的两侧、各偏一半（60 = 左声道在左前 30°、右声道在右前 30°，像面前的一对音箱），并跟着移动方式一起走。
    /// 只对"一个立体声输入"起作用；多音频合成、左右双人里每个声音仍是一个声源（左右声道混在一起）。
    pub stereo_width: f32,
    /// 音色校正，0–1：声源固定在一个位置时（固定 / 手动摆位 / 多音频合成的各自固定），把这个方向、距离和房间带来的
    /// 整体音色偏差（两耳平均的频谱）均衡掉，两耳之间的差别原样保留。0 = 关闭；移动的方式不起作用。
    pub tone: f32,
    /// 低切（Hz）：输入端高通的转折频率。40 = 人声（去掉喷麦和低频噪声）；听歌时调低，保留最低的那一段低音。
    pub lowcut_hz: f32,
    /// 房间声低切（Hz）：房间声里这个频率以下的不要（送进房间之前先过高通），低音只留干净的直达声。0 = 关闭。
    /// 实测房间的反射在 300 Hz 以下会和直达声互相抵消、叠加，低音忽强忽弱；人声的低频少，听不出来，音乐很明显。
    pub room_lowcut_hz: f32,

    // ---- 输出
    /// 自动响度（实时模式：慢速把输出拉到目标响度；文件模式总是精确归一化）。
    pub auto_level: bool,
    /// 目标响度 LUFS。
    pub target_lufs: f32,
    /// 和原声一样响：自动响度不再把音量拉到固定的目标响度，而是让输出和输入一样响（音乐自己的强弱起伏原样保留）；
    /// 原声比目标响度还响时才压到目标响度。文件转换同理：目标响度取"原声的响度"和"目标响度"里较低的那个。
    pub level_match: bool,
    /// 实时和试听的主音频增益（dB），不影响单独生成的背景音、呼吸音和自动掏耳。
    pub out_gain_db: f32,
    /// 真峰值上限 dBTP。
    pub ceiling_db: f32,
    /// 随机种子（换一个就换一套走位）。
    pub seed: u64,

    // ---- 背景音（实时生成的雨声，见 [`crate::dsp::rain`]；音量为 0 时关闭，人声不受影响）
    /// 背景音音量，0–100：0 = 关闭；1–100 对应雨声比人声的目标响度低 40 … 0 dB（见 [`Params::bg_db`]）。
    pub bg_level: f32,
    /// 雨量，0–100：毛毛雨（0.3 mm/h）… 暴雨（60 mm/h），对数刻度。雨越大，大雨滴越多、越密、越低沉。
    pub rain: f32,
    /// 雨从哪边来：−100 = 都在左边，0 = 四周均匀，100 = 都在右边。
    pub bg_pan: f32,
    /// 包围感，0–100：0 = 只从一个方向来，100 = 从四面八方来。
    pub bg_width: f32,
    /// 流动，0–100：雨声的重心绕着头慢慢转（8D 环绕）；0 = 不动，50 = 和参考的 8D 雨声一样，100 = 更明显。
    pub bg_flow: f32,
    /// 隔窗，0–100：0 = 站在雨里，100 = 关着窗在屋里听（高频被墙和玻璃挡掉）。
    pub bg_indoor: f32,
    /// 落地声，0–100：身边地上雨点"噗"的一声有多明显；0 = 没有，60 ≈ 参考的 8D 雨声，每格 0.2 dB。
    /// 屋檐滴水的响度也跟着它。（字段名沿用第一版的"近处雨滴"，老的配置文件照样能读。）
    pub rain_near: f32,
    /// 屋檐滴水，0–100：0 = 没有；越大滴得越快、滴水的地方越多（最多 3 处）。
    pub rain_drip: f32,
    /// 雷声，0–100：0 = 没有（默认）；越大雷越近、越频繁、越响（1 ≈ 4 分钟一次、8 km 外，100 ≈ 25 秒、1.5 km）。
    pub bg_thunder: f32,

    // ---- 呼吸音（实时生成的耳边呼吸 / 吹气，见 [`crate::dsp::breath`]；音量为 0 时关闭，人声不受影响）
    /// 呼吸音音量，0–100：0 = 关闭；1–100 对应气声比人声的目标响度低 40 … 0 dB（见 [`Params::blow_db`]）。
    pub blow_level: f32,
    /// 音色：嘴形 / 嗓子。
    pub blow_timbre: BlowTimbre,
    /// 呼吸频率（次/分）：连着呼吸时一分钟几次，一吸一呼算一次。8 = 枕边呼吸的实录，平静时的自然呼吸是 12–16，
    /// 喘息 / 吹气的实录是 18–20（这两种音色时不时还会停一下）。
    pub blow_rate: f32,
    /// 气流，0–100：呼气时气流直接吹到耳朵上的低频"呼呼"声有多强。0 = 没有，75 ≈ 参考实录，100 = 实录里最强的那些。
    pub blow_air: f32,
    /// 吸气声，0–100：0 = 吸气没有声音（只剩一下一下的吹气），50 = 和参考实录一样，100 = 比它响 10 dB。
    pub blow_inhale: f32,
    /// 明暗，0–100：50 = 这种音色本来的样子，往 0 更闷，往 100 更亮、更"嘶"。
    pub blow_tone: f32,
    /// 不规则，0–100：每一口的长短、深浅、停顿、吹得准不准、换耳朵的时机有多随机。0 = 像节拍器，50 ≈ 参考实录。
    pub blow_random: f32,
    /// 离耳距离（厘米）：嘴离耳朵多远。越近两耳差别越大、气流越足。
    pub blow_dist: f32,
    /// 移动频率（次/分）：平均每分钟换几次耳朵（不定时，在两口气之间换）；0 = 不换。
    pub blow_move: f32,
    /// 左右，−100…100：−100 = 只在左耳，0 = 两边一样，100 = 只在右耳；中间的值 = 偏向那一边、待得久一些。
    pub blow_side: f32,
    /// 口水声，0–100：嘴唇分开、舌头离开上颚的那种"嗒"，成簇出现；0 = 没有，50 = 实录里常见的多少和响度，越大越多越响。
    pub blow_mouth: f32,
    /// 环境底噪，0–100：两口气之间房间和话筒的底噪（两耳不相关）；0 = 没有（两口气之间是绝对的静音），
    /// 1–100 对应比气声低 50 … 10 dB，40 = 实录里的大小（低 34 dB）。
    pub blow_room: f32,
    /// 轮换（秒）：0 = 不轮换；大于 0 = 像真人那样隔一阵换一种呼吸法，大约每隔这么多秒换一次——什么时候换、换成什么、
    /// 怎么换都不固定（长短不一、有偏好、会回头，有时只换手法不换音色；见 [`crate::dsp::rotate`]）。各种做法围绕当前
    /// 设置取（节奏按那种音色自己的来；音量、左右、环境底噪不变）。界面上是「关 / 偶尔 / 适中 / 频繁」几档
    ///（[`Params::blow_pace`]）。预设不动它。
    pub blow_rotate: f32,

    // ---- 自动掏耳（实时生成的掏耳朵声，见 [`crate::dsp::earpick`]；音量为 0 时关闭，人声不受影响）
    /// 自动掏耳音量，0–100：0 = 关闭；1–100 对应摩擦声比人声的目标响度低 40 … 0 dB（见 [`Params::pick_db`]）。
    pub pick_level: f32,
    /// 工具。
    pub pick_tool: PickTool,
    /// 频率（下/分）：一下一下掏的时候一分钟几下（一次来回算一下）。实录是每秒 1–2 下；快速来回的那几轮是它的约 3 倍。
    pub pick_rate: f32,
    /// 停顿，0–100：掏一轮（几秒钟）之后停多久。0 = 几乎不停，50 ≈ 参考实录（半秒上下，偶尔久一点），100 = 掏几下歇四五秒。
    pub pick_rest: f32,
    /// 深浅，0–100：最深伸到哪。0 = 只在耳道口（共鸣约 3 kHz），90 ≈ 参考实录（最里面约 11 kHz），100 = 再深一点。
    pub pick_depth: f32,
    /// 耳内低频，0–100：工具在耳道里动的时候那只耳朵里的低频隆隆声 / 闷响。0 = 没有，50 = 和这种工具的实录一样，每格 0.3 dB。
    pub pick_lows: f32,
    /// 颗粒，0–100：一颗一颗的"咔嗒"有多少。0 = 没有（只剩柔和的摩擦声），50 = 和实录一样，100 = 约两倍半那么密。
    pub pick_grain: f32,
    /// 明暗，0–100：50 = 这种工具本来的样子，往 0 更闷，往 100 更亮、更"沙"。
    pub pick_tone: f32,
    /// 不规则，0–100：每一下的快慢、轻重、停顿、进出、换耳朵的时机有多随机。0 = 像节拍器，50 ≈ 参考实录。
    pub pick_random: f32,
    /// 换耳频率（次/分）：平均每分钟换几次耳朵（不定时，在两轮之间换）；0 = 不换。
    pub pick_move: f32,
    /// 左右，−100…100：−100 = 只掏左耳，0 = 两边一样，100 = 只掏右耳；中间的值 = 偏向那一边、待得久一些。
    pub pick_side: f32,
    /// 双耳同时，0–100：两只耳朵一起掏的机会有多大（每次换的时候定）。0 = 一次只掏一只，100 = 一直两只一起。
    pub pick_both: f32,
    /// 轮换（秒）：0 = 不轮换；大于 0 = 像真人那样隔一阵换一种掏法，大约每隔这么多秒换一次——什么时候换、换成什么、
    /// 怎么换都不固定（长短不一、有偏好、会回头，有时只换手法不换工具；见 [`crate::dsp::rotate`]）。各种做法围绕当前
    /// 设置取（频率、停顿按那件工具自己的来；音量、左右不变）。界面上是「关 / 偶尔 / 适中 / 频繁」几档
    ///（[`Params::pick_pace`]）。预设不动它。
    pub pick_rotate: f32,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            ear_dist: EAR_R,
            isolation_db: 12.0,
            presence_db: 3.0,
            ku100_eq: false,
            dark_db: 0.0,
            warmth_db: 5.0,
            ear_warmth_db: 4.0,
            far_lf_cut_db: 4.0,
            breath_db: 6.0,
            breath_reach: 0.0,
            puff: 1.0,
            breath_deboom_db: 0.0,
            breath_tone: 0.0,
            concha_db: 4.0,
            mouth_cm: 2.0,
            far_shadow_db: 5.0,
            soft_near: 0.5,
            pinna: "KU100".to_string(),
            inear_cm: 0.0,
            inear_period: 4.0,
            inear_random: 0.7,
            canal_db: 10.0,
            rumble: 1.0,
            muffle_db: 6.0,
            mode: MotionMode::Sweep,
            hold_s: 2.5,
            move_s: 2.5,
            randomness: 0.1,
            approach: 0.25,
            front: 0.08,
            via: Via::Front,
            ear_angle: 100.0,
            pass_dist: 0.2,
            orbit_period: 12.0,
            orbit_radius: 0.35,
            static_az: 270.0,
            level_follow: 0.2,
            manual_az: 270.0,
            manual_dist: EAR_R,
            manual_tilt: 0.0,
            sway: 1.0,
            sway_period: 4.0,
            sway_random: 1.0,
            sway_follow: 1.0,
            sway_level: 0.45,
            pause_motion: 0.13,
            breath_pause_switch: false,
            micro: 1.0,
            height: 0.0,
            updown: 25.0,
            updown_period: 9.0,
            updown_random: 0.6,
            over_top: 0.0,
            room: true,
            wet_db: -6.0,
            static_ambience: false,
            playback: Playback::Diffuse,
            denoise: false,
            denoise_db: DENOISE_MAX_DB,
            deess_db: 0.0,
            sharp_soften_db: 3.0,
            soft_voice: 0.0,
            stereo_width: 0.0,
            tone: 0.0,
            lowcut_hz: 40.0,
            room_lowcut_hz: 0.0,
            auto_level: true,
            target_lufs: -16.0,
            level_match: false,
            out_gain_db: 0.0,
            ceiling_db: -1.0,
            seed: 1,
            bg_level: 0.0,
            rain: 35.0,
            bg_pan: 0.0,
            bg_width: 100.0,
            bg_flow: 50.0,
            bg_indoor: 0.0,
            rain_near: 30.0,
            rain_drip: 0.0,
            bg_thunder: 0.0,
            blow_level: 0.0,
            blow_timbre: BlowTimbre::Pillow,
            blow_rate: 8.0,
            blow_air: 75.0,
            blow_inhale: 50.0,
            blow_tone: 50.0,
            blow_random: 50.0,
            blow_dist: 2.0,
            blow_move: 1.0,
            blow_side: 0.0,
            blow_mouth: 50.0,
            blow_room: 40.0,
            blow_rotate: 0.0,
            pick_level: 0.0,
            pick_tool: PickTool::Swab,
            pick_rate: 90.0,
            pick_rest: 50.0,
            pick_depth: 90.0,
            pick_lows: 50.0,
            pick_grain: 50.0,
            pick_tone: 50.0,
            pick_random: 50.0,
            pick_move: 1.0,
            pick_side: 0.0,
            pick_both: 0.0,
            pick_rotate: 0.0,
        }
    }
}

impl Params {
    /// 把"风格"管的那些参数恢复成默认值（= 贴耳加强）：贴耳感、入耳、左右移动的方式和节奏、固定模式的方位、
    /// 忽远忽近、上下、房间与回放、去齿音 / 轻声化、听歌那一组（立体声宽度、音色校正、低切）、目标响度和
    /// "和原声一样响"。其余的——降噪、耳廓、自动响度开关、输出增益、峰值上限、随机种子、环绕的周期和半径、
    /// 手动模式的位置——保持不变。各风格都先做这一步，所以按哪个按钮结果都是确定的，
    /// 从"掏耳"切回人声的风格时不会留下"伸进耳道、每只耳朵停 15 秒"之类的设置，从"听歌"切回来也不会留下立体声。
    fn style_base(mut self) -> Self {
        let d = Params::default();
        (self.ear_dist, self.isolation_db, self.presence_db, self.ku100_eq, self.dark_db) = (d.ear_dist, d.isolation_db, d.presence_db, d.ku100_eq, d.dark_db);
        (self.warmth_db, self.ear_warmth_db, self.far_lf_cut_db, self.breath_db, self.puff) = (d.warmth_db, d.ear_warmth_db, d.far_lf_cut_db, d.breath_db, d.puff);
        self.breath_reach = d.breath_reach;
        self.breath_pause_switch = d.breath_pause_switch;
        self.breath_deboom_db = d.breath_deboom_db;
        self.breath_tone = d.breath_tone;
        (self.concha_db, self.mouth_cm, self.far_shadow_db, self.soft_near) = (d.concha_db, d.mouth_cm, d.far_shadow_db, d.soft_near);
        (self.inear_cm, self.inear_period, self.inear_random, self.canal_db, self.rumble, self.muffle_db) = (d.inear_cm, d.inear_period, d.inear_random, d.canal_db, d.rumble, d.muffle_db);
        (self.mode, self.hold_s, self.move_s, self.randomness, self.approach, self.front) = (d.mode, d.hold_s, d.move_s, d.randomness, d.approach, d.front);
        (self.via, self.ear_angle, self.pass_dist, self.level_follow) = (d.via, d.ear_angle, d.pass_dist, d.level_follow);
        (self.sway, self.sway_period, self.sway_random, self.sway_follow, self.sway_level, self.pause_motion, self.micro) = (d.sway, d.sway_period, d.sway_random, d.sway_follow, d.sway_level, d.pause_motion, d.micro);
        (self.height, self.updown, self.updown_period, self.updown_random, self.over_top) = (d.height, d.updown, d.updown_period, d.updown_random, d.over_top);
        (self.room, self.wet_db, self.playback) = (d.room, d.wet_db, d.playback);
        self.static_ambience = d.static_ambience;
        (self.deess_db, self.soft_voice, self.target_lufs) = (d.deess_db, d.soft_voice, d.target_lufs);
        self.sharp_soften_db = d.sharp_soften_db;
        (self.static_az, self.stereo_width, self.tone, self.lowcut_hz, self.level_match) = (d.static_az, d.stereo_width, d.tone, d.lowcut_hz, d.level_match);
        self.room_lowcut_hz = d.room_lowcut_hz;
        self
    }

    /// 贴耳加强（默认）：嘴离耳约 1.7 cm，远耳直达声额外压低最多 12 dB，保留微弱的双耳反射。
    pub fn style_ear(self) -> Self {
        self.style_base()
    }

    /// KU100 实录：用原机音色和实测房间，保留远耳。近处各方向都带出轻微气息，
    /// 低频气流集中在耳侧。距离、走位与人声参数的整轨对照见 doc/effects.md。
    pub fn style_ku100(self) -> Self {
        let mut p = self.style_base();
        p.ear_dist = 0.11;
        p.isolation_db = 0.0;
        p.far_lf_cut_db = 0.0;
        p.breath_db = 11.0;
        p.breath_reach = 0.9;
        p.puff = 0.85;
        p.presence_db = 4.0;
        p.warmth_db = 3.5;
        p.ear_warmth_db = 3.0;
        p.dark_db = 2.0;
        p.deess_db = 4.0;
        p.sharp_soften_db = 4.0;
        p.room = true;
        p.wet_db = -1.5;
        p.playback = Playback::Native;
        p.mode = MotionMode::Random;
        p.level_follow = 0.2;
        p.front = 0.36;
        p.hold_s = 3.5;
        p.move_s = 2.5;
        p.randomness = 0.5;
        p.sway = 0.85;
        p.sway_follow = 0.85;
        p
    }

    /// 呼吸音：侧耳长停，保留原录音的换气和静默。气流脉冲取自呼吸本身的包络。
    pub fn style_breath(self) -> Self {
        let mut p = self.style_base();
        p.playback = Playback::Native;
        p.room = true;
        p.wet_db = -3.0;
        p.sharp_soften_db = 0.0;
        p.ear_dist = 0.15;
        p.ear_angle = 80.0;
        p.isolation_db = 0.0;
        p.far_lf_cut_db = 0.0;
        p.breath_db = 0.0;
        p.puff = 0.25;
        p.warmth_db = 0.0;
        p.ear_warmth_db = 0.0;
        p.breath_deboom_db = 6.0;
        p.breath_tone = 0.85;
        p.target_lufs = BREATH_LUFS;
        p.ku100_eq = true;
        p.presence_db = 0.0;
        p.concha_db = 0.0;
        p.dark_db = 5.0;
        p.breath_pause_switch = true;
        p.hold_s = 5.0;
        p.move_s = 0.8;
        p.pause_motion = 1.0;
        p.approach = 0.0;
        p.sway = 0.0;
        p.sway_follow = 0.0;
        p.micro = 0.15;
        p.updown = 0.0;
        p
    }

    /// 掏耳：按两段 KU100 掏耳实录标定。给棉签 / 挖耳勺 / 刮擦这类"触发音"用，不是给人声用的——
    /// 声源贴在耳朵上并伸进耳道进进出出（耳道共鸣跟着在约 3–11 kHz 之间滑动），带耳内低频和堵耳的闷感；
    /// 另一只耳朵基本听不到；每只耳朵停留约 15 秒（有声音的时间）再换边，换边时先退出来。人声用的几项（气声、气流、轻声、
    /// 忽远忽近、耳甲共鸣、临场感、嘴的大小）都关掉。
    pub fn style_earclean(self) -> Self {
        let mut p = self.style_base();
        p.ear_dist = R_MIN;
        p.isolation_db = 40.0;
        p.far_lf_cut_db = 12.0;
        p.warmth_db = 6.0;
        p.ear_warmth_db = 5.0;
        p.sharp_soften_db = 0.0;
        p.room = false;
        p.wet_db = -3.0;
        p.playback = Playback::Native;
        p.presence_db = 0.0;
        p.breath_db = 0.0;
        p.puff = 0.0;
        p.concha_db = 0.0;
        p.mouth_cm = 0.0;
        p.soft_near = 0.0;
        p.inear_cm = 2.1;
        p.hold_s = 15.0;
        p.move_s = 2.0;
        p.randomness = 0.2;
        p.approach = 0.0;
        p.ear_angle = 90.0;
        p.level_follow = 0.5;
        p.sway = 0.0;
        p.sway_follow = 0.0;
        p.micro = 0.3;
        p.updown = 10.0;
        p.target_lufs = EARCLEAN_LIVE_LUFS;
        p
    }

    /// 听歌：给音乐用的，不是给人声用的。听音实验里决定偏好的是音色有没有被染色，处理越重越不受喜欢，
    /// 所以这个预设尽量贴近原来的立体声，只把声音从脑袋里挪到面前：
    /// - 立体声的歌左右声道各当一个声源，摆在左前 45°、右前 45°，离头约 75 cm（近场监听的距离），固定不动；
    /// - 加一点实测房间声把声音推到头外面（直达声比房间声高约 9 dB），房间声里 250 Hz 以下的不要，低音只留干净的直达声；
    /// - 音色校正把这个摆位带来的整体音色偏差均衡掉（校正后 100 Hz–5 kHz 在 ±1.5 dB 以内），低切降到 20 Hz 保住低音；
    /// - 响度和原声一样，音乐自己的强弱起伏不动；原声比 −14 LUFS 还响才压到 −14；
    /// - 人声用的效果（远耳压低、气声、气流、轻声、忽远忽近、上下、晃动）全部关掉。
    ///
    /// 多音频合成（两段音频一左一右）时每段是一个声源，放在各自的位置上，用同样的距离、房间和音色校正。
    /// 依据和实测见 doc/effects.md。
    pub fn style_music(self) -> Self {
        let mut p = self.style_base();
        // 位置：面前的一对声源，固定不动；响度按物理规律随距离变（直达声和房间声的比例才对）
        p.mode = MotionMode::Static;
        p.static_az = 0.0;
        p.stereo_width = 90.0;
        p.ear_dist = 0.75;
        p.level_follow = 1.0;
        // 人声用的效果全部关掉
        p.sharp_soften_db = 0.0;
        p.isolation_db = 0.0;
        p.far_lf_cut_db = 0.0;
        p.ear_warmth_db = 0.0;
        p.warmth_db = 0.0;
        p.presence_db = 0.0;
        p.breath_db = 0.0;
        p.puff = 0.0;
        p.soft_near = 0.0;
        p.sway = 0.0;
        p.sway_follow = 0.0;
        p.micro = 0.0;
        p.updown = 0.0;
        p.approach = 0.0;
        // 音乐没有"停顿里不动"一说：改成环绕等方式时一直按真实时间走
        p.pause_motion = 1.0;
        // 房间：一点点，够把声音推到头外面就行
        p.room = true;
        p.wet_db = -10.0;
        p.room_lowcut_hz = 250.0;
        p.tone = 1.0;
        p.lowcut_hz = 20.0;
        p.level_match = true;
        p.target_lufs = MUSIC_LUFS;
        p
    }

    /// 风格按钮的名字（和安卓版、插件的 action 同名），按桌面版按钮的顺序。
    pub const STYLES: [&'static str; 5] = ["style_ear", "style_ku100", "style_breath", "style_earclean", "style_music"];

    /// 按名字套用风格（名字见 [`Params::STYLES`]）；不认识的名字返回 None。
    pub fn with_style(self, name: &str) -> Option<Self> {
        Some(match name {
            "style_ear" => self.style_ear(),
            "style_ku100" => self.style_ku100(),
            "style_breath" => self.style_breath(),
            "style_earclean" => self.style_earclean(),
            "style_music" => self.style_music(),
            _ => return None,
        })
    }

    /// 现在选中的风格：再按一次这个风格按钮参数一点不变，就算选中了它（界面上把它标出来）。
    /// 风格管的参数手动调过、和哪个风格都对不上时为 None；风格不管的设置（降噪、耳廓、输出、位置等）不影响。
    /// 恢复默认后是贴耳加强（默认参数就是贴耳加强）。
    pub fn active_style(&self) -> Option<&'static str> {
        Self::STYLES.into_iter().find(|n| self.clone().with_style(n).as_ref() == Some(self))
    }

    /// "雨夜"：四面八方的小到中雨（约 2 mm/h），重心绕着头慢慢转（8D 环绕）；身边地上的落地声比参考的 8D 雨声
    /// 轻约 6 dB；不隔窗、没有屋檐滴水、没有雷（雷声是可选的，要的话再拉「雷声」）；雨声比人声低约 18 dB。只改背景音这几项。
    pub fn bg_rain_night(mut self) -> Self {
        let d = Params::default();
        (self.rain, self.bg_pan, self.bg_width, self.bg_flow) = (d.rain, d.bg_pan, d.bg_width, d.bg_flow);
        (self.bg_indoor, self.rain_near, self.rain_drip, self.bg_thunder) = (d.bg_indoor, d.rain_near, d.rain_drip, d.bg_thunder);
        self.bg_level = 55.0;
        self
    }

    /// "枕边呼吸"：照一段 KU100 枕边呼吸实录——每分钟 8 次，慢慢地吸、慢慢地呼，呼气时气流吹在耳朵上；
    /// 贴着一只耳朵（离耳 2 cm），平均一分钟换一次边；气声比人声低 20 dB（只有呼吸音时整体约 −26 LUFS，
    /// 和几段枕边呼吸实录的整轨响度相当）。只改呼吸音这几项。
    pub fn blow_pillow(mut self) -> Self {
        let d = Params::default();
        (self.blow_timbre, self.blow_rate, self.blow_air, self.blow_inhale, self.blow_tone) = (d.blow_timbre, d.blow_rate, d.blow_air, d.blow_inhale, d.blow_tone);
        (self.blow_random, self.blow_dist, self.blow_move, self.blow_side) = (d.blow_random, d.blow_dist, d.blow_move, d.blow_side);
        (self.blow_mouth, self.blow_room) = (d.blow_mouth, d.blow_room);
        self.blow_level = 50.0;
        self
    }

    /// "急促喘息"：照另一段 KU100 实录——每分钟 20 次（时不时停一下），吸气短而响亮，紧接着一口气流很足的呼气。
    /// 只改呼吸音这几项。
    pub fn blow_pant(self) -> Self {
        let mut p = self.blow_pillow();
        p.blow_timbre = BlowTimbre::Pant;
        p.blow_rate = 20.0;
        p
    }

    /// "耳边吹气"：照第三段 KU100 实录——轻轻吸一口，然后一小口很强的气流吹在耳朵上，每分钟 18 次（时不时停一下），
    /// 平均一分钟换两次边。只改呼吸音这几项。
    pub fn blow_ear(self) -> Self {
        let mut p = self.blow_pillow();
        p.blow_timbre = BlowTimbre::Blow;
        p.blow_rate = 18.0;
        p.blow_move = 2.0;
        p
    }

    /// "轻柔呼吸"：照一段贴耳的纯呼吸音——每分钟 9 次，没有吹气，听到的主要是气声本身，气流只是轻轻带一点；
    /// 每一口的长短、深浅差得多。只改呼吸音这几项。
    pub fn blow_soft(self) -> Self {
        let mut p = self.blow_pillow();
        p.blow_timbre = BlowTimbre::Soft;
        p.blow_rate = 9.0;
        p
    }

    /// "耳边哈气"：照一段贴耳的热气吐息录音——每分钟 20 次，吸一口，然后对着耳朵"哈——"一口热气：气流又强又宽，
    /// 听得见"呼——"的那一段；每一口的长短差得多，时不时停一下。只改呼吸音这几项。
    pub fn blow_hot(self) -> Self {
        let mut p = self.blow_pillow();
        p.blow_timbre = BlowTimbre::Hot;
        p.blow_rate = 20.0;
        p
    }

    /// "耳边鼻息"：照一段贴耳的鼻息录音——每分钟 7 次，闭着嘴用鼻子呼吸：吸气短而轻，然后一口三四秒的长呼气，鼻孔里
    /// 出来的气流平平稳稳地吹在耳朵上；听到的主要是气流，气声比别的预设轻 10 dB。只改呼吸音这几项。
    pub fn blow_nose(self) -> Self {
        let mut p = self.blow_pillow();
        p.blow_timbre = BlowTimbre::Nose;
        p.blow_rate = 7.0;
        p
    }

    /// 呼吸音的气声比人声的目标响度低多少 dB（音量 1 → −40 dB，100 → 0 dB）；音量为 0（关闭）时 None。
    pub fn blow_db(&self) -> Option<f32> {
        (self.blow_level > 0.0).then(|| -40.0 + 0.4 * self.blow_level.min(100.0))
    }

    /// 呼吸音的「轮换」在界面上是第几档：0 关、1 偶尔、2 适中、3 频繁（见 [`super::rotate::PACES`]）。
    pub fn blow_pace(&self) -> usize {
        super::rotate::pace(self.blow_rotate)
    }

    pub fn set_blow_pace(&mut self, i: usize) {
        self.blow_rotate = super::rotate::PACES[i.min(3)];
    }

    /// 呼吸音的几项是否和 `o` 相同（开着轮换时还要随机种子相同：轮换的那几份设置是按它抽的）。
    pub fn blow_same(&self, o: &Params) -> bool {
        self.blow_rotate == o.blow_rotate
            && (self.blow_rotate <= 0.0 || self.seed == o.seed)
            && (self.blow_level, self.blow_timbre, self.blow_rate, self.blow_air, self.blow_inhale, self.blow_tone, self.blow_random, self.blow_dist, self.blow_move, self.blow_side)
                == (o.blow_level, o.blow_timbre, o.blow_rate, o.blow_air, o.blow_inhale, o.blow_tone, o.blow_random, o.blow_dist, o.blow_move, o.blow_side)
            && (self.blow_mouth, self.blow_room) == (o.blow_mouth, o.blow_room)
    }

    /// "棉签掏耳"：照一段 KU100 棉签掏耳实录——每秒一下半，进进出出，带耳道共鸣和隆隆的耳内低频；一次掏一只耳朵，
    /// 平均一分钟换一次边；摩擦声比人声低 12 dB。只改自动掏耳这几项。
    pub fn pick_swab(mut self) -> Self {
        let d = Params::default();
        (self.pick_tool, self.pick_rate, self.pick_rest, self.pick_depth, self.pick_lows, self.pick_grain) = (d.pick_tool, d.pick_rate, d.pick_rest, d.pick_depth, d.pick_lows, d.pick_grain);
        (self.pick_tone, self.pick_random, self.pick_move, self.pick_side, self.pick_both) = (d.pick_tone, d.pick_random, d.pick_move, d.pick_side, d.pick_both);
        self.pick_level = 70.0;
        self
    }

    /// "挖耳勺"：照同一段实录的后半——一下一下地刮（每分钟约 100 下），颗粒多而脆，每刮一下耳朵里一个闷响。
    /// 只改自动掏耳这几项。
    pub fn pick_scoop(self) -> Self {
        let mut p = self.pick_swab();
        p.pick_tool = PickTool::Scoop;
        p.pick_rate = 100.0;
        p
    }

    /// "手指揉耳"：照另一段 KU100 实录——两只手的手指堵着两只耳朵一起揉，很暗、很连续，停顿少。只改自动掏耳这几项。
    pub fn pick_finger(self) -> Self {
        let mut p = self.pick_swab();
        p.pick_tool = PickTool::Finger;
        p.pick_rate = 80.0;
        p.pick_rest = 30.0;
        p.pick_both = 100.0;
        p
    }

    /// "绒毛棒"：柔而匀的绒毛棒（梵天）慢慢地转，几乎没有颗粒，每分钟约 60 下，平均一分钟换两次边。只改自动掏耳这几项。
    pub fn pick_puff(self) -> Self {
        let mut p = self.pick_swab();
        p.pick_tool = PickTool::Puff;
        p.pick_rate = 60.0;
        p.pick_move = 2.0;
        p
    }

    /// 自动掏耳的摩擦声比人声的目标响度低多少 dB（音量 1 → −40 dB，100 → 0 dB）；音量为 0（关闭）时 None。
    pub fn pick_db(&self) -> Option<f32> {
        (self.pick_level > 0.0).then(|| -40.0 + 0.4 * self.pick_level.min(100.0))
    }

    /// 自动掏耳的「轮换」在界面上是第几档：0 关、1 偶尔、2 适中、3 频繁。
    pub fn pick_pace(&self) -> usize {
        super::rotate::pace(self.pick_rotate)
    }

    pub fn set_pick_pace(&mut self, i: usize) {
        self.pick_rotate = super::rotate::PACES[i.min(3)];
    }

    /// 自动掏耳的几项是否和 `o` 相同（开着轮换时还要随机种子相同）。
    pub fn pick_same(&self, o: &Params) -> bool {
        self.pick_rotate == o.pick_rotate
            && (self.pick_rotate <= 0.0 || self.seed == o.seed)
            && (self.pick_level, self.pick_tool, self.pick_rate, self.pick_rest, self.pick_depth, self.pick_lows, self.pick_grain, self.pick_tone, self.pick_random, self.pick_move, self.pick_side, self.pick_both)
                == (o.pick_level, o.pick_tool, o.pick_rate, o.pick_rest, o.pick_depth, o.pick_lows, o.pick_grain, o.pick_tone, o.pick_random, o.pick_move, o.pick_side, o.pick_both)
    }

    /// "和原声一样响"是否生效：自动响度开着，并且勾了它。
    pub fn match_on(&self) -> bool {
        self.auto_level && self.level_match
    }

    /// 背景音比人声的目标响度低多少 dB（音量 1 → −40 dB，100 → 0 dB）；音量为 0（关闭）时 None。
    pub fn bg_db(&self) -> Option<f32> {
        (self.bg_level > 0.0).then(|| -40.0 + 0.4 * self.bg_level.min(100.0))
    }

    /// 背景音的几项是否和 `o` 相同。
    pub fn bg_same(&self, o: &Params) -> bool {
        (self.bg_level, self.rain, self.bg_pan, self.bg_width, self.bg_flow, self.bg_indoor, self.rain_near, self.rain_drip, self.bg_thunder)
            == (o.bg_level, o.rain, o.bg_pan, o.bg_width, o.bg_flow, o.bg_indoor, o.rain_near, o.rain_drip, o.bg_thunder)
    }

    /// 降噪强度换成"降噪后的声音占多少"：输出 = 原声 × (1 − m) + 降噪后 × m。
    /// 降噪器把某个成分压到再低，输出里它也至少还剩原来的 1 − m = 10^(−dB/20)，
    /// 所以底噪最多被压低 `denoise_db` 分贝；人声（降噪器原样放过的部分）不受影响。
    pub fn denoise_mix(&self) -> f32 {
        if self.denoise_db >= DENOISE_MAX_DB {
            1.0
        } else {
            1.0 - db_to_lin(-self.denoise_db.max(0.0))
        }
    }

    // ---- 界面上的换算（桌面版和安卓版的界面都用这几个，保证两边操作一致）

    /// 「贴耳距离」：嘴离耳朵（头表面）多少厘米。
    pub fn ear_cm(&self) -> f32 {
        (self.ear_dist - HEAD_A) * 100.0
    }

    pub fn set_ear_cm(&mut self, cm: f32) {
        self.ear_dist = (HEAD_A + cm / 100.0).clamp(R_MIN, R_MAX);
    }

    /// 手动摆位的「离头距离」：声源离头表面多少厘米（在正侧方时就是离耳朵多远）。
    pub fn manual_cm(&self) -> f32 {
        (self.manual_dist - HEAD_A) * 100.0
    }

    pub fn set_manual_cm(&mut self, cm: f32) {
        self.manual_dist = (HEAD_A + cm / 100.0).clamp(R_MIN, R_MAX);
    }

    /// 「移动频率」：说话时每分钟换几次耳朵。
    pub fn moves_per_min(&self) -> f32 {
        60.0 / (self.hold_s + self.move_s).max(0.2)
    }

    /// 改移动频率：停留时间和移动时间按同一比例缩放。
    pub fn set_moves_per_min(&mut self, freq: f32) {
        if freq > 0.0 && freq.is_finite() {
            let k = self.moves_per_min() / freq;
            self.hold_s = (self.hold_s * k).max(0.001);
            self.move_s = (self.move_s * k).max(0.001);
        }
    }

    /// 换左右移动的方式：「响度随位置变化」跟着换成这个方式的默认值。
    pub fn set_mode(&mut self, mode: MotionMode) {
        if mode != self.mode {
            self.mode = mode;
            self.level_follow = Self::default_level_follow(mode);
        }
    }

    /// 降噪滑条（0–100）：0 = 关闭，其余 = 底噪最多压低多少 dB，100 = 不设上限。
    pub fn denoise_slider(&self) -> f32 {
        if self.denoise {
            self.denoise_db.clamp(0.0, DENOISE_MAX_DB)
        } else {
            0.0
        }
    }

    pub fn set_denoise_slider(&mut self, v: f32) {
        self.denoise = v >= 0.5;
        if self.denoise {
            self.denoise_db = v.round();
        }
    }

    /// 各运动模式默认的"响度随位置变化"程度（与 Python 版相同）。
    pub fn default_level_follow(mode: MotionMode) -> f32 {
        match mode {
            MotionMode::Sweep => 0.2,
            MotionMode::Random => 0.5,
            MotionMode::Orbit => 0.3,
            MotionMode::Static => 1.0,
            MotionMode::Manual => 0.5,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_complete_and_leave_other_settings_alone() {
        let d = Params::default();
        // 贴耳加强就是默认值；从掏耳、KU100 实录切回来不留下任何痕迹
        assert_eq!(d.clone().style_ear(), d);
        assert_eq!(d.clone().style_earclean().style_ear(), d);
        assert_eq!(d.clone().style_ku100().style_ear(), d);
        let breath = d.clone().style_breath();
        assert_eq!(d.clone().style_earclean().style_breath(), breath);
        assert_eq!(breath.clone().style_ear(), d);
        assert_eq!(breath.style_ku100(), d.clone().style_ku100());
        // 先按哪个按钮都一样
        assert_eq!(d.clone().style_earclean().style_ku100(), d.clone().style_ku100());
        assert_eq!(d.clone().style_ku100().style_earclean(), d.clone().style_earclean());
        // 默认和 KU100 实录不进耳道；掏耳进耳道、每只耳朵停得久、人声用的几项关掉
        assert_eq!(d.inear_cm, 0.0);
        assert_eq!(d.clone().style_ku100().inear_cm, 0.0);
        assert!(!d.clone().style_ku100().static_ambience);
        let e = d.clone().style_earclean();
        assert!(e.inear_cm > 1.0 && (10.0..=20.0).contains(&e.hold_s) && e.isolation_db >= 40.0);
        assert!(e.breath_db == 0.0 && e.puff == 0.0 && e.sway == 0.0 && e.sway_follow == 0.0 && e.soft_near == 0.0);
        assert!(!e.room && e.target_lufs == EARCLEAN_LIVE_LUFS && EARCLEAN_LUFS < d.target_lufs);
        // 风格不管的设置保持不变：降噪、耳廓、输出、随机种子、环绕和手动模式的位置
        let mine = Params { denoise: true, denoise_db: 12.0, pinna: "B".to_string(), out_gain_db: -3.0, ceiling_db: -2.0, auto_level: false, seed: 9, orbit_radius: 0.5, orbit_period: 20.0, manual_az: 10.0, ..d.clone() };
        for name in Params::STYLES {
            let q = mine.clone().with_style(name).unwrap();
            assert!(q.denoise && q.denoise_db == 12.0 && q.pinna == "B", "{name}");
            assert!(q.out_gain_db == -3.0 && q.ceiling_db == -2.0 && !q.auto_level && q.seed == 9, "{name}");
            assert!(q.orbit_radius == 0.5 && q.orbit_period == 20.0 && q.manual_az == 10.0, "{name}");
        }
    }

    #[test]
    fn music_style_is_a_fixed_stereo_stage_without_voice_effects() {
        let d = Params::default();
        let m = d.clone().style_music();
        // 面前的一对声源：固定在正前方，左右声道张开 90°，不贴耳，远耳不压低
        assert_eq!((m.mode, m.static_az, m.stereo_width), (MotionMode::Static, 0.0, 90.0));
        assert!((0.5..=1.5).contains(&m.ear_dist) && m.isolation_db == 0.0 && m.far_lf_cut_db == 0.0);
        // 人声用的效果、各种自动的动作都关掉
        assert!(m.breath_db == 0.0 && m.puff == 0.0 && m.soft_near == 0.0 && m.presence_db == 0.0 && m.warmth_db == 0.0 && m.ear_warmth_db == 0.0);
        assert!(m.sway == 0.0 && m.sway_follow == 0.0 && m.micro == 0.0 && m.updown == 0.0 && m.inear_cm == 0.0);
        assert!(m.deess_db == 0.0 && m.soft_voice == 0.0 && m.sharp_soften_db == 0.0 && !m.static_ambience);
        // 听歌那一组：音色校正、低切、和原声一样响（上限 −14 LUFS）
        assert!(m.tone == 1.0 && m.lowcut_hz < d.lowcut_hz && m.level_match && m.target_lufs == MUSIC_LUFS && m.room && m.room_lowcut_hz > 100.0);
        // 默认和别的风格里这一组都是关着的：单声道、不校正、40 Hz 低切、拉到目标响度
        for name in ["style_ear", "style_ku100", "style_breath", "style_earclean"] {
            let q = d.clone().with_style(name).unwrap();
            assert!(q.stereo_width == 0.0 && q.tone == 0.0 && q.lowcut_hz == 40.0 && q.room_lowcut_hz == 0.0 && !q.level_match, "{name}");
            // 从听歌切过去不留痕迹（固定方位也回到默认），先按哪个都一样
            assert_eq!(m.clone().with_style(name).unwrap(), q, "{name}");
            assert_eq!(q.style_music(), m, "{name}");
        }
        assert_eq!(m.clone().style_ear(), d);
    }

    #[test]
    fn active_style_follows_the_last_style_button() {
        let d = Params::default();
        assert_eq!(d.active_style(), Some("style_ear"));
        // 风格不管的设置改了也还算选中
        let mine = Params { denoise: true, denoise_db: 12.0, pinna: "B".to_string(), out_gain_db: -3.0, seed: 9, static_az: 45.0, bg_level: 55.0, ..d.clone() };
        for name in Params::STYLES {
            let q = mine.clone().with_style(name).unwrap();
            assert_eq!(q.active_style(), Some(name), "{name}");
        }
        // 手动调了风格管的参数：谁都不是
        let q = Params { ear_dist: d.ear_dist + 0.01, ..d.clone().style_ku100() };
        assert_eq!(q.active_style(), None);
        assert!(d.clone().with_style("style_x").is_none());
    }

    #[test]
    fn old_config_files_load_with_the_new_fields_at_their_defaults() {
        // 旧配置文件里没有入耳和正面比例这几项：读进来是默认值（不进耳道）
        let p: Params = ron::from_str("(ear_dist:0.15,isolation_db:0.0,room:true)").unwrap();
        assert_eq!(p.inear_cm, 0.0);
        assert_eq!(p.breath_reach, 0.0);
        assert!(!p.static_ambience);
        assert_eq!(p.sharp_soften_db, 0.0);
        assert_eq!((p.front, p.canal_db, p.rumble, p.muffle_db), (0.08, 10.0, 1.0, 6.0));
        // 听歌那一组也是：旧配置读进来是关着的
        assert_eq!((p.stereo_width, p.tone, p.lowcut_hz, p.room_lowcut_hz, p.level_match), (0.0, 0.0, 40.0, 0.0, false));
        assert!(p.room && p.ear_dist == 0.15);
        let e = Params::default().style_earclean();
        assert_eq!(ron::from_str::<Params>(&ron::to_string(&e).unwrap()).unwrap(), e);
    }
    #[test]
    fn breathing_presets_only_touch_the_breathing_settings() {
        let d = Params::default();
        // 默认关着
        assert!(d.blow_level == 0.0 && d.blow_db().is_none());
        let mine = Params { denoise: true, bg_level: 55.0, ear_dist: 0.12, seed: 9, ..d.clone().style_ku100() };
        for (q, timbre, rate) in [(mine.clone().blow_pillow(), BlowTimbre::Pillow, 8.0), (mine.clone().blow_pant(), BlowTimbre::Pant, 20.0), (mine.clone().blow_ear(), BlowTimbre::Blow, 18.0), (mine.clone().blow_soft(), BlowTimbre::Soft, 9.0), (mine.clone().blow_hot(), BlowTimbre::Hot, 20.0), (mine.clone().blow_nose(), BlowTimbre::Nose, 7.0)] {
            assert!(q.blow_db() == Some(-20.0) && q.blow_timbre == timbre && q.blow_rate == rate);
            assert!(!q.blow_same(&mine));
            // 别的都没动
            let back = Params {
                blow_level: mine.blow_level,
                blow_timbre: mine.blow_timbre,
                blow_rate: mine.blow_rate,
                blow_air: mine.blow_air,
                blow_inhale: mine.blow_inhale,
                blow_tone: mine.blow_tone,
                blow_random: mine.blow_random,
                blow_dist: mine.blow_dist,
                blow_move: mine.blow_move,
                blow_side: mine.blow_side,
                blow_mouth: mine.blow_mouth,
                blow_room: mine.blow_room,
                ..q.clone()
            };
            assert_eq!(back, mine);
        }
        // 先按哪个预设都一样
        assert_eq!(d.clone().blow_ear().blow_pillow(), d.clone().blow_pillow());
        assert_eq!(d.clone().blow_pillow().blow_pant().blow_ear(), d.clone().blow_ear());
        assert_eq!(d.clone().blow_ear().blow_soft(), d.clone().blow_soft());
        assert_eq!(d.clone().blow_soft().blow_hot(), d.clone().blow_hot());
        assert_eq!(d.clone().blow_hot().blow_nose(), d.clone().blow_nose());
        // 风格不管呼吸音：换风格不动它，开着呼吸音也照样认得出当前的风格
        let b = Params { blow_air: 40.0, blow_side: -50.0, ..d.clone().blow_pant() };
        for name in Params::STYLES {
            let q = b.clone().with_style(name).unwrap();
            assert!(q.blow_same(&b), "{name}");
            assert_eq!(q.active_style(), Some(name), "{name}");
        }
        // 旧配置文件里没有这一组：读进来是关着的；带着这一组的配置存取不变
        let p: Params = ron::from_str("(ear_dist:0.15,bg_level:30.0)").unwrap();
        assert!(p.blow_level == 0.0 && p.blow_timbre == BlowTimbre::Pillow && p.blow_rate == 8.0 && p.blow_air == 75.0);
        let e = d.clone().blow_ear();
        assert_eq!(ron::from_str::<Params>(&ron::to_string(&e).unwrap()).unwrap(), e);
        assert_eq!(BlowTimbre::ALL.map(|t| t.index()), [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn rotation_is_off_by_default_and_presets_leave_it_alone() {
        let d = Params::default();
        assert!(d.blow_rotate == 0.0 && d.pick_rotate == 0.0);
        // 轮换是叠在预设之上的：点哪个预设、换哪个风格都不动它
        let r = Params { blow_rotate: 60.0, pick_rotate: 120.0, ..d.clone() };
        for q in [r.clone().blow_pillow(), r.clone().blow_pant(), r.clone().blow_ear(), r.clone().blow_soft(), r.clone().blow_hot(), r.clone().blow_nose(), r.clone().pick_swab(), r.clone().pick_scoop(), r.clone().pick_finger(), r.clone().pick_puff(), r.clone().bg_rain_night()] {
            assert!(q.blow_rotate == 60.0 && q.pick_rotate == 120.0);
        }
        for name in Params::STYLES {
            let q = r.clone().with_style(name).unwrap();
            assert!(q.blow_rotate == 60.0 && q.pick_rotate == 120.0, "{name}");
        }
        // 改了「轮换」要重算设置；开着轮换时随机种子也算在内（那几份设置是按它抽的），关着时不算
        let (b, k) = (d.clone().blow_pillow(), d.clone().pick_swab());
        assert!(!b.blow_same(&Params { blow_rotate: 30.0, ..b.clone() }) && !k.pick_same(&Params { pick_rotate: 30.0, ..k.clone() }));
        assert!(b.blow_same(&Params { seed: 9, pick_rotate: 30.0, ..b.clone() }) && k.pick_same(&Params { seed: 9, blow_rotate: 30.0, ..k.clone() }));
        let (b, k) = (Params { blow_rotate: 30.0, ..b }, Params { pick_rotate: 30.0, ..k });
        assert!(!b.blow_same(&Params { seed: 9, ..b.clone() }) && !k.pick_same(&Params { seed: 9, ..k.clone() }));
        // 旧配置文件里没有这两项：读进来是不轮换；带着它们的配置存取不变
        let p: Params = ron::from_str("(blow_level:30.0,pick_level:50.0)").unwrap();
        assert!(p.blow_rotate == 0.0 && p.pick_rotate == 0.0);
        assert_eq!(ron::from_str::<Params>(&ron::to_string(&r).unwrap()).unwrap(), r);
    }

    #[test]
    fn ear_cleaning_presets_only_touch_the_ear_cleaning_settings() {
        let d = Params::default();
        // 默认关着
        assert!(d.pick_level == 0.0 && d.pick_db().is_none());
        let mine = Params { denoise: true, bg_level: 55.0, blow_level: 30.0, ear_dist: 0.12, seed: 9, ..d.clone().style_ku100() };
        for (q, tool, rate, both) in [
            (mine.clone().pick_swab(), PickTool::Swab, 90.0, 0.0),
            (mine.clone().pick_scoop(), PickTool::Scoop, 100.0, 0.0),
            (mine.clone().pick_finger(), PickTool::Finger, 80.0, 100.0),
            (mine.clone().pick_puff(), PickTool::Puff, 60.0, 0.0),
        ] {
            assert!(q.pick_db() == Some(-12.0) && q.pick_tool == tool && q.pick_rate == rate && q.pick_both == both);
            assert!(!q.pick_same(&mine));
            // 别的都没动
            let back = Params {
                pick_level: mine.pick_level,
                pick_tool: mine.pick_tool,
                pick_rate: mine.pick_rate,
                pick_rest: mine.pick_rest,
                pick_depth: mine.pick_depth,
                pick_lows: mine.pick_lows,
                pick_grain: mine.pick_grain,
                pick_tone: mine.pick_tone,
                pick_random: mine.pick_random,
                pick_move: mine.pick_move,
                pick_side: mine.pick_side,
                pick_both: mine.pick_both,
                ..q.clone()
            };
            assert_eq!(back, mine);
        }
        // 先按哪个预设都一样
        assert_eq!(d.clone().pick_finger().pick_swab(), d.clone().pick_swab());
        assert_eq!(d.clone().pick_swab().pick_puff().pick_scoop(), d.clone().pick_scoop());
        // 风格、呼吸音的预设不管自动掏耳：换风格不动它，开着它也照样认得出当前的风格
        let b = Params { pick_lows: 40.0, pick_side: -50.0, ..d.clone().pick_scoop() };
        for name in Params::STYLES {
            let q = b.clone().with_style(name).unwrap();
            assert!(q.pick_same(&b), "{name}");
            assert_eq!(q.active_style(), Some(name), "{name}");
        }
        assert!(b.clone().blow_pant().pick_same(&b) && b.clone().bg_rain_night().pick_same(&b));
        // 旧配置文件里没有这一组：读进来是关着的；带着这一组的配置存取不变
        let p: Params = ron::from_str("(ear_dist:0.15,blow_level:30.0)").unwrap();
        assert!(p.pick_level == 0.0 && p.pick_tool == PickTool::Swab && p.pick_rate == 90.0 && p.pick_depth == 90.0);
        let e = d.clone().pick_finger();
        assert_eq!(ron::from_str::<Params>(&ron::to_string(&e).unwrap()).unwrap(), e);
        assert_eq!(PickTool::ALL.map(|t| t.index()), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn ui_conversions_round_trip() {
        let mut p = Params::default();
        assert!((p.ear_cm() - 1.75).abs() < 1e-4);
        p.set_ear_cm(4.0);
        assert!((p.ear_cm() - 4.0).abs() < 1e-4);
        p.set_ear_cm(-50.0);
        assert_eq!(p.ear_dist, R_MIN);
        p.set_manual_cm(10.0);
        assert!((p.manual_cm() - 10.0).abs() < 1e-4);
        // 移动频率：停留和移动按同一比例缩放
        let ratio = p.hold_s / p.move_s;
        p.set_moves_per_min(24.0);
        assert!((p.moves_per_min() - 24.0).abs() < 1e-3 && (p.hold_s / p.move_s - ratio).abs() < 1e-4);
        // 换方式时响度随位置变化跟着换；同一个方式不动
        p.level_follow = 0.9;
        p.set_mode(MotionMode::Sweep);
        assert_eq!(p.level_follow, 0.9);
        p.set_mode(MotionMode::Static);
        assert_eq!(p.level_follow, 1.0);
        // 降噪滑条：0 关，其余是分贝数
        p.set_denoise_slider(0.2);
        assert!(!p.denoise && p.denoise_slider() == 0.0);
        p.set_denoise_slider(12.4);
        assert!(p.denoise && p.denoise_db == 12.0 && p.denoise_slider() == 12.0);
    }
}
