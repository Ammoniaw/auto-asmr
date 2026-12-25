# auto-asmr：KU100 双耳 ASMR 空间化

把任意人声处理成"有人在你耳边 / 身边说话"的双耳效果，戴耳机听。基于 Neumann KU100 人工头的实测近场 HRIR。Rust 版另有"掏耳"预设，把棉签、刮擦这类触发音做成在耳朵里掏的效果；还有"听歌"预设，给音乐用。

本仓库有以下几个版本，算法相同：

- **Rust 版（[`auto-asmr/`](auto-asmr/)，推荐）**：带图形界面，同时支持实时（主播用，算法延迟 2.4 ms）和文件转换，Windows / macOS / Linux 通用。
- **Python 命令行版（`asmr_binaural.py`）**：只做文件转换，额外有几种运动模式和合成房间。
- **安卓版（[`auto-asmr-android/`](auto-asmr-android/)，开发中）**：内嵌浏览器，把网页里的声音实时做成双耳效果；有 Shizuku 或 root 时还能处理任意 App 的声音（[全局模式](doc/shizuku.md)，原型），以及拦截麦克风、让所有 App 录到处理后的声音（[主播模式](doc/android-mic.md)，原型）；还有和电脑版一样的文件转换（试听、批量、多音频合成、左右双人）。参数和配置文件与 Rust 版通用。下载 GitHub Release 里的 `auto-asmr-android.apk`。
- **浏览器插件（[`auto-asmr-chromium/`](auto-asmr-chromium/)）**：Chrome / Edge 插件，把标签页里的声音实时做成双耳效果。下载 GitHub Release 里的 `auto-asmr-chromium.zip`，解压后在扩展页「加载已解压的扩展程序」，详见[浏览器插件](doc/chromium.md)。

## 电脑版使用教程

### 下载和启动

到 [GitHub Release](https://github.com/nasuiyile/auto-asmr/releases) 下载：Windows 用 `auto-asmr-windows-x64.zip`，Linux 用 `auto-asmr-linux-x64.tar.gz`。解压后双击 `auto-asmr.exe`（Linux 运行 `./auto-asmr`）。macOS 暂时没有现成的程序，需要自己构建，见[构建、发布与开发](doc/development.md)。

**一定要戴耳机**，外放听不出效果。

界面分三块：左边是当前页签的操作，中间和右边是效果参数，三个页签共用。下面按用途分别说明，截图里的红框按编号对应。

### 把音频文件做成 ASMR（文件转换）

![文件转换页](doc/images/file.png)

1. 点顶上的「**文件转换**」页签。
2. 点「**添加文件…**」（可以多选）或「添加文件夹…」，也可以直接把文件拖进窗口。加进来的文件出现在下面的列表里，点一行选中它。
3. 在「**风格**」里点一个按钮，参数会一起设好，一般不用再动别的：
   - 人声、口播、轻语：「贴耳加强」（默认）或「KU100 实录」
   - 棉签、挖耳勺这类触发音：「掏耳」
   - 音乐：「听歌」
   - 调乱了点「恢复默认」。
4. 点「**试听**」，用耳机听效果。可以一边听一边换风格，马上就能听出区别。
5. 拖下面的**试听位置**滑条，可以跳到任意位置试听。
6. 满意后点「**转换并保存**」。输出的 WAV 默认放在原文件旁边，文件名是 `原名_asmr.wav`；列表里有多个文件时按钮变成「全部转换并保存」，一次转完。

### 直播 / 实时说话（主播模式）

主播模式把麦克风的声音实时做成耳边效果。Windows 版在「主播模式」页签里有一个「**麦克风处理**」下拉框，可以选两种方式；macOS 和 Linux 只有第一种，没有这个下拉框。

| | 方式一：应用内处理 · 耳机 / 虚拟声卡 | 方式二：直接处理默认麦克风（Windows APO） |
|---|---|---|
| 适合 | 自己戴耳机听，或通过虚拟麦克风、桌面音频直播 | 直播、语音软件直接用麦克风，不想装虚拟声卡 |
| 声音怎么走 | 程序打开麦克风，处理后送到你选的输出设备 | 效果装进 Windows 的麦克风里，OBS 等软件录到的就是处理后的声音 |
| 需要 | 用虚拟麦克风时要装虚拟声卡（如 VB-CABLE） | 只有 Windows；第一次要管理员授权 |
| 系统 | Windows / macOS / Linux | Windows |

#### 方式一：应用内处理

<picture>
  <source media="(max-width: 640px)" srcset="doc/images/rt-app-flow-mobile.png">
  <img src="doc/images/rt-app-flow.png" alt="麦克风原声经 auto-asmr 处理后，直播软件可通过虚拟声卡采集麦克风，或从默认播放设备采集桌面音频">
</picture>

只想把处理后的人声送进直播软件，就选**虚拟麦克风**。采集**桌面音频**时，同一设备上播放的其他声音也会传给观众。

![主播模式 · 应用内处理](doc/images/rt-app.png)

1. 点「**主播模式**」页签。
2. 在「**麦克风处理**」里选「**应用内处理 · 耳机 / 虚拟声卡**」（Windows 才有这一行，macOS / Linux 跳过）。
3. 在「**音频设备**」里选麦克风和输出设备。插拔设备后点「重载设备列表」。自己听就选耳机，直播时按采集方式选一路。
   - **虚拟麦克风**：以 VB-CABLE 为例，auto-asmr 输出选 `CABLE Input`，直播软件的麦克风选 `CABLE Output`。
   - **桌面音频**：auto-asmr 输出选默认播放设备，直播软件采集同一设备的桌面音频。
4. 选一个**风格**，同上。
5. 点「**开始**」，对着麦克风说话就是耳边效果。
6. 「**输出效果 / 监听原声**」可以随时切换，对比处理前后。
7. 麦克风有底噪时，把「**降噪**」滑条往右拖一点。
8. 右上角「**导入配置 / 导出配置**」可以把调好的设置存成文件，换电脑或给安卓版、浏览器插件用。

声音有爆音时，把「缓冲」调大一些。如果「开始」是灰的，下面提示「所选输入可能已经通过 Windows APO 处理」，说明这支麦克风装着方式二的效果，再处理一遍会叠两层：切到方式二点「卸载 APO」，或者换一个输入设备。

#### 方式二：直接处理默认麦克风（Windows APO）

<picture>
  <source media="(max-width: 640px)" srcset="doc/images/rt-apo-flow-mobile.png">
  <img src="doc/images/rt-apo-flow.png" alt="主播模式下，Windows 录音 APO 处理默认麦克风的声音，直播软件选择同一支麦克风即可">
</picture>

解压时保留 `auto-asmr.exe` 旁边的 `apo` 文件夹，这种方式要用到它。

![主播模式 · 直接处理默认麦克风](doc/images/rt-apo.png)

1. 点「**主播模式**」页签。
2. 在「**麦克风处理**」里选「**直接处理默认麦克风（Windows APO）**」。
3. 选一个**风格**，同上。
4. 点「**开始**」。第一次会弹出管理员授权，点「是」，程序把效果装到麦克风上；以后开始、停止都不用再授权。点「停止」或退出程序，麦克风恢复原声。
5. 这里显示处理的是哪一支麦克风（Windows 的默认通信麦克风；没有时用默认录音设备）和它的状态。在 OBS、语音软件里选**这同一支麦克风**，它们录到的就是耳边效果。双耳效果要左右两个声道，直播软件里的麦克风别设成单声道。「刷新状态」重新检查；不想用了点「**卸载 APO**」并授权，看到「麦克风 APO 已卸载」即可。
6. 显示「正在处理 Windows 录音」、电平条在动，就说明在工作。调参数、拖位置图里的声源会马上同步过去。

这种方式下「音频设备」里只有试听用的输出（给「试听背景音」用），不用选麦克风。如果「开始」变成「修复并启动」，点它让程序修复一下录音链路，期间声音可能断一下。详见 [Windows 系统音频 APO](doc/windows-mic-apo.md#主播模式)。

### 让电脑正在播放的声音变成 ASMR（收听，Windows / macOS）

<picture>
  <source media="(max-width: 640px)" srcset="doc/images/listen-apo-flow-mobile.png">
  <img src="doc/images/listen-apo-flow.png" alt="Windows 收听模式下，浏览器或播放器的声音经过播放 APO 处理，再送到设为默认输出的立体声耳机">
</picture>

Windows 默认使用「系统音效（Windows APO）」，处理各应用送到默认输出设备的声音。

![收听页](doc/images/listen.png)

1. 把耳机设为系统默认输出，点「**收听**」页签。
2. 点「**启动**」，然后照常用播放器、浏览器放声音，就会变成耳边效果。点「停止」恢复原声。
3. 选一个**风格**，同上；听歌选「听歌」。

Windows 第一次启动要管理员授权；遇到冲突时可以把「收听方式」改成「兼容收听（虚拟声卡）」。macOS 需要 14.2 以上，第一次会询问「系统录音」权限，点允许。详见[界面使用说明](doc/app-usage.md#实时模式)。

### 加点氛围：呼吸音、背景雨声

![呼吸音和背景音](doc/images/extras.png)

最右边一栏是程序自动生成的声音，三个页签都能用，点标题展开：

1. **呼吸音**：在「音色」里选一种（热气、轻柔、枕边……），再点「**套用预设**」，就会在耳边自动呼吸、吹气；「轮换」选「偶尔 / 适中 / 频繁」会隔一阵换一种音色。点「关」关掉。
2. **背景音**：点「雨夜」加上雨声，点「关」关掉。

中间的「自动掏耳」用法一样：在「工具」里选棉签、挖耳勺等，点「套用预设」，就会自动在耳边掏耳朵。

### 其他

- 设置会自动保存，下次打开还在。
- 其他参数都可以不管。想细调，鼠标移到参数上能看到说明，完整说明见[界面使用说明](doc/app-usage.md)。

Python 版（需要 [uv](https://docs.astral.sh/uv/)，第一次运行会自动下载约 16 MB 的 HRIR 数据）：

```bash
uv run asmr_binaural.py 输入.wav
```

## 文档

详细说明都在 [`doc/`](doc/README.md)：

- [界面使用说明](doc/app-usage.md) · [命令行](doc/app-cli.md) · [构建、发布与开发](doc/development.md)
- [Python 命令行版](doc/python-cli.md) · [效果与依据](doc/effects.md) · [两版的关系](doc/python-vs-rust.md)
- [安卓版](doc/android-dev.md) · [安卓版技术方案](doc/android-plan.md) · [安卓版全局模式](doc/shizuku.md) · [安卓版主播模式](doc/android-mic.md)
- [数据与许可](doc/data-license.md)

## 许可

代码采用 [GPL-3.0-or-later](LICENSE)。HRIR、房间、耳机补偿数据来自 TH Köln，耳廓数据来自 TU Berlin HUTUBS，均为 CC BY 4.0，出处见[数据与许可](doc/data-license.md)。
