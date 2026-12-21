//! 命令行：不带参数启动图形界面；`convert` 转换文件；`align` 看几段音频怎么对齐；`bg` 只生成背景音（雨声）；
//! `breath` 只生成呼吸音；`earpick` 只生成自动掏耳的声音；`scene` 把这三种叠成一段（分段换）；`devices` 列出音频设备；`bench` 测处理速度。

use crate::dsp::engine::{Engine, EngineConfig, PostMode};
use crate::dsp::mix::{self, Voice, MAX_VOICES, PRESETS};
use crate::dsp::params::{BlowTimbre, MotionMode, Params, PickTool, Playback, Via};
use crate::dsp::tables::tables;
use crate::dsp::{FS, FS_USIZE, R_MAX, R_MIN};
use crate::offline::{convert, convert_mix, default_mix_output, default_output, Channel, ConvertOptions, Duo, MixInput, MixOptions};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub const HELP: &str = "auto-asmr —— KU100 双耳 ASMR 空间化（纯 CPU）

用法：
  auto-asmr                          启动图形界面（实时 + 文件转换）
  auto-asmr convert <输入> [选项]    转换一个音频文件（wav / m4a / mp3 / flac / ogg …），输出 WAV
  auto-asmr convert <输入1> <输入2> … [选项]   批量转换：多个文件或文件夹，多线程并行
  auto-asmr convert <输入1> <输入2> --mix [选项]   多音频合成：2–4 个音频各放一个位置（默认一左一右），合成一个文件
  auto-asmr align <输入1> <输入2> … [--channel …]   只看自动对齐的结果：每段从哪里开始用、裁掉多少（不输出音频）
  auto-asmr bg -o <文件> [--duration 秒] [--lufs L] [背景音选项]   只生成背景音（雨声），按 --lufs（默认 −20）定响度
  auto-asmr breath -o <文件> [--duration 秒] [--lufs L] [呼吸音选项]   只生成呼吸音（耳边呼吸 / 吹气）：和转换时加在人声旁边的
                                     一样响，--lufs 是人声的目标响度（默认 −16）；默认枕边呼吸预设
  auto-asmr earpick -o <文件> [--duration 秒] [--lufs L] [自动掏耳选项]   只生成自动掏耳的声音：和转换时加在人声旁边的
                                     一样响，--lufs 是人声的目标响度（默认 −16）；默认棉签预设
  auto-asmr scene -o <文件> [--duration 秒] [--lufs L] [--xfade 秒] [背景音 / 呼吸音 / 自动掏耳选项] [--at 秒 …]
                                     不要人声，把雨声、呼吸音、掏耳叠成一段：--at 开始新的一段，后面的呼吸音 / 掏耳选项
                                     从这里生效（没写的那一种接着上一段），背景音贯穿全程；--file 场景.json 从文件读
  auto-asmr measure <WAV> [--window 秒]   量一个 WAV：时长、响度、峰值、左右耳电平，按段列出（默认每 10 秒）
  auto-asmr mcp                      作为 MCP 服务运行（stdio），让 AI 调用生成、转换和测量，见 doc/mcp.md
  auto-asmr devices                  列出本机的音频输入 / 输出设备
  auto-asmr bench                    测试处理速度

convert 的选项（括号里是默认值）：
  -o <文件>               输出文件（输入名_asmr.wav）；只用于单个文件
 批量（多个输入，或输入是文件夹）
  --out-dir <文件夹>      输出都放进这个文件夹（默认放在各自源文件旁边，重名自动加 _2、_3）
  -j, --jobs <n>          同时转换几个文件（默认 = CPU 逻辑核数）
 多音频合成（几个音频同时播放，各在一个位置；左右移动换成各自固定，忽远忽近 / 上下 / 晃动照常）
  --mix                   把输入的 2–4 个音频合成一个文件（输出：第一个输入名_mix_asmr.wav，或用 -o 指定）
  --pos <位置,…>          各音源的位置，按输入顺序：left / right / front / back / front-left / front-right /
                          back-left / back-right（也可写 左耳 / 右耳 / 正前 / 正后 / 左前 / 右前 / 左后 / 右后），
                          或“方位角[:到头中心的距离 米]”，如 270、45:0.3（0 前 90 右 180 后 270 左）。默认 left,right,front,back
  --mix-gain <dB,…>       各音源的音量增减，在自动对齐响度之后再加（默认都是 0），如 0,-3
  --mix-align             自动对齐：同一首歌的几个版本（前奏长短不同、编曲不同都行），自动找到一起开始唱的地方，
                          从那里叠加，对不上的开头和结尾裁掉；--start / --duration 按对齐之后的时间算
  --mix-balance [0–100]   自动平衡（关）：让几个声音每一段时间都差不多一样响（比如一左一右时左右差不多大），
                          按各自此刻听起来多响（空间化之后）补，最多 ±15 dB；强度越大，忽远忽近的响度起伏越小；
                          数值 = 强度 %，100 = 一样响，50 = 差距减半；不写数值 = 100
  --mix-follow            一起移动：几个音源按 --mode 的方式（穿梭 / 随机走位 / 环绕 / 固定）一起走，彼此相隔 360°/个数
                          （两个时正好相对：一个贴左耳时另一个贴右耳，换边时一个从脸前、一个从脑后绕）；不加就是各自固定
 左右双人（一个音频当成两个人：同一个声音一个在左耳、一个在右耳，第 2 个晚一点；批量时每个文件都这样）
  --duo [毫秒]            第 2 个声音晚多少毫秒（1–300；不写数值 = 80）。30 ms 以下两边容易融成一个声音，
                          50–120 ms 像两个人一前一后地说，150 ms 以上像回声。默认一起移动（两个人按 --mode 的方式
                          一起走、彼此相对，同 --mix-follow）；给了 --pos 就各自固定在这两个位置（--pos left,right =
                          一左一右各自固定）。可以和 --mix-gain、--mix-balance 一起用；输出比原音频长出这段延迟。
                          和 --mix 一起用时是几个音频之间的错开延迟：第 2 个晚这么多毫秒，第 3、4 个晚两倍、三倍
                          （加了 --mix-align 时先对齐、再错开）；位置和排布照 --pos / --mix-follow
  --style ear|ku100|breath|earclean|music   ear=贴耳加强（默认，左右慢慢穿梭，远耳保留少量房间声）
                          ku100=KU100 实录（模拟近耳轻语，随机走位，保留双耳房间反射）
                          breath=呼吸音（近耳呼吸与气流）
                          earclean=掏耳（给棉签 / 挖耳勺 / 刮擦这类触发音用：伸进耳道进进出出，
                          带耳道共鸣和耳内低频，每只耳朵约 15 秒换一次边，目标响度默认 −20 LUFS）；
                          music=听歌（给音乐用：立体声的歌左右声道各当一个声源，摆在左前 45°、右前 45°、离头 75 cm，
                          固定不动，加一点房间声，音色校正到和原声一致，响度和原声一样、最高 −14 LUFS；
                          --mix 两段音频时一左一右各在一边。人声用的效果全部关掉）
  --start <秒> --duration <秒>      只处理一段
  --channel auto|left|right|mix     立体声取哪个声道（auto=更响的那个；--stereo-width 大于 0 时 auto=左右声道都要，
                          多音频合成 / 左右双人里是左右混合）
 听歌（音乐；默认都是关，--style music 一起打开）
  --stereo-width <度>     立体声宽度：立体声输入的左右声道各当一个声源，在声源位置两侧各偏一半（0=关，合成单声道；music 90）
  --tone <0–1>            音色校正：声源固定在一个位置时，把这个方向、距离和房间带来的整体音色偏差均衡掉（0=关；music 1）
  --lowcut <Hz>           低切：输入端高通的转折频率（40；music 20，保住最低的低音）
  --room-lowcut <Hz>      房间声低切：房间声里这个频率以下的不要，低音只留直达声（0=关；music 250）
  --level-match on|off    和原声一样响：目标响度取原声的响度和 --lufs 里较低的那个，峰值超了宁可整体降低也不多压（off；music on）
 背景音（实时生成的雨声，不用录音素材；人声不受影响。界面里叫「背景音」）
  --bg rain-night|off     雨夜预设：四面八方的小到中雨，重心绕着头慢慢转（8D 环绕），身边地上的落地声比参考的 8D 雨声轻一点，
                          不隔窗、没有屋檐滴水，比人声低约 18 dB；后面写的背景音选项再覆盖它
  --bg-level <0–100>      音量（0 = 关）：1–100 对应比人声的目标响度低 40 … 0 dB（雨夜 55 = 低 18 dB）
  --rain <0–100>          雨量：毛毛雨 0.3 mm/h … 暴雨 60 mm/h（对数刻度，35）
  --bg-pan <−100–100>     雨从哪边来：−100 左、0 四周、100 右（0）
  --bg-width <0–100>      包围感：0 只从一个方向来，100 四面八方（100）
  --bg-flow <0–100>       流动：雨声的重心绕着头慢慢转（平均 30 秒一圈），0 不动，50 和参考的 8D 雨声一样（50）
  --bg-indoor <0–100>     隔窗：0 站在雨里，100 关着窗在屋里（0）
  --rain-land <0–100>     落地声：身边地上雨点「噗」的一声，0 = 没有，60 ≈ 参考的 8D 雨声，每格 0.2 dB；
                          屋檐滴水的响度也跟着它（30；旧名 --rain-near 照样能用）
  --rain-drip <0–100>     屋檐滴水「嗒」：越大越快、地方越多（最多 3 处），0 = 没有（0）
  --thunder <0–100>       雷声（可选）：0 = 没有；越大越近、越频繁、越响——1 ≈ 4 分钟一次、8 km 外的闷雷，
                          50 ≈ 77 秒、3.5 km，100 ≈ 25 秒、1.5 km；打开后 3–10 秒内来第一声（0）
 呼吸音（实时生成的耳边呼吸 / 吹气，不用录音素材；人声不受影响，没有人声的地方也在。界面里叫「呼吸音」）
  --blow hot|soft|pillow|pant|ear|nose|off   六个预设各照一段实录：hot = 耳边哈气（每分钟 20 次，吸一口，然后对着耳朵
                          「哈——」一口热气，气流又强又宽）；soft = 轻柔呼吸（每分钟 9 次，纯粹的呼吸、没有吹气，
                          听到的主要是气声本身）；pillow = 枕边呼吸（每分钟 8 次，慢慢地吸、慢慢地呼，
                          呼气时气流吹在耳朵上）；pant = 急促喘息（每分钟 20 次，吸气短而响亮，紧接着一口气流很足的呼气）；
                          ear = 耳边吹气（每分钟 18 次，轻轻吸一口，然后一小口很强的气流吹在耳朵上）；
                          nose = 耳边鼻息（每分钟 7 次，闭着嘴用鼻子呼吸：吸气短而轻，然后一口长而平稳的气流吹在耳朵上）。
                          都贴着一只耳朵、不定时换边，气声比人声低 20 dB（鼻息再轻 10 dB）；后面写的呼吸音选项再覆盖它
  --blow-level <0–100>    音量（0 = 关）：1–100 对应气声比人声的目标响度低 40 … 0 dB（预设 50 = 低 20 dB）；气流在气声之上
  --blow-timbre hot|soft|pillow|pant|blow|nose|deep   音色（一个人、一种呼吸的方式）：hot = 热气（气流又强又宽）；
                          soft = 轻柔（气声为主、气流很轻）；
                          pillow = 枕边（慢而暗）；pant = 喘息（快而亮）；
                          blow = 吹气（气流最猛）；nose = 鼻息（长而平稳的气流，带一点细细的鼻音，气声轻）
                          ——这六种各按一段实录标定；
                          deep = 低沉（枕边降到男声的共振）（pillow）
  --blow-rate <次/分>     呼吸频率：连着呼吸时一分钟几次，一吸一呼算一次；8 = 枕边呼吸的实录，平静时的自然呼吸是 12–16，
                          喘息 / 吹气的实录是 18–20（这两种音色时不时还会停一下）（8）
  --blow-air <0–100>      气流：呼气时气流直接吹到耳朵上的低频「呼呼」声，0 = 没有，75 ≈ 参考实录，100 = 实录里最强的（75）
  --blow-inhale <0–100>   吸气声：0 = 吸气没有声音，50 = 和参考实录一样，100 = 比它响 10 dB（50）
  --blow-tone <0–100>     明暗：50 = 这种音色本来的样子，往 0 更闷，往 100 更亮（50）
  --blow-random <0–100>   不规则：每一口的长短、深浅、停顿、换耳的时机有多随机；0 = 像节拍器，50 ≈ 参考实录（50）
  --blow-dist <厘米>      离耳距离：0.8–15，越近两耳差别越大、气流越足（2）
  --blow-move <次/分>     移动频率：平均每分钟换几次耳朵（不定时，在两口气之间换），0 = 不换（1）
  --blow-side <−100–100>  左右：−100 只在左耳、0 两边一样、100 只在右耳，中间的值偏向那一边（0）
  --blow-mouth <0–100>    口水声：嘴唇分开、舌头离开上颚的那种「嗒」，成簇出现，和气声在同一个位置；0 = 没有，
                          50 = 实录里常见的多少和响度（50）
  --blow-room <0–100>     环境底噪：两口气之间房间和话筒的底噪（两耳不相关），0 = 没有（两口气之间是绝对的静音），
                          1–100 对应比气声低 50 … 10 dB，40 = 实录里的大小（40）
  --blow-rotate <秒>      轮换：像真人那样隔一阵换一种呼吸法，大约每隔这么多秒换一次——长短不一（短的只有它的
                          两三成，长的三四倍），有偏好、会回头，有时只换手法不换音色；等这一口气呼完才换，
                          换音色时停一下。各种做法围绕当前设置取（节奏按那种音色自己的来），音量、左右、
                          环境底噪不变；0 = 不轮换。界面上的偶尔 / 适中 / 频繁 = 150 / 60 / 25（0）
 自动掏耳（实时生成的掏耳朵声，不用录音素材；人声不受影响，没有人声的地方也在。和 --style earclean 不是一回事：
 那个处理的是已经录好的摩擦声）
  --pick swab|scoop|finger|puff|off   四个预设：swab = 棉签掏耳（每分钟 90 下，进进出出，带耳道共鸣和隆隆的耳内低频，
                          一次掏一只耳朵、平均一分钟换一次边）；scoop = 挖耳勺（一下一下地刮，颗粒多而脆，每刮一下一个闷响）；
                          finger = 手指揉耳（两只耳朵一起，很暗、很连续）；puff = 绒毛棒（柔而匀，几乎没有颗粒）。
                          摩擦声都比人声低 12 dB；后面写的自动掏耳选项再覆盖它
  --pick-level <0–100>    音量（0 = 关）：1–100 对应摩擦声比人声的目标响度低 40 … 0 dB（预设 70 = 低 12 dB）；耳内低频在它之上
  --pick-tool swab|scoop|finger|puff|brush   工具：swab = 棉签；scoop = 挖耳勺——这两种各按一段 KU100 实录标定；
                          finger = 手指；puff = 绒毛棒（梵天）；brush = 毛刷——这三种按另一段实录里的三种声音标定（swab）
  --pick-rate <下/分>     频率：一下一下掏的时候一分钟几下（20–300）；实录是每秒 1–2 下，快速来回的那几轮约是它的 3 倍（90）
  --pick-rest <0–100>     停顿：掏一轮之后停多久；0 = 几乎不停，50 ≈ 参考实录，100 = 掏几下歇四五秒（50）
  --pick-depth <0–100>    深浅：最深伸到哪；0 = 只在耳道口，90 ≈ 参考实录，100 = 再深一点（90）
  --pick-lows <0–100>     耳内低频：那只耳朵里的隆隆声 / 闷响，0 = 没有，50 = 和实录一样，每格 0.3 dB（50）
  --pick-grain <0–100>    颗粒：一颗一颗的「咔嗒」有多少，0 = 没有，50 = 和实录一样，100 = 约两倍半那么密（50）
  --pick-tone <0–100>     明暗：50 = 这种工具本来的样子，往 0 更闷，往 100 更亮（50）
  --pick-random <0–100>   不规则：每一下的快慢、轻重、停顿、进出、换耳的时机有多随机；0 = 像节拍器，50 ≈ 参考实录（50）
  --pick-move <次/分>     换耳频率：平均每分钟换几次耳朵（不定时，在两轮之间换），0 = 不换（1）
  --pick-side <−100–100>  左右：−100 只掏左耳、0 两边一样、100 只掏右耳，中间的值偏向那一边（0）
  --pick-both <0–100>     双耳同时：两只耳朵一起掏的机会（每次换的时候定），0 = 一次只掏一只，100 = 一直两只一起（0）
  --pick-rotate <秒>      轮换：像真人那样隔一阵换一种掏法，大约每隔这么多秒换一次——长短不一（短的只有它的
                          两三成，长的三四倍），有偏好、会回头，有时只换手法不换工具；等这一轮掏完才换，
                          换工具时先拿出来停一下。各种做法围绕当前设置取（频率和停顿按那件工具自己的来），
                          音量、左右不变；0 = 不轮换。界面上的偶尔 / 适中 / 频繁 = 150 / 60 / 25（0）
 贴耳感
  --dist <米>             贴耳时嘴到头中心的距离（0.105，离耳约 1.7 cm，ku100 为 0.11）
  --isolation <dB>        远耳额外压低（12，ku100 为 0）      --presence <dB>     近耳临场感（3，ku100 为 4）
  --warmth <dB>           凑近的低频温暖感（5，ku100 为 3.5） --ear-warmth <dB>   近耳低频（4，ku100 为 3）
  --far-lf-cut <dB>       远耳低频再压低（4，ku100 为 0）     --dark <dB>         近耳 5 kHz 压低（0，ku100 为 2）
  --ku100-eq              近耳用 KU100 实测校正曲线
  --breath <dB>           轻声时提升高频气息，保留人声中频，响齿音不额外增强（6，ku100 为 11，0=关闭）
  --breath-deboom <0–12>  呼吸去闷：100–300 Hz 堆积时的最大衰减 dB（0=关，呼吸音预设为 6）
  --breath-tone <0–1>     薄声补偿：按输入的气流低频和高频亮度调节，0=关
  --breath-pause-switch on|off   穿梭达到停留时间后在换气间隙换边（呼吸音预设开启）
  --breath-reach <0–1>    在身前等近处保留部分气声增强，距头中心 20 cm 内最强，65 cm 处淡出（0=仅贴耳，ku100 为 0.9）
  --puff <x>              从原声的送气声提取低频脉冲，只加到靠近声源的那只耳朵（1，ku100 为 0.85，0=关闭）
  --pinna ku100|A…G       耳廓选择：ku100=人工头自己的耳廓；A…G=真人耳廓（挑最像自己耳朵的）；--pinna list 列出（ku100）
  --mouth <cm>            嘴的大小：嘴是约 2 cm 宽的开口而不是一个点，贴耳时耳廓的窄谷变浅（2，0=点声源）
  --far-shadow <dB>       贴耳时远耳 6 kHz 以上再压低（5，0=关闭）
  --soft-near <x>         贴耳轻声：凑到耳边时嗓音均衡成放轻声音，退开时恢复（0.5，0=关闭）
  --concha <dB>           耳甲共鸣：贴耳时近耳 4.3 kHz 的耳甲腔共振（4，0=关闭）
 入耳（掏耳；--inear 为 0 时这一组不起作用）
  --inear <cm>            入耳深度：贴到耳朵上之后最深伸进耳道多少（0=不进耳道；earclean 2.1；最大 2.3）
  --inear-period <秒>     一次伸进去—退出来大约几秒（4）    --inear-random <0–1>  进出的随机程度（0.7）
  --canal <dB>            耳道共鸣：伸得越深共振越高，约 3 → 11 kHz（10，0=关闭）
  --rumble <x>            耳内低频：摩擦 / 触碰在耳道里的低频压力，由输入自己的包络导出（1，0=关闭）
  --muffle <dB>           堵耳闷感：伸进耳道时近耳 2.5 kHz 以上压低（6，0=关闭）
 左右移动
  --mode sweep|random|orbit|static  穿梭 / 随机走位 / 环绕 / 固定（sweep）
  --hold-time <秒> --move-time <秒> 停留、移动时长（2.5、2.5）
  --randomness <0–1>      时长和落点的随机程度（0.1）
  --approach <0–1>        换边时先退远再凑近的概率（0.25）
  --front <0–1>           随机走位：停在正前方的比例（0.08；ku100 0.36）
  --via front|back|alternate|random  从哪里绕（front）
  --ear-angle <度>（100）  --pass-dist <米>（0.2）  --az <度>（270）  --radius <米>（0.35）  --period <秒>（12）
  --level-follow <0–1>    响度随位置变化的程度（按模式：0.2 / 0.5 / 0.3 / 1）
 忽远忽近
  --sway <x>（1）  --sway-period <秒>（4）  --sway-random <0–1>（1）  --sway-follow <x>（1）
  --sway-level <0–1>      退开时耳边音量保留物理衰减的比例（0.45）
  --pause-motion <0–1>    停顿时动作的速度，1=一直在动（0.13）
  --micro <x>             自然晃动幅度（1）
 上下
  --height <度>           嘴相对耳朵向上（正）/ 向下（负）偏多少度，离耳朵的距离不变（0）
  --updown <度>           自动上下的幅度，0=关闭（25）    --updown-period <秒>（9）  --updown-random <0–1>（0.6）
  --over-top <0–1>        换耳时从头顶绕过去的概率（0）
 房间与回放
  --room none|real        KU100 实测真实房间（real）    --wet <dB> 房间声大小（-6，ku100 为 -1.5）
  --static-ambience on|off  固定原声底噪。所有预设默认关闭
  --headphone diffuse|native|<型号>   回放补偿（diffuse）；--headphone list 列出型号
 人声处理
  --denoise [0–100]       输入降噪 RNNoise（关）。数值 = 底噪最多压低多少 dB，如 12；不写数值或 100 = 降到最干净
  --deess <dB>            去齿音最多压低（0，ku100 为 4）       --soft-voice <x>   轻声化（0）
  --sharp-soften <0–8>    强辅音突出时，5 kHz 附近最多收轻多少 dB（3，ku100 为 4，0=关闭）
 输出
  --dry                  保持原声和原音量（自动保留立体声），只做峰值保护；不支持合成、左右双人和走位导出
  --lufs <L>（-16）  --peak <dBTP>（-1）  --max-gr <dB>（8）  --bits 16|24（24）  --seed <n>（1）
  --save-trajectory <csv> 导出实际走位（时间, 方位角, 距离, 不含忽远忽近的距离, 说话活动, 仰角, 入耳深度）
";

/// `--bg` 的预设：rain-night（雨夜）或 off。
fn parse_bg_preset(p: Params, v: Option<&str>) -> Result<Params, String> {
    match v {
        Some("rain-night") | Some("雨夜") | Some("rain") => Ok(p.bg_rain_night()),
        Some("off") | Some("关") => Ok(Params { bg_level: 0.0, ..p }),
        _ => Err("--bg 只能是 rain-night 或 off".into()),
    }
}

/// `--blow` 的预设：hot、soft、pillow、pant、ear、nose 或 off。
fn parse_blow_preset(p: Params, v: Option<&str>) -> Result<Params, String> {
    match v {
        Some("pillow") | Some("枕边呼吸") | Some("breath") => Ok(p.blow_pillow()),
        Some("pant") | Some("急促喘息") => Ok(p.blow_pant()),
        Some("soft") | Some("轻柔呼吸") => Ok(p.blow_soft()),
        Some("hot") | Some("耳边哈气") => Ok(p.blow_hot()),
        Some("ear") | Some("耳边吹气") | Some("blow") => Ok(p.blow_ear()),
        Some("nose") | Some("耳边鼻息") => Ok(p.blow_nose()),
        Some("off") | Some("关") => Ok(Params { blow_level: 0.0, ..p }),
        _ => Err("--blow 只能是 hot、soft、pillow、pant、ear、nose 或 off".into()),
    }
}

/// `--blow-timbre` 的取值。
fn parse_blow_timbre(v: Option<&String>) -> Result<BlowTimbre, String> {
    match v.map(|s| s.to_lowercase()).as_deref() {
        Some("pillow" | "枕边") => Ok(BlowTimbre::Pillow),
        Some("pant" | "喘息") => Ok(BlowTimbre::Pant),
        Some("blow" | "吹气") => Ok(BlowTimbre::Blow),
        Some("nose" | "鼻息") => Ok(BlowTimbre::Nose),
        Some("deep" | "低沉") => Ok(BlowTimbre::Deep),
        Some("soft" | "轻柔") => Ok(BlowTimbre::Soft),
        Some("hot" | "热气") => Ok(BlowTimbre::Hot),
        _ => Err("--blow-timbre 只能是 hot、soft、pillow、pant、blow、nose 或 deep".into()),
    }
}

/// `--pick` 的预设：swab（棉签掏耳）、scoop（挖耳勺）、finger（手指揉耳）、puff（绒毛棒）或 off。
fn parse_pick_preset(p: Params, v: Option<&str>) -> Result<Params, String> {
    match v {
        Some("swab") | Some("棉签") | Some("棉签掏耳") => Ok(p.pick_swab()),
        Some("scoop") | Some("挖耳勺") => Ok(p.pick_scoop()),
        Some("finger") | Some("手指") | Some("手指揉耳") => Ok(p.pick_finger()),
        Some("puff") | Some("绒毛棒") | Some("梵天") => Ok(p.pick_puff()),
        Some("off") | Some("关") => Ok(Params { pick_level: 0.0, ..p }),
        _ => Err("--pick 只能是 swab、scoop、finger、puff 或 off".into()),
    }
}

/// `--pick-tool` 的取值。
fn parse_pick_tool(v: Option<&String>) -> Result<PickTool, String> {
    match v.map(|s| s.to_lowercase()).as_deref() {
        Some("swab" | "棉签") => Ok(PickTool::Swab),
        Some("scoop" | "pick" | "挖耳勺") => Ok(PickTool::Scoop),
        Some("finger" | "手指") => Ok(PickTool::Finger),
        Some("puff" | "绒毛棒" | "梵天") => Ok(PickTool::Puff),
        Some("brush" | "毛刷") => Ok(PickTool::Brush),
        _ => Err("--pick-tool 只能是 swab、scoop、finger、puff 或 brush".into()),
    }
}

fn parse_on_off(value: Option<&String>, name: &str) -> Result<bool, String> {
    match value.map(String::as_str) {
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => Err(format!("{name} 需要 on 或 off")),
    }
}

fn realtime_breath_options(p: &mut Params, args: &[String]) -> Result<(), String> {
    for (i, name) in args.iter().enumerate() {
        let value = args.get(i + 1);
        match name.as_str() {
            "--breath-tone" => p.breath_tone = parse_f(value, name)?.clamp(0.0, 1.0),
            "--breath-deboom" => p.breath_deboom_db = parse_f(value, name)?.clamp(0.0, 12.0),
            "--breath-pause-switch" => p.breath_pause_switch = parse_on_off(value, name)?,
            "--static-ambience" => p.static_ambience = parse_on_off(value, name)?,
            _ => {}
        }
    }
    Ok(())
}

/// 背景音、呼吸音、自动掏耳的选项（convert、bg、breath、earpick 共用）；是这三组里的选项时返回 true。
fn parse_bg_option(p: &mut Params, name: &str, it: &mut std::iter::Peekable<std::slice::Iter<String>>) -> Result<bool, String> {
    if name == "--blow-timbre" {
        p.blow_timbre = parse_blow_timbre(it.next())?;
        return Ok(true);
    }
    if name == "--pick-tool" {
        p.pick_tool = parse_pick_tool(it.next())?;
        return Ok(true);
    }
    let mut f = |lo: f32, hi: f32| parse_f(it.next(), name).map(|v| v.clamp(lo, hi));
    match name {
        "--bg" | "--blow" | "--pick" => {
            it.next();
        }
        "--pick-level" => p.pick_level = f(0.0, 100.0)?,
        "--pick-rate" => p.pick_rate = f(20.0, 300.0)?,
        "--pick-rest" => p.pick_rest = f(0.0, 100.0)?,
        "--pick-depth" => p.pick_depth = f(0.0, 100.0)?,
        "--pick-lows" => p.pick_lows = f(0.0, 100.0)?,
        "--pick-grain" => p.pick_grain = f(0.0, 100.0)?,
        "--pick-tone" => p.pick_tone = f(0.0, 100.0)?,
        "--pick-random" => p.pick_random = f(0.0, 100.0)?,
        "--pick-move" => p.pick_move = f(0.0, 12.0)?,
        "--pick-side" => p.pick_side = f(-100.0, 100.0)?,
        "--pick-both" => p.pick_both = f(0.0, 100.0)?,
        "--pick-rotate" => p.pick_rotate = f(0.0, 3600.0)?,
        "--blow-level" => p.blow_level = f(0.0, 100.0)?,
        "--blow-rate" => p.blow_rate = f(3.0, 30.0)?,
        "--blow-air" => p.blow_air = f(0.0, 100.0)?,
        "--blow-inhale" => p.blow_inhale = f(0.0, 100.0)?,
        "--blow-tone" => p.blow_tone = f(0.0, 100.0)?,
        "--blow-random" => p.blow_random = f(0.0, 100.0)?,
        "--blow-dist" => p.blow_dist = f(0.8, 15.0)?,
        "--blow-move" => p.blow_move = f(0.0, 12.0)?,
        "--blow-side" => p.blow_side = f(-100.0, 100.0)?,
        "--blow-mouth" => p.blow_mouth = f(0.0, 100.0)?,
        "--blow-room" => p.blow_room = f(0.0, 100.0)?,
        "--blow-rotate" => p.blow_rotate = f(0.0, 3600.0)?,
        "--bg-level" => p.bg_level = f(0.0, 100.0)?,
        "--rain" => p.rain = f(0.0, 100.0)?,
        "--bg-pan" => p.bg_pan = f(-100.0, 100.0)?,
        "--bg-width" => p.bg_width = f(0.0, 100.0)?,
        "--bg-indoor" => p.bg_indoor = f(0.0, 100.0)?,
        "--rain-land" | "--rain-near" => p.rain_near = f(0.0, 100.0)?,
        "--bg-flow" => p.bg_flow = f(0.0, 100.0)?,
        "--rain-drip" => p.rain_drip = f(0.0, 100.0)?,
        "--thunder" => p.bg_thunder = f(0.0, 100.0)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `bg`：只生成背景音（雨声），写成双耳 WAV。默认雨夜，响度按 --lufs（默认 −20 LUFS），开头 1 秒淡入、结尾 2 秒淡出。
fn run_bg(args: &[String]) -> Result<(), String> {
    use crate::dsp::dynamics::{Limiter, LoudnessMeter};
    use crate::dsp::rain::Rain;
    let mut p = Params::default().bg_rain_night();
    if let Some(i) = args.iter().position(|a| a == "--bg") {
        p = parse_bg_preset(p, args.get(i + 1).map(|s| s.as_str()))?;
    }
    let (mut out, mut secs, mut lufs, mut bits) = (PathBuf::from("rain_bg.wav"), 60.0f32, -20.0f32, 24u16);
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let name = a.as_str();
        if parse_bg_option(&mut p, name, &mut it)? {
            continue;
        }
        match name {
            "-o" | "--output" => out = PathBuf::from(it.next().ok_or("-o 后面缺少文件名")?),
            "--duration" => secs = parse_f(it.next(), name)?.max(1.0),
            "--lufs" => lufs = parse_f(it.next(), name)?,
            "--bits" => bits = if parse_f(it.next(), name)? as u16 == 16 { 16 } else { 24 },
            "--seed" => p.seed = parse_f(it.next(), name)? as u64,
            _ => return Err(format!("bg 不认识的选项 {name}")),
        }
    }
    if p.bg_level <= 0.0 {
        return Err("背景音是关着的（--bg off 或 --bg-level 0）".into());
    }
    // 只要雨声本身：音量当作 0 dB，响度按 --lufs
    p.bg_level = 100.0;
    let cfg = EngineConfig::new(p.clone(), None);
    let setup = cfg.derived.rain.clone().ok_or("背景音没打开")?;
    let reference = lufs - setup.trim_db;
    let mut rain = Rain::new(setup, p.seed, cfg.derived.playback.as_ref());
    rain.prime_gain(reference);
    let n = (secs * FS) as usize;
    let spec = hound::WavSpec { channels: 2, sample_rate: FS_USIZE as u32, bits_per_sample: bits, sample_format: hound::SampleFormat::Int };
    let mut wav = hound::WavWriter::create(&out, spec).map_err(|e| format!("无法写入 {}：{e}", out.display()))?;
    let full = if bits == 16 { 32767.0 } else { 8_388_607.0 };
    let mut lim = Limiter::new(6.0, 40.0);
    let ld = lim.delay();
    let ceiling = 10f32.powf(-1.0 / 20.0) * 0.97;
    let mut meter = LoudnessMeter::new();
    let (mut l, mut r) = (vec![0f32; 4096], vec![0f32; 4096]);
    let (fi, fo) = (FS_USIZE.min(n / 4), (2 * FS_USIZE).min(n / 3));
    let t0 = std::time::Instant::now();
    let mut i = 0;
    while i < n + ld {
        let m = 4096.min(n + ld - i);
        rain.render(reference, &mut l[..m], &mut r[..m]);
        for k in 0..m {
            let j = i + k;
            let a = if j < fi { 0.5 - 0.5 * (std::f32::consts::PI * j as f32 / fi as f32).cos() } else { 1.0 };
            let left = n.saturating_sub(j);
            let b = if left < fo { 0.5 - 0.5 * (std::f32::consts::PI * left as f32 / fo as f32).cos() } else { 1.0 };
            let (x, y) = lim.process(l[k] * a * b, r[k] * a * b, ceiling);
            if j >= ld {
                meter.push(x, y);
                wav.write_sample((x.clamp(-1.0, 1.0) * full).round() as i32).map_err(|e| e.to_string())?;
                wav.write_sample((y.clamp(-1.0, 1.0) * full).round() as i32).map_err(|e| e.to_string())?;
            }
        }
        i += m;
    }
    wav.finalize().map_err(|e| e.to_string())?;
    println!("{}", crate::dsp::rain::describe(&Params { bg_level: 55.0, ..p.clone() }, false).replace("比人声低 18 dB，", ""));
    println!(
        "完成：{}  ({secs:.1} s，{:.1} LUFS；落地声 {} 个，屋檐滴水 {} 滴，雷 {} 次；生成用时 {:.2} s)",
        out.display(),
        meter.integrated(),
        rain.n_land,
        rain.n_drips,
        rain.thunder_strikes(),
        t0.elapsed().as_secs_f64()
    );
    Ok(())
}

/// `breath` / `earpick`：只生成呼吸音 / 自动掏耳的声音，写成双耳 WAV。默认枕边呼吸 / 棉签预设；响度和转换时加在人声
/// 旁边的一样（`--lufs` 是人声的目标响度，默认 −16），开头 1 秒淡入、结尾 2 秒淡出。
fn run_generator(args: &[String], pick: bool) -> Result<(), String> {
    use crate::dsp::breath::Breath;
    use crate::dsp::dynamics::{Limiter, LoudnessMeter};
    use crate::dsp::earpick::EarPick;
    let cmd = if pick { "earpick" } else { "breath" };
    let mut p = if pick { Params::default().pick_swab() } else { Params::default().blow_pillow() };
    if let Some(i) = args.iter().position(|a| a == "--blow") {
        p = parse_blow_preset(p, args.get(i + 1).map(|s| s.as_str()))?;
    }
    if let Some(i) = args.iter().position(|a| a == "--pick") {
        p = parse_pick_preset(p, args.get(i + 1).map(|s| s.as_str()))?;
    }
    let (mut out, mut secs, mut lufs, mut bits) = (PathBuf::from(format!("{cmd}.wav")), 60.0f32, -16.0f32, 24u16);
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let name = a.as_str();
        if parse_bg_option(&mut p, name, &mut it)? {
            continue;
        }
        match name {
            "-o" | "--output" => out = PathBuf::from(it.next().ok_or("-o 后面缺少文件名")?),
            "--duration" => secs = parse_f(it.next(), name)?.max(1.0),
            "--lufs" => lufs = parse_f(it.next(), name)?,
            "--bits" => bits = if parse_f(it.next(), name)? as u16 == 16 { 16 } else { 24 },
            "--seed" => p.seed = parse_f(it.next(), name)? as u64,
            "--headphone" => {
                p.playback = match it.next().map(|s| s.to_lowercase()).as_deref() {
                    Some("native" | "none" | "ku100") => Playback::Native,
                    Some("diffuse" | "df") => Playback::Diffuse,
                    _ => return Err(format!("{cmd} 的 --headphone 只能是 diffuse 或 native")),
                }
            }
            _ => return Err(format!("{cmd} 不认识的选项 {name}")),
        }
    }
    let cfg = EngineConfig::new(p.clone(), None);
    let (mut breath, mut ear) = (None, None);
    if pick {
        let setup = cfg.derived.pick.clone().ok_or("自动掏耳是关着的（--pick off 或 --pick-level 0）")?;
        let mut k = EarPick::new(setup, p.seed, cfg.derived.playback.as_ref());
        k.prime_gain(lufs);
        ear = Some(k);
    } else {
        let setup = cfg.derived.breath.clone().ok_or("呼吸音是关着的（--blow off 或 --blow-level 0）")?;
        let mut b = Breath::new(setup, p.seed, cfg.derived.playback.as_ref());
        b.prime_gain(lufs);
        breath = Some(b);
    }
    let n = (secs * FS) as usize;
    let spec = hound::WavSpec { channels: 2, sample_rate: FS_USIZE as u32, bits_per_sample: bits, sample_format: hound::SampleFormat::Int };
    let mut wav = hound::WavWriter::create(&out, spec).map_err(|e| format!("无法写入 {}：{e}", out.display()))?;
    let full = if bits == 16 { 32767.0 } else { 8_388_607.0 };
    let mut lim = Limiter::new(6.0, 40.0);
    let ld = lim.delay();
    let ceiling = 10f32.powf(-1.0 / 20.0) * 0.97;
    let mut meter = LoudnessMeter::new();
    let (mut l, mut r) = (vec![0f32; 4096], vec![0f32; 4096]);
    let (fi, fo) = (FS_USIZE.min(n / 4), (2 * FS_USIZE).min(n / 3));
    let t0 = std::time::Instant::now();
    let mut i = 0;
    while i < n + ld {
        let m = 4096.min(n + ld - i);
        l[..m].fill(0.0);
        r[..m].fill(0.0);
        if let Some(b) = &mut breath {
            b.render_add(lufs, &mut l[..m], &mut r[..m]);
        }
        if let Some(k) = &mut ear {
            k.render_add(lufs, &mut l[..m], &mut r[..m]);
        }
        for k in 0..m {
            let j = i + k;
            let a = if j < fi { 0.5 - 0.5 * (std::f32::consts::PI * j as f32 / fi as f32).cos() } else { 1.0 };
            let left = n.saturating_sub(j);
            let b = if left < fo { 0.5 - 0.5 * (std::f32::consts::PI * left as f32 / fo as f32).cos() } else { 1.0 };
            let (x, y) = lim.process(l[k] * a * b, r[k] * a * b, ceiling);
            if j >= ld {
                meter.push(x, y);
                wav.write_sample((x.clamp(-1.0, 1.0) * full).round() as i32).map_err(|e| e.to_string())?;
                wav.write_sample((y.clamp(-1.0, 1.0) * full).round() as i32).map_err(|e| e.to_string())?;
            }
        }
        i += m;
    }
    wav.finalize().map_err(|e| e.to_string())?;
    let (lufs_out, took) = (meter.integrated(), t0.elapsed().as_secs_f64());
    if let Some(b) = &breath {
        println!("{}", crate::dsp::breath::describe(&p, false));
        println!("完成：{}  ({secs:.1} s，{lufs_out:.1} LUFS；呼吸 {} 轮，换耳 {} 次，叹气 {} 次{}；生成用时 {took:.2} s)", out.display(), b.n_breaths, b.n_moves, b.n_sighs, if b.n_rotations() > 0 { format!("，轮换 {} 次（其中换音色 {} 次）", b.n_rotations(), b.n_timbre_changes()) } else { String::new() });
    }
    if let Some(k) = &ear {
        println!("{}", crate::dsp::earpick::describe(&p, false));
        println!("完成：{}  ({secs:.1} s，{lufs_out:.1} LUFS；掏了 {} 轮共 {} 下，换耳 {} 次，颗粒 {} 个{}；生成用时 {took:.2} s)", out.display(), k.n_bouts, k.n_strokes, k.n_moves, k.n_clicks, if k.n_rotations() > 0 { format!("，轮换 {} 次（其中换工具 {} 次）", k.n_rotations(), k.n_tool_changes()) } else { String::new() });
    }
    Ok(())
}

/// `scene`：不要人声，把背景音、呼吸音、自动掏耳叠成一段（见 `crate::scene`）。`--at <秒>` 开始新的一段：后面写的呼吸音 /
/// 掏耳选项从这里生效，没写的那一种接着上一段；背景音选项写在哪里都对整段起作用。`--file 场景.json` 从文件读同样的内容。
fn run_scene(args: &[String]) -> Result<(), String> {
    use crate::scene::{Scene, Segment};
    let mut all = Vec::new();
    let mut rest = Vec::new();
    let mut ai = args.iter();
    while let Some(a) = ai.next() {
        if a == "--file" {
            let path = ai.next().ok_or("--file 后面缺少场景文件")?;
            let text = std::fs::read_to_string(path).map_err(|e| format!("读不了 {path}：{e}"))?;
            all.extend(scene_file_args(&text)?);
        } else {
            rest.push(a.clone());
        }
    }
    all.extend(rest);
    let base = Params::default();
    let (mut bg, mut blow, mut pick) = (base.clone(), base.clone(), base.clone());
    let (mut out, mut secs, mut lufs, mut bits, mut xfade) = (PathBuf::from("scene.wav"), 60.0f32, -16.0f32, 24u16, 3.0f32);
    let (mut seed, mut playback) = (None, None);
    let mut segs = vec![Segment { at: 0.0, blow: None, pick: None }];
    let (mut tb, mut tp) = (false, false);
    let close = |segs: &mut Vec<Segment>, tb: &mut bool, tp: &mut bool, blow: &Params, pick: &Params| {
        let s = segs.last_mut().unwrap();
        if std::mem::take(tb) {
            s.blow = Some(blow.clone());
        }
        if std::mem::take(tp) {
            s.pick = Some(pick.clone());
        }
    };
    let mut it = all.iter().peekable();
    while let Some(a) = it.next() {
        let name = a.as_str();
        match name {
            "--at" => {
                close(&mut segs, &mut tb, &mut tp, &blow, &pick);
                let at = parse_f(it.next(), name)?;
                if at < segs.last().unwrap().at {
                    return Err(format!("--at 要从前往后写：{at} 秒写在了 {} 秒后面", segs.last().unwrap().at));
                }
                segs.push(Segment { at, blow: None, pick: None });
                continue;
            }
            "--bg" => {
                bg = parse_bg_preset(bg, it.next().map(|s| s.as_str()))?;
                continue;
            }
            "--blow" => {
                blow = parse_blow_preset(blow, it.next().map(|s| s.as_str()))?;
                tb = true;
                continue;
            }
            "--pick" => {
                pick = parse_pick_preset(pick, it.next().map(|s| s.as_str()))?;
                tp = true;
                continue;
            }
            _ => {}
        }
        let target = if name.starts_with("--blow") {
            tb = true;
            &mut blow
        } else if name.starts_with("--pick") {
            tp = true;
            &mut pick
        } else {
            &mut bg
        };
        if parse_bg_option(target, name, &mut it)? {
            continue;
        }
        match name {
            "-o" | "--output" => out = PathBuf::from(it.next().ok_or("-o 后面缺少文件名")?),
            "--duration" => secs = parse_f(it.next(), name)?.max(1.0),
            "--lufs" => lufs = parse_f(it.next(), name)?,
            "--xfade" => xfade = parse_f(it.next(), name)?.clamp(0.0, 30.0),
            "--bits" => bits = if parse_f(it.next(), name)? as u16 == 16 { 16 } else { 24 },
            "--seed" => seed = Some(parse_f(it.next(), name)? as u64),
            "--headphone" => {
                playback = Some(match it.next().map(|s| s.to_lowercase()).as_deref() {
                    Some("native" | "none" | "ku100") => Playback::Native,
                    Some("diffuse" | "df") => Playback::Diffuse,
                    _ => return Err("scene 的 --headphone 只能是 diffuse 或 native".into()),
                })
            }
            _ => return Err(format!("scene 不认识的选项 {name}")),
        }
    }
    close(&mut segs, &mut tb, &mut tp, &blow, &pick);
    let fix = |p: &mut Params| {
        if let Some(s) = seed {
            p.seed = s;
        }
        if let Some(pb) = &playback {
            p.playback = pb.clone();
        }
    };
    fix(&mut bg);
    for s in segs.iter_mut() {
        if let Some(p) = s.blow.as_mut() {
            fix(p);
        }
        if let Some(p) = s.pick.as_mut() {
            fix(p);
        }
    }
    let scene = Scene::new(secs, lufs, xfade, Some(bg.clone()), &segs)?;
    let t0 = std::time::Instant::now();
    let rep = scene.write_wav(&out, bits)?;
    let mmss = |t: f32| format!("{}:{:02}", (t / 60.0) as u32, (t % 60.0) as u32);
    if scene.bg.is_some() {
        println!("{}", crate::dsp::rain::describe(&bg, false));
        println!("  全程：落地声 {} 个，屋檐滴水 {} 滴，雷 {} 次", rep.land, rep.drips, rep.thunder);
    }
    for (sp, r) in scene.blow.iter().zip(&rep.blow) {
        println!("[{}–{}] {}", mmss(sp.start), mmss(sp.end), crate::dsp::breath::describe(&sp.params, false));
        println!("  呼吸 {} 轮，换耳 {} 次，叹气 {} 次", r.2, r.3, r.4);
    }
    for (sp, r) in scene.pick.iter().zip(&rep.pick) {
        println!("[{}–{}] {}", mmss(sp.start), mmss(sp.end), crate::dsp::earpick::describe(&sp.params, false));
        println!("  掏了 {} 轮共 {} 下，换耳 {} 次", r.2, r.3, r.4);
    }
    println!("完成：{}  ({secs:.1} s，{:.1} LUFS；生成用时 {:.2} s)", out.display(), rep.lufs, t0.elapsed().as_secs_f64());
    Ok(())
}

/// 场景文件（JSON）展开成命令行选项。最外层的键是整段的选项（`duration`、`output`、`bg`、`rain` …，写不写 `--` 都行），
/// `segments` 是分段的数组，每段必须有 `at`。同一层里预设（`bg` / `blow` / `pick`）先生效，再用其余的覆盖。
fn scene_file_args(text: &str) -> Result<Vec<String>, String> {
    use ron::Value;
    // JSON（不含 null）正好也是 RON 的写法，用已有的 ron 读，不另加依赖
    let v: Value = ron::from_str(text).map_err(|e| format!("场景文件不是合法的 JSON：{e}"))?;
    fn key(k: &Value) -> Result<String, String> {
        match k {
            Value::String(s) => Ok(s.trim_start_matches('-').to_string()),
            _ => Err("场景文件里的键要是字符串".into()),
        }
    }
    fn scalar(k: &str, v: &Value) -> Result<String, String> {
        match v {
            Value::String(s) => Ok(s.clone()),
            Value::Number(n) => Ok(match n {
                ron::value::Number::F64(f) => f.get().to_string(),
                ron::value::Number::F32(f) => f.get().to_string(),
                other => format!("{}", other.into_f64()),
            }),
            Value::Bool(b) => Ok(if *b { "on" } else { "off" }.into()),
            _ => Err(format!("场景文件里 {k} 的值要是数字、字符串或 true / false")),
        }
    }
    fn object(m: &ron::Map, out: &mut Vec<String>, top: bool) -> Result<(), String> {
        let mut items: Vec<(String, &Value)> = Vec::new();
        for (k, v) in m.iter() {
            items.push((key(k)?, v));
        }
        // 预设先生效
        items.sort_by_key(|(k, _)| !matches!(k.as_str(), "at" | "bg" | "blow" | "pick"));
        items.sort_by_key(|(k, _)| k != "at");
        for (k, v) in items {
            if k == "segments" {
                if !top {
                    return Err("segments 只能写在最外层".into());
                }
                continue;
            }
            out.push(format!("--{k}"));
            out.push(scalar(&k, v)?);
        }
        Ok(())
    }
    let Value::Map(m) = &v else { return Err("场景文件最外层要是一个对象 { … }".into()) };
    let mut out = Vec::new();
    object(m, &mut out, true)?;
    if let Some(segs) = m.get(&Value::String("segments".into())) {
        let Value::Seq(list) = segs else { return Err("segments 要是数组 [ … ]".into()) };
        for s in list {
            let Value::Map(sm) = s else { return Err("segments 里每一段要是一个对象 { \"at\": 秒, … }".into()) };
            if sm.get(&Value::String("at".into())).is_none() {
                return Err("segments 里每一段都要写 at（从第几秒开始）".into());
            }
            object(sm, &mut out, false)?;
        }
    }
    Ok(out)
}

/// `measure`：量一个 WAV（本程序的输出都是 WAV）：时长、整段响度、峰值、左右耳各自的电平，再按 `--window` 秒一段列出
/// 每段的左右电平和峰值。给不能"听"的使用者（脚本、AI）核对生成的内容：哪一段有声音、在哪只耳朵、有多响。
fn run_measure(args: &[String]) -> Result<(), String> {
    let mut path = None;
    let mut window = 10.0f32;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--window" => window = parse_f(it.next(), "--window")?.clamp(0.1, 3600.0),
            s if s.starts_with('-') => return Err(format!("measure 不认识的选项 {s}")),
            s => path = Some(PathBuf::from(s)),
        }
    }
    let path = path.ok_or("measure 缺少要量的 WAV 文件")?;
    print!("{}", measure_text(&path, window)?);
    Ok(())
}

/// `measure` 的结果文字。
pub fn measure_text(path: &std::path::Path, window: f32) -> Result<String, String> {
    use crate::dsp::dynamics::LoudnessMeter;
    let mut r = hound::WavReader::open(path).map_err(|e| format!("读不了 {}（只支持 WAV）：{e}", path.display()))?;
    let spec = r.spec();
    let ch = spec.channels.max(1) as usize;
    let sr = spec.sample_rate as usize;
    let x: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>().map_err(|e| e.to_string())?,
        hound::SampleFormat::Int => {
            let full = (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|v| v.map(|v| v as f32 / full)).collect::<Result<_, _>>().map_err(|e| e.to_string())?
        }
    };
    let n = x.len() / ch;
    if n == 0 {
        return Err(format!("{} 是空的", path.display()));
    }
    let lr = |i: usize| (x[i * ch], x[i * ch + if ch > 1 { 1 } else { 0 }]);
    let db = |e: f64, k: usize| if e <= 0.0 { f32::NEG_INFINITY } else { (10.0 * (e / k.max(1) as f64).log10()) as f32 };
    let fmt = |v: f32| if v.is_finite() { format!("{v:.1}") } else { "静音".into() };
    let (mut el, mut er, mut pk) = (0f64, 0f64, 0f32);
    let mut meter = LoudnessMeter::new();
    for i in 0..n {
        let (a, b) = lr(i);
        el += (a * a) as f64;
        er += (b * b) as f64;
        pk = pk.max(a.abs()).max(b.abs());
        if sr == FS_USIZE {
            meter.push(a, b);
        }
    }
    let mut out = format!(
        "文件：{}\n时长 {:.1} s，{} Hz，{} 声道\n整段响度：{}\n峰值：{} dBFS\n左耳 {} dB，右耳 {} dB（左 − 右 {:+.1} dB）\n",
        path.display(),
        n as f32 / sr as f32,
        sr,
        ch,
        if sr == FS_USIZE { format!("{:.1} LUFS", meter.integrated()) } else { "—（只量 48 kHz 的文件）".into() },
        fmt(20.0 * pk.log10()),
        fmt(db(el, n)),
        fmt(db(er, n)),
        db(el, n) - db(er, n)
    );
    let w = ((window * sr as f32) as usize).max(1);
    out += &format!("每 {window} 秒：时间段  左耳 dB  右耳 dB  左−右  峰值 dBFS\n");
    let mut s = 0;
    while s < n {
        let e = (s + w).min(n);
        let (mut a2, mut b2, mut p) = (0f64, 0f64, 0f32);
        for i in s..e {
            let (a, b) = lr(i);
            a2 += (a * a) as f64;
            b2 += (b * b) as f64;
            p = p.max(a.abs()).max(b.abs());
        }
        let (l, r) = (db(a2, e - s), db(b2, e - s));
        let diff = if l.is_finite() && r.is_finite() { format!("{:+.1}", l - r) } else { "—".into() };
        out += &format!("  {:.1}–{:.1} s  {}  {}  {}  {}\n", s as f32 / sr as f32, e as f32 / sr as f32, fmt(l), fmt(r), diff, fmt(20.0 * p.log10()));
        s = e;
    }
    Ok(out)
}

fn parse_f(v: Option<&String>, name: &str) -> Result<f32, String> {
    v.ok_or(format!("{name} 后面缺少数值"))?.parse::<f32>().map_err(|_| format!("{name} 的值不是数字"))
}

/// `--pos` 里的一个位置：预设名（英文或中文），或"方位角[:到头中心的距离 米]"。
fn parse_pos(s: &str) -> Result<Voice, String> {
    const EN: [&str; 8] = ["left", "right", "front", "back", "front-left", "front-right", "back-left", "back-right"];
    let t = s.trim();
    if let Some(i) = EN.iter().position(|n| n.eq_ignore_ascii_case(t)).or_else(|| PRESETS.iter().position(|p| p.0 == t)) {
        return Ok(Voice::preset(i));
    }
    let bad = || format!("--pos 里的 {t:?} 不认识：写 left / right / front / back …，或 方位角[:距离]");
    let (a, d) = match t.split_once(':') {
        Some((a, d)) => (a, Some(d)),
        None => (t, None),
    };
    let az = a.trim().parse::<f32>().map_err(|_| bad())?;
    let dist = match d {
        Some(d) => Some(d.trim().parse::<f32>().map_err(|_| bad())?.clamp(R_MIN, R_MAX)),
        None => None,
    };
    Ok(Voice { az: az.rem_euclid(360.0), dist, gain_db: 0.0 })
}

/// 命令行输出里一个音源的位置说明。
fn voice_text(v: &Voice) -> String {
    let pos = match v.preset_index() {
        Some(i) => PRESETS[i].0.to_string(),
        None => match v.dist {
            Some(d) => format!("方位 {:.0}°、离头中心 {:.0} cm", v.az, d * 100.0),
            None => format!("方位 {:.0}°、贴耳", v.az),
        },
    };
    if v.gain_db != 0.0 {
        format!("{pos}，{:+.1} dB", v.gain_db)
    } else {
        pos
    }
}

pub fn run(args: Vec<String>) -> i32 {
    match args[0].as_str() {
        "convert" => match run_convert(&args[1..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("错误：{e}");
                2
            }
        },
        "bg" => match run_bg(&args[1..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("错误：{e}");
                2
            }
        },
        "measure" => match run_measure(&args[1..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("错误：{e}");
                2
            }
        },
        "mcp" => crate::mcp::serve(),
        "scene" => match run_scene(&args[1..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("错误：{e}");
                2
            }
        },
        "breath" | "earpick" => match run_generator(&args[1..], args[0] == "earpick") {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("错误：{e}");
                2
            }
        },
        "align" => match run_align(&args[1..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("错误：{e}");
                2
            }
        },
        "decode" => match run_decode(&args[1..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("错误：{e}");
                2
            }
        },
        "devices" => {
            crate::realtime::print_devices();
            0
        }
        "rt-test" => {
            // 调试用：用默认设备实时跑几秒（可加 秒数、--buffer 帧数、--style ku100、--denoise）
            let secs = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(5.0);
            let mut p = match style_from_args(&args) {
                Ok((p, _)) => p,
                Err(e) => { eprintln!("{e}"); return 1; }
            };
            p.denoise = args.iter().any(|a| a == "--denoise");
            if let Err(e) = realtime_breath_options(&mut p, &args) {
                eprintln!("{e}");
                return 1;
            }
            let mut o = crate::realtime::RtOptions::default();
            if let Some(i) = args.iter().position(|a| a == "--buffer") {
                o.buffer_frames = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(256);
            }
            // --file <音频>：不用麦克风，改用实时引擎播放文件（试听链路）；--gain <dB>：输出增益
            if let Some(i) = args.iter().position(|a| a == "--gain") {
                p.out_gain_db = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(0.0);
                p.auto_level = false;
            }
            let file = args.iter().position(|a| a == "--file").and_then(|i| args.get(i + 1)).map(PathBuf::from);
            // --listen：不用麦克风，处理系统播放（macOS 的收听）
            let listen = args.iter().any(|a| a == "--listen");
            match crate::realtime::selftest(secs, &o, Arc::new(EngineConfig::new(p, None)), file, listen) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("错误：{e}");
                    2
                }
            }
        }
        "rt-sim" => match run_rt_sim(&args[1..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("错误：{e}");
                2
            }
        },
        "bench" => {
            bench();
            0
        }
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            0
        }
        other => {
            eprintln!("不认识的命令：{other}\n\n{HELP}");
            2
        }
    }
}

fn style_from_args(args: &[String]) -> Result<(Params, f32), String> {
    let p = Params::default();
    let default_lufs = p.target_lufs;
    let Some(i) = args.iter().position(|a| a == "--style") else { return Ok((p, default_lufs)); };
    match args.get(i + 1).map(String::as_str) {
        Some("ear") => Ok((p.style_ear(), default_lufs)),
        Some("ku100") => Ok((p.style_ku100(), default_lufs)),
        Some("breath" | "呼吸音") => Ok((p.style_breath(), crate::dsp::params::BREATH_LUFS)),
        Some("earclean" | "ear-clean" | "掏耳") => Ok((p.style_earclean(), crate::dsp::params::EARCLEAN_LUFS)),
        Some("music" | "听歌") => Ok((p.style_music(), crate::dsp::params::MUSIC_LUFS)),
        _ => Err("--style 只能是 ear、ku100、breath、earclean 或 music".into()),
    }
}

fn run_convert(args: &[String]) -> Result<(), String> {
    let (mut p, mut lufs) = style_from_args(args)?;
    let style_mode = p.mode;
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut out_dir: Option<PathBuf> = None;
    let mut jobs = crate::batch::default_threads();
    let mut output: Option<PathBuf> = None;
    let (mut start, mut duration) = (0.0f64, None);
    let mut channel = Channel::Auto;
    let mut dry = false;
    let (mut bits, mut peak, mut max_gr) = (24u16, -1.0f32, 8.0f32);
    let mut level_follow: Option<f32> = None;
    let mut save_traj: Option<PathBuf> = None;
    let (mut mix_on, mut mix_follow, mut mix_align) = (false, false, false);
    let mut mix_balance = 0.0f32;
    let mut duo_ms = 0.0f32;
    let (mut pos_list, mut gain_list): (Option<String>, Option<String>) = (None, None);
    // 背景音的预设也先生效，后面的背景音选项再覆盖
    if let Some(i) = args.iter().position(|a| a == "--bg") {
        p = parse_bg_preset(p, args.get(i + 1).map(|s| s.as_str()))?;
    }
    // 呼吸音、自动掏耳的预设同理
    if let Some(i) = args.iter().position(|a| a == "--blow") {
        p = parse_blow_preset(p, args.get(i + 1).map(|s| s.as_str()))?;
    }
    if let Some(i) = args.iter().position(|a| a == "--pick") {
        p = parse_pick_preset(p, args.get(i + 1).map(|s| s.as_str()))?;
    }
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let name = a.as_str();
        let f = |it: &mut std::iter::Peekable<std::slice::Iter<String>>| parse_f(it.next(), name);
        if parse_bg_option(&mut p, name, &mut it)? {
            continue;
        }
        match name {
            "-o" | "--output" => output = Some(PathBuf::from(it.next().ok_or("-o 后面缺少文件名")?)),
            "--out-dir" => out_dir = Some(PathBuf::from(it.next().ok_or("--out-dir 后面缺少文件夹")?)),
            "-j" | "--jobs" => jobs = (f(&mut it)? as usize).max(1),
            "--mix" => mix_on = true,
            "--dry" => dry = true,
            "--mix-follow" => mix_follow = true,
            "--mix-align" => mix_align = true,
            "--mix-balance" => {
                mix_balance = 100.0;
                if let Some(v) = it.peek().and_then(|s| s.parse::<f32>().ok()) {
                    mix_balance = v.clamp(0.0, 100.0);
                    it.next();
                }
            }
            "--duo" => {
                duo_ms = mix::DUO_DEFAULT_MS;
                if let Some(v) = it.peek().and_then(|s| s.parse::<f32>().ok()) {
                    duo_ms = v.clamp(0.0, mix::DUO_MAX_MS);
                    it.next();
                }
            }
            "--pos" => pos_list = Some(it.next().ok_or("--pos 后面缺少位置")?.clone()),
            "--mix-gain" => gain_list = Some(it.next().ok_or("--mix-gain 后面缺少数值")?.clone()),
            "--style" => {
                it.next();
            }
            "--start" => start = f(&mut it)? as f64,
            "--duration" => duration = Some(f(&mut it)? as f64),
            "--channel" => channel = parse_channel(it.next().map(|s| s.as_str()).unwrap_or(""))?,
            "--dist" => p.ear_dist = f(&mut it)?.clamp(0.095, 1.0),
            "--isolation" => p.isolation_db = f(&mut it)?,
            "--presence" => p.presence_db = f(&mut it)?,
            "--warmth" => p.warmth_db = f(&mut it)?,
            "--ear-warmth" => p.ear_warmth_db = f(&mut it)?,
            "--far-lf-cut" => p.far_lf_cut_db = f(&mut it)?,
            "--dark" => p.dark_db = f(&mut it)?,
            "--ku100-eq" => p.ku100_eq = true,
            "--breath" => p.breath_db = f(&mut it)?.max(0.0),
            "--breath-deboom" => p.breath_deboom_db = f(&mut it)?.clamp(0.0, 12.0),
            "--breath-tone" => p.breath_tone = f(&mut it)?.clamp(0.0, 1.0),
            "--breath-pause-switch" => p.breath_pause_switch = parse_on_off(it.next(), name)?,
            "--breath-reach" => p.breath_reach = f(&mut it)?.clamp(0.0, 1.0),
            "--puff" => p.puff = f(&mut it)?.max(0.0),
            "--concha" => p.concha_db = f(&mut it)?,
            "--pinna" => {
                let v = it.next().ok_or("--pinna 需要一个名字")?;
                let ps = crate::dsp::pinna::pinnas();
                if v.eq_ignore_ascii_case("list") {
                    println!("ku100（默认，KU100 人工头自己的耳廓）");
                    for q in &ps.items {
                        println!("{}（真人，HUTUBS pp{}）", q.name, q.subject);
                    }
                    return Ok(());
                }
                if v.eq_ignore_ascii_case("ku100") {
                    p.pinna = "KU100".to_string();
                } else if let Some(i) = ps.index(v) {
                    p.pinna = ps.items[i].name.clone();
                } else {
                    return Err(format!("--pinna {v:?} 不认识，用 --pinna list 查看"));
                }
            }
            "--mouth" => p.mouth_cm = f(&mut it)?.clamp(0.0, 8.0),
            "--far-shadow" => p.far_shadow_db = f(&mut it)?.max(0.0),
            "--soft-near" => p.soft_near = f(&mut it)?.max(0.0),
            "--inear" => p.inear_cm = f(&mut it)?.clamp(0.0, crate::dsp::INEAR_MAX_CM),
            "--inear-period" => p.inear_period = f(&mut it)?.max(0.5),
            "--inear-random" => p.inear_random = f(&mut it)?.clamp(0.0, 1.0),
            "--canal" => p.canal_db = f(&mut it)?.clamp(0.0, 24.0),
            "--rumble" => p.rumble = f(&mut it)?.max(0.0),
            "--muffle" => p.muffle_db = f(&mut it)?.max(0.0),
            "--front" => p.front = f(&mut it)?.clamp(0.0, 1.0),
            "--mode" => {
                p.mode = match it.next().map(|s| s.as_str()) {
                    Some("sweep") => MotionMode::Sweep,
                    Some("random") => MotionMode::Random,
                    Some("orbit") => MotionMode::Orbit,
                    Some("static") => MotionMode::Static,
                    _ => return Err("--mode 只能是 sweep / random / orbit / static".into()),
                }
            }
            "--hold-time" => p.hold_s = f(&mut it)?,
            "--move-time" => p.move_s = f(&mut it)?,
            "--randomness" => p.randomness = f(&mut it)?,
            "--approach" => p.approach = f(&mut it)?,
            "--via" => {
                p.via = match it.next().map(|s| s.as_str()) {
                    Some("front") => Via::Front,
                    Some("back") => Via::Back,
                    Some("alternate") => Via::Alternate,
                    Some("random") => Via::Random,
                    _ => return Err("--via 只能是 front / back / alternate / random".into()),
                }
            }
            "--ear-angle" => p.ear_angle = f(&mut it)?,
            "--pass-dist" => p.pass_dist = f(&mut it)?,
            "--az" => p.static_az = f(&mut it)?,
            "--radius" => p.orbit_radius = f(&mut it)?,
            "--period" => p.orbit_period = f(&mut it)?,
            "--level-follow" => level_follow = Some(f(&mut it)?),
            "--sway" => p.sway = f(&mut it)?,
            "--sway-period" => p.sway_period = f(&mut it)?,
            "--sway-random" => p.sway_random = f(&mut it)?,
            "--sway-follow" => p.sway_follow = f(&mut it)?,
            "--sway-level" => p.sway_level = f(&mut it)?,
            "--pause-motion" => p.pause_motion = f(&mut it)?,
            "--micro" => p.micro = f(&mut it)?,
            "--height" => p.height = f(&mut it)?.clamp(-80.0, 85.0),
            "--updown" => p.updown = f(&mut it)?.clamp(0.0, 80.0),
            "--updown-period" => p.updown_period = f(&mut it)?,
            "--updown-random" => p.updown_random = f(&mut it)?,
            "--over-top" => p.over_top = f(&mut it)?.clamp(0.0, 1.0),
            "--room" => {
                p.room = match it.next().map(|s| s.as_str()) {
                    Some("none") => false,
                    Some("real") => true,
                    _ => return Err("--room 只能是 none 或 real".into()),
                }
            }
            "--wet" => p.wet_db = f(&mut it)?,
            "--static-ambience" => p.static_ambience = parse_on_off(it.next(), name)?,
            "--headphone" => {
                let v = it.next().ok_or("--headphone 后面缺少名称")?;
                let norm = |s: &str| s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>();
                p.playback = match v.to_lowercase().as_str() {
                    "diffuse" | "df" => Playback::Diffuse,
                    "native" | "none" | "ku100" => Playback::Native,
                    "list" => {
                        println!("diffuse（通用扩散场补偿）\nnative（不补偿，KU100 原机音色）");
                        for (n, _) in &tables().headphones {
                            println!("{n}");
                        }
                        return Ok(());
                    }
                    _ => {
                        let hits: Vec<&String> = tables().headphones.iter().map(|(n, _)| n).filter(|n| norm(n).contains(&norm(v))).collect();
                        if hits.len() != 1 {
                            return Err(format!("耳机型号 {v:?} 没有唯一匹配，用 --headphone list 查看"));
                        }
                        Playback::Headphone(hits[0].clone())
                    }
                };
            }
            "--denoise" => {
                p.denoise = true;
                if let Some(v) = it.peek().and_then(|s| s.parse::<f32>().ok()) {
                    p.denoise = v > 0.0; // 0 = 关闭
                    p.denoise_db = v.clamp(0.0, crate::dsp::params::DENOISE_MAX_DB);
                    it.next();
                }
            }
            "--deess" => p.deess_db = f(&mut it)?,
            "--sharp-soften" => p.sharp_soften_db = f(&mut it)?.clamp(0.0, 8.0),
            "--soft-voice" => p.soft_voice = f(&mut it)?,
            "--stereo-width" => p.stereo_width = f(&mut it)?.clamp(0.0, 180.0),
            "--tone" => p.tone = f(&mut it)?.clamp(0.0, 1.0),
            "--lowcut" => p.lowcut_hz = f(&mut it)?.clamp(5.0, 400.0),
            "--room-lowcut" => p.room_lowcut_hz = f(&mut it)?.clamp(0.0, 4000.0),
            "--level-match" => p.level_match = parse_on_off(it.next(), name)?,
            "--lufs" => lufs = f(&mut it)?,
            "--peak" => peak = f(&mut it)?,
            "--max-gr" => max_gr = f(&mut it)?,
            "--bits" => bits = if f(&mut it)? as u16 == 16 { 16 } else { 24 },
            "--seed" => p.seed = f(&mut it)? as u64,
            "--save-trajectory" => save_traj = Some(PathBuf::from(it.next().ok_or("--save-trajectory 后面缺少文件名")?)),
            _ if name.starts_with('-') => return Err(format!("不认识的选项 {name}")),
            _ => inputs.push(PathBuf::from(name)),
        }
    }
    p.level_follow = match level_follow {
        Some(v) => v,
        None if p.mode == style_mode => p.level_follow,
        None => Params::default_level_follow(p.mode),
    };
    let duo_on = duo_ms > 0.0;
    if dry && (mix_on || duo_on || save_traj.is_some()) {
        return Err("--dry 不能与 --mix、--duo 或 --save-trajectory 同时使用".into());
    }
    if mix_align && !mix_on {
        return Err("--mix-align 只用于多音频合成，请同时加 --mix".into());
    }
    if (pos_list.is_some() || gain_list.is_some() || mix_follow || mix_balance > 0.0) && !mix_on && !duo_on {
        return Err("--pos / --mix-gain / --mix-follow / --mix-balance 只用于多音频合成（--mix）或左右双人（--duo）".into());
    }
    if mix_follow && pos_list.is_some() {
        return Err("一起移动时位置由 --mode 的走位决定，不能再用 --pos".into());
    }
    // 左右双人：两个声音的位置和音量（默认左耳、右耳）
    // 和 --mix 一起用时 --duo 是几个音频之间的错开延迟（见下面合成那里），不是左右双人
    let duo = if duo_on && !mix_on {
        let mut voices = [Voice::preset(0), Voice::preset(1)];
        if let Some(s) = &pos_list {
            let v = s.split(',').filter(|x| !x.trim().is_empty()).map(parse_pos).collect::<Result<Vec<Voice>, String>>()?;
            if v.len() > 2 {
                return Err(format!("左右双人只有两个声音，--pos 给了 {} 个位置", v.len()));
            }
            voices[..v.len()].copy_from_slice(&v);
        }
        if let Some(s) = &gain_list {
            let g = s.split(',').map(|x| x.trim().parse::<f32>().map_err(|_| format!("--mix-gain 里的 {:?} 不是数字", x.trim()))).collect::<Result<Vec<f32>, String>>()?;
            if g.len() > 2 {
                return Err(format!("左右双人只有两个声音，--mix-gain 给了 {} 个数值", g.len()));
            }
            for (v, g) in voices.iter_mut().zip(g) {
                v.gain_db = g;
            }
        }
        if save_traj.is_some() {
            return Err("左右双人不支持 --save-trajectory".into());
        }
        // 左右双人默认一起移动（同界面上打开左右双人时）；给了位置就各自固定在那里
        let follow = mix_follow || pos_list.is_none();
        let d = Duo { voices, follow, balance: mix_balance / 100.0, ..Duo::new(duo_ms) };
        let pos = if follow { "一起移动，彼此相对".to_string() } else { format!("{} / {}", voice_text(&voices[0]), voice_text(&voices[1])) };
        eprintln!("左右双人：第 2 个声音晚 {duo_ms:.0} ms（{pos}）{}", if mix_balance > 0.0 { format!("，自动平衡 {mix_balance:.0}%") } else { String::new() });
        Some(d)
    } else {
        None
    };
    if mix_on {
        if out_dir.is_some() {
            return Err("多音频合成只输出一个文件，请用 -o 指定，不能用 --out-dir".into());
        }
        if save_traj.is_some() {
            return Err("多音频合成不支持 --save-trajectory".into());
        }
        let inputs = crate::batch::expand_inputs(&inputs);
        if inputs.len() < 2 || inputs.len() > MAX_VOICES {
            return Err(format!("多音频合成需要 2–{MAX_VOICES} 个音频，现在是 {} 个", inputs.len()));
        }
        let mut voices: Vec<Voice> = Vec::new();
        if let Some(s) = &pos_list {
            for part in s.split(',').filter(|x| !x.trim().is_empty()) {
                voices.push(parse_pos(part)?);
            }
            if voices.len() > inputs.len() {
                return Err(format!("--pos 给了 {} 个位置，但只有 {} 个音频", voices.len(), inputs.len()));
            }
        }
        while voices.len() < inputs.len() {
            let v = mix::default_voice(&voices);
            voices.push(v);
        }
        if let Some(s) = &gain_list {
            let g = s.split(',').map(|x| x.trim().parse::<f32>().map_err(|_| format!("--mix-gain 里的 {:?} 不是数字", x.trim()))).collect::<Result<Vec<f32>, String>>()?;
            if g.len() > inputs.len() {
                return Err(format!("--mix-gain 给了 {} 个数值，但只有 {} 个音频", g.len(), inputs.len()));
            }
            for (v, g) in voices.iter_mut().zip(g) {
                v.gain_db = g;
            }
        }
        let mut opts = ConvertOptions::new(inputs[0].clone());
        opts.output = output.unwrap_or_else(|| default_mix_output(&inputs[0]));
        opts.start = start;
        opts.duration = duration;
        opts.channel = channel;
        opts.bits = bits;
        opts.lufs = lufs;
        opts.peak_db = peak;
        opts.max_gr_db = max_gr;
        let items: Vec<MixInput> = inputs.iter().cloned().zip(voices.iter().copied()).map(|(path, voice)| MixInput { path, voice }).collect();
        if mix_follow {
            eprintln!("多音频合成 {} 个音频，一起移动（彼此相隔 {:.0}°）：", items.len(), 360.0 / items.len() as f32);
        } else {
            eprintln!("多音频合成 {} 个音频，各自固定：", items.len());
        }
        for (k, it) in items.iter().enumerate() {
            let pos = if mix_follow { format!("+{:.0}°{}", 360.0 * k as f32 / items.len() as f32, if it.voice.gain_db != 0.0 { format!("，{:+.1} dB", it.voice.gain_db) } else { String::new() }) } else { voice_text(&it.voice) };
            eprintln!("  {}. {}（{pos}）", k + 1, it.path.display());
        }
        let mut last = -1i32;
        if mix_align {
            eprintln!("  先自动对齐（--start / --duration 按对齐之后的时间算）");
        }
        if mix_balance > 0.0 {
            eprintln!("  自动平衡 {mix_balance:.0}%（按短时响度让几段一样响）");
        }
        if duo_on {
            let list: Vec<String> = (1..items.len()).map(|k| format!("第 {} 个晚 {:.0} ms", k + 1, duo_ms * k as f32)).collect();
            eprintln!("  错开：{}{}", list.join("，"), if mix_align { "（在对齐之后）" } else { "" });
        }
        let delays = mix::stagger_delays(duo_ms, items.len());
        let mo = MixOptions { follow: mix_follow, align: mix_align, balance: mix_balance / 100.0, delays };
        let rep = convert_mix(&opts, &items, &p, mo, Arc::new(AtomicBool::new(false)), |f, stage| {
            let pc = (f * 100.0) as i32;
            if pc / 10 != last / 10 {
                eprintln!("  {stage} {pc}%");
                last = pc;
            }
        })?;
        if !rep.channel_note.is_empty() {
            println!("{}", rep.channel_note);
        }
        if !rep.align_note.is_empty() {
            println!("{}", rep.align_note);
        }
        if !rep.balance_note.is_empty() {
            println!("{}", rep.balance_note);
        }
        if !rep.level_note.is_empty() {
            println!("{}", rep.level_note);
        }
        if !rep.bg_note.is_empty() {
            println!("{}", rep.bg_note);
        }
        println!(
            "完成：{}  ({:.1} s，{:.1} LUFS，真峰值 {:.1} dBTP，限制器最多压 {:.1} dB；说话平均占 {:.0}%，{}；用时 {:.1} s)",
            opts.output.display(),
            rep.seconds,
            rep.lufs,
            rep.true_peak_db,
            rep.max_gr_db,
            rep.speech_pct,
            if mix_follow {
                format!("一起换边 {} 次（其中从头顶绕 {} 次），往后让 {} 次，上下换位 {} 次", rep.n_moves, rep.n_tops, rep.n_sways, rep.n_updowns)
            } else {
                format!("往后让共 {} 次，上下换位共 {} 次", rep.n_sways, rep.n_updowns)
            },
            rep.elapsed_s
        );
        return Ok(());
    }
    let is_batch = inputs.len() > 1 || inputs.iter().any(|p| p.is_dir()) || out_dir.is_some();
    let inputs = crate::batch::expand_inputs(&inputs);
    if inputs.is_empty() {
        return Err("缺少输入文件".into());
    }
    if is_batch {
        if output.is_some() {
            return Err("批量转换不能用 -o，请用 --out-dir 指定输出文件夹".into());
        }
        if save_traj.is_some() {
            return Err("批量转换不支持 --save-trajectory".into());
        }
        if let Some(d) = &out_dir {
            std::fs::create_dir_all(d).map_err(|e| format!("无法创建 {}：{e}", d.display()))?;
        }
        let outs = crate::batch::plan_outputs(&inputs, out_dir.as_deref());
        let items: Vec<ConvertOptions> = inputs
            .iter()
            .zip(outs)
            .map(|(inp, out)| {
                let mut o = ConvertOptions::new(inp.clone());
                o.output = out;
                o.start = start;
                o.duration = duration;
                o.channel = channel;
                o.bits = bits;
                o.lufs = lufs;
                o.peak_db = peak;
                o.max_gr_db = max_gr;
                o.duo = duo;
                o.dry = dry;
                o
            })
            .collect();
        let n = items.len();
        let workers = jobs.min(n);
        eprintln!("批量转换 {n} 个文件，{workers} 个线程并行");
        let t0 = std::time::Instant::now();
        let n_done = std::sync::atomic::AtomicUsize::new(0);
        let n_fail = std::sync::atomic::AtomicUsize::new(0);
        let cpu = std::sync::Mutex::new(0f64);
        let est = crate::batch::estimates(&items);
        crate::batch::run(&items, &est, &p, jobs, &Arc::new(AtomicBool::new(false)), |_, _, _| {}, |i, r| {
            let k = n_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            match r {
                Ok(rep) => {
                    *cpu.lock().unwrap() += rep.elapsed_s;
                    println!("[{k}/{n}] 完成：{}  ({:.1} s，{:.1} LUFS，真峰值 {:.1} dBTP；用时 {:.1} s)", items[i].output.display(), rep.seconds, rep.lufs, rep.true_peak_db, rep.elapsed_s);
                }
                Err(e) => {
                    n_fail.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    println!("[{k}/{n}] 失败：{}：{e}", items[i].input.display());
                }
            }
        });
        let wall = t0.elapsed().as_secs_f64();
        let cpu = *cpu.lock().unwrap();
        println!("全部完成：成功 {}，失败 {}；总用时 {wall:.1} s，各文件用时合计 {cpu:.1} s（平均同时在转换 {:.1} 个文件）", n - n_fail.load(std::sync::atomic::Ordering::Relaxed), n_fail.load(std::sync::atomic::Ordering::Relaxed), cpu / wall.max(1e-9));
        return if n_fail.load(std::sync::atomic::Ordering::Relaxed) > 0 { Err("有文件转换失败".into()) } else { Ok(()) };
    }
    let input = inputs.into_iter().next().unwrap();
    let mut opts = ConvertOptions::new(input.clone());
    opts.output = output.unwrap_or_else(|| default_output(&input));
    opts.start = start;
    opts.duration = duration;
    opts.channel = channel;
    opts.bits = bits;
    opts.lufs = lufs;
    opts.peak_db = peak;
    opts.max_gr_db = max_gr;
    opts.save_trajectory = save_traj;
    opts.duo = duo;
    opts.dry = dry;
    let mut last = -1i32;
    let rep = convert(&opts, &p, Arc::new(AtomicBool::new(false)), |f, stage| {
        let pc = (f * 100.0) as i32;
        if pc / 10 != last / 10 {
            eprintln!("  {stage} {pc}%");
            last = pc;
        }
    })?;
    for note in [&rep.channel_note, &rep.duo_note, &rep.balance_note, &rep.level_note, &rep.bg_note] {
        if !note.is_empty() {
            println!("{note}");
        }
    }
    println!(
        "完成：{}  ({:.1} s，{:.1} LUFS，真峰值 {:.1} dBTP，限制器最多压 {:.1} dB；说话占 {:.0}%，换耳 {} 次（其中从头顶绕 {} 次），往后让 {} 次，上下换位 {} 次{}；用时 {:.1} s)",
        opts.output.display(),
        rep.seconds,
        rep.lufs,
        rep.true_peak_db,
        rep.max_gr_db,
        rep.speech_pct,
        rep.n_moves,
        rep.n_tops,
        rep.n_sways,
        rep.n_updowns,
        if p.inear_cm > 0.0 { format!("，伸进耳道 {} 次", rep.n_strokes) } else { String::new() },
        rep.elapsed_s
    );
    Ok(())
}

/// 调试用：不经过声卡，把一个文件按"主播模式"（实时引擎：没有预读、说话检测现学现用）跑一遍，
/// 打印走位统计；可以模拟小音量麦克风（--gain）、底噪（--noise）、说得少（--sparse）、开头静音（--lead）。
///   auto-asmr rt-sim <音频> [--duration 秒] [--gain dB] [--noise dBFS] [--sparse 说秒/停秒] [--lead 秒]
///                    [--style ku100] [--mode …] [--pause-motion x] [--denoise [dB]] [--no-level]
///                    [--bg rain-night] [--blow hot|soft|pillow|pant|ear] [--pick swab|scoop|finger|puff]
///                    [--manual "秒:方位角,距离,高度;…;秒:auto"] [-o 输出.wav]
fn run_rt_sim(args: &[String]) -> Result<(), String> {
    let (mut p, _) = style_from_args(args)?;
    let get = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1));
    let getf = |name: &str| get(name).and_then(|v| v.parse::<f32>().ok());
    realtime_breath_options(&mut p, args)?;
    // 背景音、呼吸音的预设（主播模式里它们和人声一起出）
    if let Some(v) = get("--bg") {
        p = parse_bg_preset(p, Some(v.as_str()))?;
    }
    if let Some(v) = get("--blow") {
        p = parse_blow_preset(p, Some(v.as_str()))?;
    }
    if let Some(v) = get("--pick") {
        p = parse_pick_preset(p, Some(v.as_str()))?;
    }
    let input = PathBuf::from(args.first().ok_or("缺少输入文件")?);
    let mut opts = ConvertOptions::new(input);
    opts.duration = getf("--duration").map(|v| v as f64);
    opts.start = getf("--start").unwrap_or(0.0) as f64;
    if let Some(m) = get("--mode") {
        p.mode = match m.as_str() {
            "random" => MotionMode::Random,
            "orbit" => MotionMode::Orbit,
            "static" => MotionMode::Static,
            _ => MotionMode::Sweep,
        };
        p.level_follow = Params::default_level_follow(p.mode);
    }
    if let Some(v) = getf("--pause-motion") {
        p.pause_motion = v;
    }
    if let Some(v) = getf("--micro") {
        p.micro = v;
    }
    if let Some(i) = args.iter().position(|a| a == "--denoise") {
        p.denoise = true;
        if let Some(v) = args.get(i + 1).and_then(|v| v.parse::<f32>().ok()) {
            p.denoise_db = v.clamp(1.0, crate::dsp::params::DENOISE_MAX_DB);
        }
    }
    if let Some(v) = getf("--height") {
        p.height = v;
    }
    if let Some(v) = getf("--updown") {
        p.updown = v;
    }
    if let Some(v) = getf("--over-top") {
        p.over_top = v;
    }
    let (mut x, _) = crate::offline::load_mono(&opts, &AtomicBool::new(false))?;
    let g = crate::dsp::db_to_lin(getf("--gain").unwrap_or(0.0));
    for v in x.iter_mut() {
        *v *= g;
    }
    if let Some(sp) = get("--sparse") {
        // "1.5/4"：每说 1.5 秒，插入 4 秒静音
        let mut it = sp.split('/').filter_map(|v| v.parse::<f32>().ok());
        let (on, off) = (it.next().unwrap_or(1.5), it.next().unwrap_or(4.0));
        let (n_on, n_off) = ((on * FS) as usize, (off * FS) as usize);
        let mut y = Vec::with_capacity(x.len() * 3);
        for c in x.chunks(n_on.max(1)) {
            y.extend_from_slice(c);
            y.extend(std::iter::repeat(0.0).take(n_off));
        }
        if let Some(d) = opts.duration {
            y.truncate((d * FS as f64) as usize);
        }
        x = y;
    }
    if let Some(l) = getf("--lead") {
        let mut y = vec![0f32; (l * FS) as usize];
        y.extend_from_slice(&x);
        x = y;
    }
    if let Some(n) = getf("--noise") {
        let a = crate::dsp::db_to_lin(n) * 3f32.sqrt(); // 均匀分布白噪声，有效值 n dBFS
        let mut seed = 7u32;
        for v in x.iter_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *v += a * ((seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0);
        }
    }
    if args.iter().any(|a| a == "--no-level") {
        p.auto_level = false;
    }
    // --manual "0:270,0.105,0;3:90,0.105,30;6:auto"：按时间表（秒:方位角,到头中心的距离,高度）切到手动并摆位，
    // "auto" 切回自动——用来测试手动摆位
    let mut script: Vec<(f32, Option<[f32; 3]>)> = get("--manual")
        .map(|s| {
            s.split(';')
                .filter_map(|e| {
                    let (t, v) = e.split_once(':')?;
                    let t = t.trim().parse::<f32>().ok()?;
                    if v.trim() == "auto" {
                        return Some((t, None));
                    }
                    let f: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    (f.len() >= 2).then(|| (t, Some([f[0], f[1], f.get(2).copied().unwrap_or(0.0)])))
                })
                .collect()
        })
        .unwrap_or_default();
    let auto_mode = p.mode;
    let mut cur = p.clone();
    let mut cfg = Arc::new(EngineConfig::new(p, None));
    let mut eng = Engine::new(cfg.clone(), PostMode::Realtime, 0.0);
    eng.set_live(!args.iter().any(|a| a == "--strict")); // --strict：动作严格跟着说话（试听 / 修复前的行为）
    eng.trace = Some(Vec::new());
    let (mut l, mut r) = (vec![0f32; x.len()], vec![0f32; x.len()]);
    for (i, c) in x.chunks(128).enumerate() {
        let o = i * 128;
        while script.first().map_or(false, |e| e.0 <= o as f32 / FS) {
            match script.remove(0).1 {
                Some([az, d, tilt]) => {
                    cur.mode = MotionMode::Manual;
                    (cur.manual_az, cur.manual_dist, cur.manual_tilt) = (az, d, tilt);
                }
                None => cur.mode = auto_mode,
            }
            cfg = Arc::new(EngineConfig::new(cur.clone(), Some(&cfg)));
            eng.set_config(cfg.clone());
        }
        eng.process(c, &mut l[o..o + c.len()], &mut r[o..o + c.len()]);
    }
    let tr = eng.trace.take().unwrap_or_default();
    // 每 0.5 秒一个字符：L / R 贴在左 / 右耳边，l / r 偏左 / 偏右，^ 正前，v 正后，T 头顶；下一行是说话检测（# 说话，. 停顿）
    let per = (0.5 / crate::dsp::CTRL_DT) as usize;
    let (mut line, mut acts) = (String::new(), String::new());
    for c in tr.chunks(per) {
        let m = c[c.len() / 2];
        let ce = m[5].to_radians().cos();
        let s = m[1].to_radians().sin() * ce;
        let f = m[1].to_radians().cos() * ce;
        line.push(if m[5] > 55.0 {
            'T'
        } else if s < -0.85 {
            'L'
        } else if s > 0.85 {
            'R'
        } else if s < -0.3 {
            'l'
        } else if s > 0.3 {
            'r'
        } else if f > 0.0 {
            '^'
        } else {
            'v'
        });
        let a = c.iter().map(|v| v[4]).sum::<f32>() / c.len() as f32;
        acts.push(if a > 0.6 {
            '#'
        } else if a > 0.2 {
            '+'
        } else {
            '.'
        });
    }
    let secs = x.len() as f32 / FS;
    println!("主播模式模拟 {secs:.1} s（每个字符 0.5 s）");
    for (a, b) in line.as_bytes().chunks(120).zip(acts.as_bytes().chunks(120)) {
        println!("  位置 {}", String::from_utf8_lossy(a));
        println!("  说话 {}", String::from_utf8_lossy(b));
    }
    let speech = 100.0 * eng.n_speech as f32 / eng.n_blocks.max(1) as f32;
    let rms = |v: &[f32]| (v.iter().map(|a| (a * a) as f64).sum::<f64>() / v.len().max(1) as f64).sqrt() as f32;
    println!(
        "  说话占 {speech:.0}%，换耳 {} 次，往后让 {} 次；输入有效值 {:.1} dBFS，输出有效值 {:.1} dBFS",
        eng.tele.n_moves,
        eng.tele.n_sways,
        crate::dsp::lin_to_db(rms(&x)),
        crate::dsp::lin_to_db(rms(&l).max(rms(&r)))
    );
    if cur.inear_cm > 0.0 && !tr.is_empty() {
        // 入耳（掏耳）：在耳道里的时间占比、深度的中位数
        let mut d: Vec<f32> = tr.iter().map(|v| v[6] * 100.0).collect();
        d.sort_by(|a, b| a.total_cmp(b));
        let inside = d.iter().filter(|&&v| v > 0.3).count() as f32 / d.len() as f32;
        println!("  伸进耳道 {} 次，{:.0}% 的时间在耳道里，深度中位 {:.1} cm、最深 {:.1} cm", eng.tele.n_strokes, 100.0 * inside, d[d.len() / 2], d[d.len() - 1]);
    }
    if let Some(out) = get("-o") {
        let spec = hound::WavSpec { channels: 2, sample_rate: FS_USIZE as u32, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(out, spec).map_err(|e| e.to_string())?;
        for (a, b) in l.iter().zip(r.iter()) {
            w.write_sample((a.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32).map_err(|e| e.to_string())?;
            w.write_sample((b.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32).map_err(|e| e.to_string())?;
        }
        w.finalize().map_err(|e| e.to_string())?;
        println!("  已写出 {out}");
    }
    Ok(())
}

/// 调试用：只解码并取成 48 kHz 单声道，写成 WAV（用来核对解码器）。
/// 加 `--denoise [dB]` 时再过一遍输入降噪（不做空间化），可以单独听降噪的效果。
fn parse_channel(s: &str) -> Result<Channel, String> {
    match s {
        "auto" => Ok(Channel::Auto),
        "left" => Ok(Channel::Left),
        "right" => Ok(Channel::Right),
        "mix" => Ok(Channel::Mix),
        _ => Err("--channel 只能是 auto / left / right / mix".into()),
    }
}

/// `align`：整段解码几段音频（和合成试听一样），自动对齐，打印每段从哪里开始用、裁掉多少，以及各项得分。
fn run_align(args: &[String]) -> Result<(), String> {
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut channel = Channel::Auto;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--channel" => channel = parse_channel(it.next().map(|s| s.as_str()).unwrap_or(""))?,
            s if s.starts_with('-') => return Err(format!("align 不认识的选项：{s}")),
            s => inputs.push(PathBuf::from(s)),
        }
    }
    if inputs.len() < 2 || inputs.len() > MAX_VOICES {
        return Err(format!("align 需要 2–{MAX_VOICES} 个音频"));
    }
    let t0 = std::time::Instant::now();
    let mut monos = Vec::new();
    for p in &inputs {
        let mut o = ConvertOptions::new(p.clone());
        o.channel = channel;
        let (m, _) = crate::offline::load_mono(&o, &AtomicBool::new(false)).map_err(|e| format!("{}：{e}", p.display()))?;
        monos.push(m);
    }
    let t1 = std::time::Instant::now();
    let refs: Vec<&[f32]> = monos.iter().map(|m| m.as_slice()).collect();
    let al = crate::dsp::align::align(&refs)?;
    let names: Vec<String> = inputs.iter().map(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()).collect();
    println!("{}", al.describe(&names, false));
    for (k, q) in al.pairs.iter().enumerate() {
        println!(
            "  第 {} 段相对第 1 段：偏移 {:+.4} s（{}），得分 {:.3}（次好 {:.3}，{:.2} 倍），重叠部分相关 {:.2}，几处偏移相差 {:.1} ms，{}",
            k + 2,
            q.offset as f64 / FS as f64,
            if q.exact { "逐样本" } else { "按起音包络" },
            q.score,
            q.second,
            q.score / q.second.max(1e-6),
            q.local_r,
            q.drift_ms,
            if q.reliable { "可靠" } else { "不可靠" }
        );
    }
    println!("解码 {:.2} s，对齐 {:.2} s", (t1 - t0).as_secs_f64(), t1.elapsed().as_secs_f64());
    Ok(())
}

fn run_decode(args: &[String]) -> Result<(), String> {
    let input = PathBuf::from(args.first().ok_or("缺少输入文件")?);
    let out = args.iter().position(|a| a == "-o").and_then(|i| args.get(i + 1)).map(PathBuf::from).unwrap_or_else(|| input.with_extension("decoded.wav"));
    let mut opts = ConvertOptions::new(input);
    if let Some(i) = args.iter().position(|a| a == "--duration") {
        opts.duration = args.get(i + 1).and_then(|v| v.parse().ok());
    }
    let (mut mono, note) = crate::offline::load_mono(&opts, &AtomicBool::new(false))?;
    if let Some(i) = args.iter().position(|a| a == "--denoise") {
        let mut p = Params::default();
        if let Some(v) = args.get(i + 1).and_then(|v| v.parse::<f32>().ok()) {
            p.denoise_db = v.clamp(1.0, crate::dsp::params::DENOISE_MAX_DB);
        }
        let mix = p.denoise_mix();
        let mut d = crate::dsp::voice::Denoiser::new();
        // 降噪器有 20 ms 的固定时延：多喂 20 ms 的静音，再把开头的 20 ms 去掉，输出与输入对齐
        mono.extend(std::iter::repeat(0.0).take(crate::dsp::voice::DENOISE_DELAY));
        let y: Vec<f32> = mono.iter().map(|&v| d.process(v, mix)).collect();
        mono = y[crate::dsp::voice::DENOISE_DELAY..].to_vec();
    }
    let spec = hound::WavSpec { channels: 1, sample_rate: FS_USIZE as u32, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(&out, spec).map_err(|e| e.to_string())?;
    for v in &mono {
        w.write_sample((v.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())?;
    println!("{note}\n解码 {:.2} s -> {}", mono.len() as f32 / FS, out.display());
    Ok(())
}

pub use crate::dsp::testsig::{test_scratch, test_voice};

fn bench() {
    let x = test_voice(30.0);
    // 掏耳预设用刮擦声来测（给触发音用的），其余用人声
    let scratch = test_scratch(30.0);
    let cases: [(&str, Params); 7] = [
        ("贴耳加强（默认）", Params::default()),
        ("贴耳加强 + 雨夜背景音", Params::default().bg_rain_night()),
        ("贴耳加强 + 雨（落地声 100、屋檐滴水 100、暴雨）", Params { rain: 100.0, rain_near: 100.0, rain_drip: 100.0, ..Params::default().bg_rain_night() }),
        ("贴耳加强 + 雨夜 + 雷声 100", Params { bg_thunder: 100.0, ..Params::default().bg_rain_night() }),
        ("掏耳（入耳：耳道共鸣 + 耳内低频）", Params::default().style_earclean()),
        ("KU100 风格（真实房间）", Params::default().style_ku100()),
        ("KU100 风格 + 降噪 + 去齿音 + 轻声化", {
            let mut p = Params::default().style_ku100();
            p.denoise = true;
            p.deess_db = 6.0;
            p.soft_voice = 1.0;
            p
        }),
    ];
    println!("每次处理 128 个样本（2.67 ms 一块），模拟实时回调：");
    for (name, p) in cases {
        let x = if p.inear_cm > 0.0 { &scratch } else { &x };
        let cfg = Arc::new(EngineConfig::new(p, None));
        let mut eng = Engine::new(cfg, PostMode::Realtime, 0.0);
        let (mut l, mut r) = ([0f32; 128], [0f32; 128]);
        let (mut worst, mut total) = (0f64, 0f64);
        for c in x.chunks_exact(128) {
            let t0 = std::time::Instant::now();
            eng.process(c, &mut l, &mut r);
            let dt = t0.elapsed().as_secs_f64();
            worst = worst.max(dt);
            total += dt;
        }
        let blocks = (x.len() / 128) as f64;
        println!(
            "  {name}：比实时快 {:.0} 倍，单核占用约 {:.1}%；每块平均 {:.0} µs，最慢 {:.0} µs；算法延时 {:.1} ms",
            (x.len() as f64 / FS_USIZE as f64) / total,
            100.0 * total / (x.len() as f64 / FS_USIZE as f64),
            1e6 * total / blocks,
            1e6 * worst,
            1000.0 * eng.latency_samples() as f64 / FS_USIZE as f64
        );
    }
    // 多音频合成的试听：每个音源一个引擎，相加后统一做自动响度和限幅
    for (n, follow) in [(2usize, false), (MAX_VOICES, false), (2, true)] {
        let base = Arc::new(EngineConfig::new(Params::default(), None));
        let mut voices: Vec<Voice> = Vec::new();
        for _ in 0..n {
            let v = mix::default_voice(&voices);
            voices.push(v);
        }
        let setup = mix::MixSetup::new(&base, &voices, &vec![None; n], follow, None);
        let mut mx = mix::Mixer::new(&setup, PostMode::Realtime, 0.0);
        // 各音源错开 0.1 s，免得几路完全相同
        let ins: Vec<Vec<f32>> = (0..n).map(|k| x.iter().copied().skip(k * 4800).chain(std::iter::repeat(0.0).take(k * 4800)).collect()).collect();
        let (mut l, mut r) = ([0f32; 128], [0f32; 128]);
        let (mut worst, mut total) = (0f64, 0f64);
        for o in (0..x.len() - 128).step_by(128) {
            let refs: Vec<&[f32]> = ins.iter().map(|v| &v[o..o + 128]).collect();
            let t0 = std::time::Instant::now();
            mx.process(&refs, &mut l, &mut r);
            let dt = t0.elapsed().as_secs_f64();
            worst = worst.max(dt);
            total += dt;
        }
        let secs = x.len() as f64 / FS_USIZE as f64;
        println!("  多音频合成 {n} 个音源{}（试听）：单核占用约 {:.1}%；每块平均 {:.0} µs，最慢 {:.0} µs", if follow { "、一起移动" } else { "" }, 100.0 * total / secs, 1e6 * total / (x.len() / 128) as f64, 1e6 * worst);
    }
    // 听歌：立体声输入，左右声道各一个声源（两个引擎，真实房间 + 音色校正），相加后统一收尾
    {
        let cfg = Arc::new(EngineConfig::new(Params::default().style_music(), None));
        let mut solo = crate::dsp::solo::Solo::new(cfg, PostMode::Realtime, 0.0).with_pair();
        let right: Vec<f32> = x.iter().copied().skip(4800).chain(std::iter::repeat(0.0).take(4800)).collect();
        let (mut l, mut r) = ([0f32; 128], [0f32; 128]);
        let (mut worst, mut total) = (0f64, 0f64);
        for o in (0..x.len() - 128).step_by(128) {
            let t0 = std::time::Instant::now();
            solo.process(&x[o..o + 128], &right[o..o + 128], &mut l, &mut r);
            let dt = t0.elapsed().as_secs_f64();
            worst = worst.max(dt);
            total += dt;
        }
        let secs = x.len() as f64 / FS_USIZE as f64;
        println!("  听歌（立体声：左右声道各一个声源）：单核占用约 {:.1}%；每块平均 {:.0} µs，最慢 {:.0} µs", 100.0 * total / secs, 1e6 * total / (x.len() / 128) as f64, 1e6 * worst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 场景文件展开成命令行选项：同一层里预设先生效，每段以 --at 开头，true / false 写成 on / off。
    #[test]
    fn scene_file_expands_presets_first_and_segments_in_order() {
        let text = r#"{ "rain": 60, "--bg": "rain-night", "duration": 90,
            "segments": [ { "blow-level": 40, "at": 0, "blow": "pant" }, { "at": 30, "pick": "swab", "pick-side": -100 } ] }"#;
        let a = scene_file_args(text).unwrap();
        let pos = |s: &str| a.iter().position(|x| x == s).unwrap();
        assert!(pos("--bg") < pos("--rain"));
        assert!(pos("--at") < pos("--blow") && pos("--blow") < pos("--blow-level"));
        assert_eq!(a.iter().filter(|x| *x == "--at").count(), 2);
        assert_eq!(a[pos("--pick-side") + 1], "-100");
        assert!(scene_file_args(r#"{ "segments": [ { "blow": "pant" } ] }"#).is_err(), "段里没有 at");
        assert!(scene_file_args("[1, 2]").is_err());
    }
}
