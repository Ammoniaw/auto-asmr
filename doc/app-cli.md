# 命令行（Rust 版）

不带参数启动是图形界面；带子命令时在终端运行。

文件转换加 `--dry` 可以保持原声输出：跳过全部 ASMR 效果、降噪、背景音、呼吸音和自动掏耳，保留原音量，只按 `--peak` 做峰值保护；`--lufs` 和 `--level-match` 不参与处理。默认 `--channel auto` 保留立体声；`left` / `right` / `mix` 把所选声道同时送到左右耳。仍支持 `--start`、`--duration`、`--bits` 和批量输出，统一保存为 48 kHz WAV；不能与 `--mix`、`--duo`、`--save-trajectory` 同用。

```bash
auto-asmr convert 输入.flac --dry -o 原声.wav
```

```bash
auto-asmr convert 输入.m4a -o 输出.wav --style ku100 --duration 60
```

两个风格都启用 KU100 实测房间反射。默认 `ear` 在左右耳之间穿梭，远耳直达声最多再压低 12 dB，房间声偏移为 −6 dB。`ku100` 适合轻语，远耳直达声不额外压低，房间声偏移为 −1.5 dB。真实房间开启时，导出会保留一小段反射尾音。原声已有明显混响，或希望控制文件时长时，可以加 `--room none`。

KU100 实录风格下，`--breath` 控制原声里轻微送气的最大提升量（dB）。`--breath-reach` 取 0–1，控制声源在身前等近处方位时保留的增强比例，离头中心 20 cm 内权重最大，至 65 cm 淡出。设为 0 时只在贴耳时提升。低频脉冲只送到近耳，`--puff` 控制强度。参数标定和前后对照见[效果与依据](effects.md#ku100-实录风格---style-ku100)。

`--sharp-soften` 控制强辅音在 5 kHz 附近的最大衰减，范围为 0–8 dB，0 为关闭。`ear` 预设使用 3 dB，`ku100` 使用 4 dB。较大的值适合个别字音偏尖的录音。需要整体控制宽带齿音时可另调 `--deess`。

`--static-ambience on|off` 控制录音里的持续底噪是否留在固定位置。默认关闭，各风格（包括 `--style ku100`）都不开启；例如 `auto-asmr convert 输入.wav --style ku100 --static-ambience on -o 对照.wav` 可听打开后的效果。实时模拟 `rt-sim` 使用同一选项。房间反射用 `--room` 调节，输入降噪用 `--denoise` 调节，合成雨声仍用 `--bg` 调节。

`--style` 有五个内置预设：`ear`（贴耳加强，默认）、`ku100`（近耳轻语）、`breath`（呼吸音）、`earclean`（掏耳）和 `music`（听歌）。风格先生效，显式参数可覆盖预设。处理单声道呼吸录音、保留原来的吸气和呼气节奏：

```bash
auto-asmr convert 呼吸干声.wav --style breath -o 枕边呼吸.wav
```

`--breath-tone 0..1` 调整薄声补偿强度，低频偏弱时补气流，3 kHz 以上过亮时柔化。设为 0 可关闭。`--puff` 单独调气流触感。呼吸去闷 `--breath-deboom 0..12` 限制 180 Hz 附近的最大动态衰减，呼吸音预设取 6 dB。

呼吸音预设开启 `--breath-pause-switch on`，在穿梭模式下达到 `--hold-time` 后等待换气间隙再换边，`--move-time` 调移动时间。设为 `off` 恢复定时穿梭。文件目标响度默认 −26 LUFS，可以用 `--lufs` 覆盖。参考片段和频带测量见[呼吸音预设](effects.md#呼吸音预设)。

掏耳的目标响度默认是 −20 LUFS，入耳的几项可以单独调（`--inear` 入耳深度、`--canal` 耳道共鸣、`--rumble` 耳内低频、`--muffle` 堵耳闷感，见 `--help`）：

```bash
auto-asmr convert 棉签.wav -o 掏耳.wav --style earclean --hold-time 60 --rumble 0.8
```

听歌 `--style music`：立体声的歌左右声道各当一个声源，摆在左前 45°、右前 45°、离头 75 cm，固定不动，加一点房间声，音色校正到和原声一致；目标响度默认 −14 LUFS，而且"和原声一样响"——原声比它轻就保持原声的响度，完成后会打印原声多响、按多响输出。这一组的几项可以单独调：`--stereo-width`（立体声宽度，度；0 = 左右合成一个声源）、`--tone`（音色校正 0–1）、`--lowcut`（低切，Hz）、`--room-lowcut`（房间声低切，Hz）、`--level-match on|off`（和原声一样响）。`--channel` 留在 `auto` 时左右声道都要；写 `left` / `right` / `mix` 就是一个声源。做法和依据见[效果与依据 · 听歌](effects.md#听歌音乐--style-music)。

```bash
auto-asmr convert 歌.flac --style music -o 歌_听歌.wav
auto-asmr convert 歌.flac --style music --mode orbit --period 24 -o 歌_环绕.wav    # 整个舞台绕着头转（8D）
auto-asmr convert 版本A.m4a 版本B.m4a --mix --mix-align --style music -o 两个版本.wav  # 两首歌一左一右
```

两首歌 `--mix` 时每首左右混合成一个声源，默认一个在左、一个在右（各自固定），距离、房间和音色校正都按听歌预设。

批量：给多个文件或文件夹，`--out-dir` 指定输出文件夹（不写就放在源文件旁边），`-j` 指定并行数（默认 CPU 逻辑核数）：

```bash
auto-asmr convert a.m4a b.mp3 某文件夹/ --out-dir 输出/ -j 8
```

多音频合成：2–4 个输入加 `--mix`。`--pos` 按输入顺序给位置（`left` / `right` / `front` / `back` / `front-left` …，或"方位角[:到头中心的距离 米]"，如 `45:0.3`），不写就是一左一右；`--mix-gain` 是各自的音量增减：

```bash
auto-asmr convert a.m4a b.m4a --mix -o 合成.wav --pos left,right --mix-gain 0,-3
```

一起移动加 `--mix-follow`，走位方式用 `--mode`（默认穿梭）：

```bash
auto-asmr convert a.m4a b.m4a --mix --mix-follow --mode orbit -o 合成_环绕.wav
```

同一首歌的几个版本（前奏长短不同、编曲不同）加 `--mix-align` 自动对齐：从一起开始唱的地方叠加，对不上的开头和结尾裁掉，`--start` / `--duration` 按对齐之后的时间算；完成后打印每段从哪里开始用、裁掉多少（做法见[界面使用说明 · 自动对齐](app-usage.md#自动对齐同一首歌的几个版本)）：

```bash
auto-asmr convert 摇滚版.m4a DJ版.m4a --mix --mix-align --duration 60 -o 合成.wav
```

自动平衡（让几个声音每一段时间都差不多一样响，比如一左一右时左右差不多大）加 `--mix-balance`，后面的数值是强度 %（不写就是 100）；完成后打印平衡前后的响度差（做法见[界面使用说明 · 自动平衡](app-usage.md#自动平衡让左右两边差不多大)）：

```bash
auto-asmr convert a.m4a b.m4a --mix --mix-balance 80 -o 合成.wav
```

一个音频当成左右两个人（同一个声音一个在左耳、一个在右耳，第 2 个晚一点）加 `--duo`，后面是第 2 个声音晚多少毫秒（1–300，不写就是 80）。默认一起移动（两个人按 `--mode` 的方式一起走、始终在头的两侧相对，和界面上打开左右双人时一样）；给了 `--pos`（两个位置）就各自固定在那两个位置，`--pos left,right` 就是一左一右各自固定。`--mix-gain`、`--mix-balance` 也能一起用；批量时每个文件都这样做；输出比原音频长出这段延迟（做法见[界面使用说明 · 左右双人](app-usage.md#左右双人一个音频当成两个人)）。和 `--mix` 一起用时 `--duo` 是几个音频之间的错开延迟：第 2 个晚这么多毫秒，第 3、4 个晚两倍、三倍；加了 `--mix-align` 时先对齐再错开，位置和排布照 `--pos` / `--mix-follow`（见[错开延迟](app-usage.md#错开延迟合成时的左右双人滑条)）：

```bash
auto-asmr convert 人声.m4a --duo 80 --duration 60
auto-asmr convert 人声.m4a --duo 80 --pos left,right -o 双人_固定.wav
auto-asmr convert 人声.m4a --duo 100 --pos left,front-right --mix-balance 50 -o 双人.wav
auto-asmr convert 摇滚版.m4a DJ版.m4a --mix --mix-align --duo 80 -o 跟唱.wav
```

背景音（实时生成的雨声，见[界面使用说明 · 背景音](app-usage.md#背景音雨声)）：`--bg rain-night` 打开雨夜预设，后面再写 `--bg-level`（音量）、`--rain`（雨量）、`--bg-pan`（左右）、`--bg-width`（包围感）、`--bg-flow`（流动）、`--bg-indoor`（隔窗）、`--rain-land`（落地声；旧名 `--rain-near` 也能用）、`--rain-drip`（屋檐滴水）、`--thunder`（雷声，可选，默认 0 = 没有）覆盖它，都是 0–100（`--bg-pan` 是 −100–100）。单个文件、批量、多音频合成、左右双人都能用：

```bash
auto-asmr convert 人声.m4a --bg rain-night --duration 60
auto-asmr convert 人声.m4a --bg rain-night --rain 70 --rain-land 15 --bg-level 45 -o 雨中.wav
auto-asmr convert 人声.m4a --bg rain-night --bg-indoor 90 --bg-flow 0 -o 隔窗听雨.wav
auto-asmr convert 人声.m4a --bg rain-night --thunder 50 -o 雷雨.wav
```

想突出身边溅开的细小水声，可以试 `--rain-land 40`。设为 0 会关掉近处的闷响、溅水和屋檐滴水，远近三层雨幕仍有起伏。

只生成雨声本身（不要人声），响度按 `--lufs`（默认 −20 LUFS），默认雨夜，背景音选项一样能用：

```bash
auto-asmr bg -o 雨夜.wav --duration 60
auto-asmr bg -o 大雨.wav --duration 60 --rain 85
auto-asmr bg -o 屋檐.wav --duration 60 --rain-land 40 --rain-drip 35
auto-asmr bg -o 雷雨.wav --duration 60 --rain 60 --thunder 70
```

呼吸音（自动生成的耳边呼吸 / 吹气，见[界面使用说明 · 呼吸音](app-usage.md#呼吸音自动生成)）：`--blow hot`（耳边哈气：对着耳朵"哈——"一口热气，气流又强又宽）、`--blow soft`（轻柔呼吸：纯粹的呼吸，没有吹气）、`--blow pillow`（枕边呼吸）、`--blow pant`（急促喘息）、`--blow ear`（耳边吹气）、`--blow nose`（耳边鼻息：闭着嘴用鼻子呼吸，一口长而平稳的气流吹在耳朵上）打开预设，后面再写 `--blow-level`（音量，0–100）、`--blow-timbre hot|soft|pillow|pant|blow|nose|deep`（音色）、`--blow-rate`（呼吸频率，次/分）、`--blow-air`（气流）、`--blow-inhale`（吸气声）、`--blow-tone`（明暗）、`--blow-random`（不规则）、`--blow-dist`（离耳距离，厘米）、`--blow-move`（移动频率，次/分）、`--blow-side`（左右，−100…100）、`--blow-mouth`（口水声，0–100，默认 50）、`--blow-room`（环境底噪，0–100，默认 40）覆盖；`--blow off` 或 `--blow-level 0` 关掉。可以和 `--bg` 一起用，批量、合成、左右双人时也是加一份在最后。

```bash
auto-asmr convert 人声.m4a --blow pillow --duration 60
auto-asmr convert 人声.m4a --blow pant --blow-level 40 --blow-side -100 -o 左耳喘息.wav
auto-asmr convert 人声.m4a --blow ear --blow-move 4 --bg rain-night -o 雨夜吹气.wav
```

只生成呼吸音本身（不要人声）：响度和转换时加在人声旁边的一样，`--lufs` 是"人声的目标响度"（默认 −16，这时整轨约 −26…−28 LUFS）；默认枕边呼吸，呼吸音选项一样能用，另有 `--seed`（换一套呼吸）、`--bits`、`--headphone diffuse|native`（回放补偿，默认通用扩散场；`native` = KU100 原机音色，和实录对比时用）：

参考录音与合成音的测量结果见[自动呼吸校准](effects.md#近耳送气的再次校准)。

```bash
auto-asmr breath -o 枕边呼吸.wav --duration 600
auto-asmr breath -o 喘息.wav --blow pant --duration 120
auto-asmr breath -o 只吹右耳.wav --blow ear --blow-side 100 --blow-inhale 0 --duration 60
auto-asmr breath -o 鼻息.wav --blow nose --blow-random 30 --duration 300
auto-asmr breath -o 轮换着来.wav --blow pillow --blow-rotate 60 --duration 600
```

`--blow-rotate <秒>` 是轮换：像真人那样隔一阵换一种呼吸法，大约每隔这么多秒换一次——长短不一，有偏好、会回头，有时只换手法不换音色；从你设的那一种开始，0 = 不轮换（默认）。界面上的偶尔 / 适中 / 频繁就是 150 / 60 / 25，命令行可以给任意秒数（最大 3600）。`convert` 和 `breath` 都能用，完成后的说明里写着轮换了几次、其中几次换了音色。规则见[界面使用说明 · 呼吸音](app-usage.md#呼吸音自动生成)。

自动掏耳（自动生成的掏耳朵声，见[界面使用说明 · 自动掏耳](app-usage.md#自动掏耳)；和 `--style earclean` 不是一回事，那个处理的是已经录好的摩擦声）：`--pick swab`（棉签掏耳）、`--pick scoop`（挖耳勺）、`--pick finger`（手指揉耳，两只耳朵一起）、`--pick puff`（绒毛棒）打开预设，后面再写 `--pick-level`（音量，0–100）、`--pick-tool swab|scoop|finger|puff|brush`（工具）、`--pick-rate`（频率，下/分）、`--pick-rest`（停顿）、`--pick-depth`（深浅）、`--pick-lows`（耳内低频）、`--pick-grain`（颗粒）、`--pick-tone`（明暗）、`--pick-random`（不规则）、`--pick-move`（换耳频率，次/分）、`--pick-side`（左右，−100…100）、`--pick-both`（双耳同时，0–100）覆盖其中几项；`--pick off` 关掉。

```bash
auto-asmr convert 人声.m4a --pick swab --duration 60
auto-asmr convert 人声.m4a --pick scoop --pick-level 50 --pick-side 100 -o 右耳挖耳勺.wav
auto-asmr convert 人声.m4a --pick puff --blow pillow --bg rain-night -o 雨夜绒毛棒加呼吸.wav
```

只生成掏耳声本身（不要人声）：响度和转换时加在人声旁边的一样，`--lufs` 是"人声的目标响度"（默认 −16，这时整轨约 −28…−23 LUFS）；默认棉签预设，自动掏耳的选项一样能用，另有 `--seed`（换一套手法）、`--bits`、`--headphone diffuse|native`：

参考录音与合成音的测量结果见[自动掏耳校准](effects.md#接触力度与耳内低频的再次校准)。

```bash
auto-asmr earpick -o 棉签.wav --duration 600
auto-asmr earpick -o 挖耳勺.wav --pick scoop --duration 120
auto-asmr earpick -o 两只耳朵一起.wav --pick swab --pick-both 100 --duration 120
auto-asmr earpick -o 隔一阵掏几下.wav --pick swab --pick-rest 90 --pick-move 3 --duration 300
auto-asmr earpick -o 毛刷.wav --pick-tool brush --pick-rate 70 --duration 120
auto-asmr earpick -o 换着工具掏.wav --pick swab --pick-rotate 90 --duration 600
```

`--pick-rotate <秒>` 是轮换：大约每隔这么多秒换一种掏法（有时只换手法，有时换一件工具），用法同 `--blow-rotate`；两个可以一起开，各换各的。

## 场景：雨声、呼吸音、掏耳叠成一段（`scene`）

`scene` 不要人声，把背景音、呼吸音和自动掏耳叠成一个双耳 WAV，并且可以按时间分段换着来。

- 背景音选项（`--bg`、`--rain`、`--bg-*`、`--rain-*`、`--thunder`）写在哪里都对整段起作用。不写 `--bg` 就没有背景音。
- `--at <秒>` 开始新的一段。后面写的呼吸音选项（`--blow*`）或掏耳选项（`--pick*`）从这一秒起生效。这一段没写的那一种接着上一段，不重新开始；`--blow off`、`--pick off` 在这里关掉。第一个 `--at` 之前写的从 0 秒开始。
- 新一段沿用上一段的设置，只改写出来的几项。比如 `--at 120 --blow-level 30` 只把呼吸音调轻，音色不变。写预设（`--blow pant`）会把呼吸音这一组换成预设的值，`--blow-rotate` 等预设不管的项仍然沿用。
- 换的时候旧的淡出、新的淡入，用时 `--xfade` 秒（默认 3，0–30）。整段开头 1 秒淡入，结尾 2 秒淡出。
- 响度和 `breath`、`earpick` 一样，`--lufs` 是"人声的目标响度"（默认 −16），各声音按自己的音量比它低多少 dB。
- 其余选项：`--duration`（默认 60）、`-o`（默认 `scene.wav`）、`--bits`、`--seed`、`--headphone diffuse|native`。每一段用不同的随机数，同一种设置出现两次也不会重复同一套呼吸或手法。

```bash
auto-asmr scene --duration 60 --bg rain-night --blow pillow --pick swab -o 雨夜呼吸掏耳.wav
auto-asmr scene --duration 300 --bg rain-night --blow pillow \
  --at 60 --pick swab --pick-side 100 \
  --at 180 --blow pant --blow-level 40 --pick scoop \
  --at 240 --pick off -o 分段.wav
```

完成后按段打印每一段的设置和统计：呼吸几轮、换耳几次、掏了几下，以及雨声里的落地声和雷声次数，可以用来核对生成的内容。

`--file 场景.json` 从文件读同样的内容。最外层写整段的选项，`segments` 是分段，每段必须有 `at`。键名就是选项名，可以不带 `--`；`true` / `false` 当成 `on` / `off`。同一层里预设（`bg`、`blow`、`pick`）先生效，其余的再覆盖。命令行上写在 `--file` 之外的选项接在文件内容后面，比如 `-o`、`--duration` 可以覆盖文件里的值。

```json
{
  "duration": 240, "bg": "rain-night", "rain": 55, "seed": 3,
  "segments": [
    {"at": 0,   "blow": "pillow", "blow-rotate": 60},
    {"at": 60,  "pick": "swab", "pick-level": 55},
    {"at": 150, "blow": "pant", "blow-level": 40, "pick": "scoop"},
    {"at": 210, "pick": "off"}
  ]
}
```

```bash
auto-asmr scene --file 场景.json -o 场景.wav
```

## 测量（`measure`）

`auto-asmr measure <WAV> [--window 秒]` 量一个 WAV：时长、整段响度、峰值、左右耳电平，再按段（默认每 10 秒）列出每段的左右耳电平、左右差和峰值，可以用来核对生成的内容。说明见[让 AI 调用 · 测量](mcp.md#测量measure)。

## 让 AI 调用（`mcp`）

`auto-asmr mcp` 作为 MCP 服务运行，让 AI 客户端调用 `scene`、`convert` 和 `measure`。接法和工具见[让 AI 调用（MCP 服务）](mcp.md)。

`scene` 目前只有桌面版命令行。桌面版界面、安卓版、浏览器插件和 Python 版都没有这个功能。合成逻辑在库里（`src/scene.rs`），以后界面或安卓版要加可以直接用。

只想先看怎么对齐、不输出音频：

```bash
auto-asmr align 摇滚版.m4a DJ版.m4a
```

它还会打印偏移、是否逐样本、得分与次好得分之比、重叠部分的相关和几处偏移相差多少，用来判断结果可不可靠。

```bash
auto-asmr --help
```

命令行里降噪是 `--denoise 12`（底噪最多压低 12 dB，范围 0–100）；只写 `--denoise` 是降到最干净。想单独听降噪的效果（不做空间化）：`auto-asmr decode 输入.m4a --denoise 12 -o 降噪后.wav`。

`--save-trajectory 轨迹.csv` 导出实际走位，列是：时间、方位角、距离、不含忽远忽近的距离、说话活动、仰角、入耳深度（米）。

其他命令：`auto-asmr devices` 列出音频设备，`auto-asmr bench` 测处理速度，`auto-asmr rt-sim 音频文件` 不经过声卡、按实时模式把一个文件跑一遍并打印走位（可加 `--style ku100` / `--style earclean`、`--gain -30` 模拟小音量麦克风、`--noise -50` 加底噪、`--sparse 1.5/4` 模拟说 1.5 秒停 4 秒、`--manual "5:90,0.105,0;10:auto"` 模拟第 5 秒手动摆到右耳、第 10 秒切回自动；掏耳风格下还会打印伸进耳道的次数和在耳道里的时间占比）。

`auto-asmr rt-test 5` 用系统默认设备跑 5 秒，打印实际使用的设备名、采样率和声道数，结束时分别汇总播放断流和录音设备报告的不连续次数。部分蓝牙驱动在录音样本连续时也会报告不连续。加 `--file 输入.wav` 可以用文件试听链路测试播放。macOS 上加 `--listen` 改为收听：处理各应用送到默认输出设备的声音，打印「系统录音」授权状态，默认输出设备换了时打印新设备（[macOS 的收听](macos-listen.md)）。Windows 上用同一副传统蓝牙耳机录音和播放时，程序按桌面版的规则选择设备。免提模式会打印「单声道空间处理已启用」。Windows 11 的蓝牙播放设备可能显示 2 声道，实际仍通过单声道免提播放，排查时同时看这行提示。[Windows 蓝牙耳机](app-usage.md#windows-蓝牙耳机)
