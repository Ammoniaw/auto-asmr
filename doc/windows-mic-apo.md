# Windows 系统音频 APO（实验）

Windows x64 桌面版在「主播模式」和「收听」提供两个独立的端点效果。它们都使用现有的 KU100 实时引擎。

| 模式 | 处理的声音 |
|---|---|
| 主播模式 · 直接处理默认麦克风 | 处理 OBS 等应用从默认通信麦克风收到的声音，没有默认通信设备时使用系统默认录音设备。采用主播模式的动作和设置，包括所选输入声道、左右双人延迟与排布。左右双人的单独位置使用内置预设。 |
| 收听 | 处理普通应用送到当前默认扬声器或耳机的声音。立体声宽度大于零时，左右输入各成为一个声源。可用「听歌」风格获得这套设置。 |

## 使用

从 Windows ZIP 解压程序，保留 EXE 同级的 `apo/` 目录。设备需要支持共享模式下的音频增强。APO 在交错的 32 位浮点单声道与立体声图中处理，其他声道布局和格式会原样通过。立体声耳机可听到完整的左右定位，单声道会合并两耳。受保护的音频链路可能拒绝加载实验版 DLL。 [APO 实现与受保护的音频](https://learn.microsoft.com/windows-hardware/drivers/audio/implementing-audio-processing-objects)

### 主播模式

1. 在「主播模式」点「直接处理默认麦克风（实验）」。声卡路由控件会收起。选好效果并选择「输出效果」，再点「安装并启用」并确认管理员授权。
2. 首次安装后重启 Windows，让音频服务重读设备效果配置。OBS 的麦克风可选「默认」，也可以选界面显示的同一支麦克风。
3. 同一设备安装完成后，可以用普通权限启动、停止和应用参数。调整参数后点「应用当前参数」，然后重新打开录音流。要恢复原声可点「停止」，或退出程序。
4. 点「卸载」移除麦克风的系统效果，然后重启 Windows。若音频服务仍占用 DLL，重启后再点一次「卸载」。换默认麦克风前可先卸载，换好后再安装到新设备。

### 收听

1. 在 Windows 中把要用的扬声器或耳机设为默认输出，然后打开「主播模式」和「文件转换」之间的「收听」页。
2. 选好风格和摆位后点「启动」。首次安装、更新 DLL 或绑定新的默认设备时确认管理员授权。应用照常向默认设备播放。程序会用一条静音的共享模式流检测 Windows 是否报告 auto-asmr，检测通过后按钮会变成「停止」。旧版遗留的播放效果注册会在启动时升级。
3. 收听期间，左侧位置图和 3D 视图显示 APO 正在播放的声源位置。可以手动拖动声源，切换风格和调整各项效果也会同步到正在播放的声音。取消手动摆位后，声源从当前的位置接回原来的移动方式。选择「固定」或使用保留固定位置的「听歌」风格时，声源会停在设定位置。Windows 仍在运行旧版 DLL 时，收听按钮会显示「更新 APO」。点一次即可载入当前版本。
4. 开着背景音、呼吸音或自动掏耳时，系统没有声音也照样一直播放：没有应用在播放时，Windows 会停掉这台设备的播放链路、不再调用 APO，所以收听期间程序在收听的播放设备上开一条静音的共享模式流，让链路一直运转，APO 收到静音缓冲后照样加上生成的效果。三项都关掉、点「停止」或退出程序时关掉这条流。这条流开着时，Windows 可能因为有音频在播放而不自动睡眠。
5. 「停止」和退出程序都会让音频跳过 auto-asmr。安装注册保留在设备上，下次使用同一设备可直接用普通权限启动。安装、更新或切换绑定设备时，Windows 音频服务可能短暂重启。

如果按钮仍显示「启动」，可按界面提示检查默认设备和 Windows「音频增强」设置，然后重试。如果某个播放器仍是原声，检查它是否在向同一台设备播放，以及是否用了 WASAPI 独占模式。

HUAWEI FreeBuds SE 3（Stereo）已实测通过。在同一条持续打开的 48 kHz 播放流里送入居中测试音，运行中将手动声源从 270° 改到 90°。声源在左时左声道高 21.93 dB，改到右侧后右声道高 22.77 dB。手动切回环绕后，2.2 秒内的累计角度变化为 651.3°。立体声宽度设为 85° 时，14 次采样都读到了两个独立声源的位置。

### 查询状态

在发布包目录中，用 Windows PowerShell 可以查询端点注册状态。播放端点的 `Probe` 额外验证共享模式测试流报告的效果。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\apo\Manage-Apo.ps1 -Action Status -Target Capture
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\apo\Manage-Apo.ps1 -Action Status -Target Render
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\apo\Manage-Apo.ps1 -Action Probe -Target Render
```

## 麦克风链路与兼容性

Windows 的录音 APO（Audio Processing Object）可以在音频引擎里处理现有麦克风的采集流。只要 Windows 为该端点和采集模式加载了 APO，OBS 等软件就可以继续选原来的麦克风，直接录到处理结果，省去 VB-Cable。完整的 KU100 双耳效果要求应用实际收到独立的左右两路。首个实验适合选能以立体声共享模式录音的麦克风。 [Microsoft APO 架构](https://learn.microsoft.com/windows-hardware/drivers/audio/audio-processing-object-architecture)

```text
目前   麦克风 → auto-asmr Rust 引擎 → 虚拟声卡 → OBS
APO    原麦克风 → Windows 录音图里的 Rust 引擎 → OBS
```

## 应用能收到什么

- OBS 的 WASAPI「默认」麦克风跟随系统的**默认通信录音设备**（`eCommunications`）。它读取端点的共享混音格式，并以 WASAPI 共享模式打开普通麦克风。auto-asmr 当前的 CPAL 默认输入用的是 `eConsole`，两者可能指向不同的麦克风。 [OBS 默认设备选择](https://github.com/obsproject/obs-studio/blob/30b63c68490be1b0e0cb250a61c9eca1b01c9076/plugins/win-wasapi/win-wasapi.cpp#L609-L621) [OBS 录音格式与模式](https://github.com/obsproject/obs-studio/blob/30b63c68490be1b0e0cb250a61c9eca1b01c9076/plugins/win-wasapi/win-wasapi.cpp#L723-L748) [CPAL 0.18.2 WASAPI 实现](https://docs.rs/crate/cpal/0.18.2/source/src/host/wasapi/device.rs)
- 用录音流效果（SFX）或录音模式效果（MFX）接入常规共享录音。SFX 每条流各有实例，MFX 可供同一模式下的流共用。WASAPI 独占录音绕过这条系统效果链。RAW 录音对时变和自适应处理有限制。EFX 虽然也会进 RAW 图，但 ASMR 的位置运动和降噪应放在非 RAW 路径。关闭 Windows 的音频增强也可能让这条路径失效。 [Microsoft APO 架构](https://learn.microsoft.com/windows-hardware/drivers/audio/audio-processing-object-architecture) [音频信号处理模式](https://learn.microsoft.com/windows-hardware/drivers/audio/audio-signal-processing-modes) [共享与独占模式](https://learn.microsoft.com/windows-hardware/drivers/audio/exploring-the-windows-vista-audio-engine)
- 双声道取决于**应用侧的录音格式**。只向应用提供一路的端点仍可承载单声道效果，但耳间差异会丢失。Windows 支持在 SFX 中做声道变换，可以另测单声道设备经格式协商后能否让 OBS 打开双声道。还需检查直播软件有没有二次下混。现有虚拟声卡方案可独立选择立体声输出，即使原麦克风只提供一路，也能传送完整的双耳效果。 [Microsoft APO 架构](https://learn.microsoft.com/windows-hardware/drivers/audio/audio-processing-object-architecture) [WASAPI 共享混音格式](https://learn.microsoft.com/windows/win32/api/audioclient/nf-audioclient-iaudioclient-getmixformat)
- 启用后，使用同一端点和匹配采集模式的其他应用也可能听到 ASMR 效果。若要保留返听，桌面应用可从已经处理的端点读取音频，再送到耳机，避免重复处理。

## 安装方式与兼容性

系统 APO 是由 Windows 音频引擎加载的原生 COM DLL。Windows 的组件化安装将 APO 注册为目标音频设备的组件。扩展 INF 可以匹配指定的硬件 ID 或兼容 ID，因此可为选定型号做安装包。切换默认麦克风只是切换应用要打开的端点，新端点也得具备对应的 APO 注册和兼容格式。Windows 11 的 Audio Effects Pack 查询接口只供厂商查询自己的效果包状态。 [Microsoft APO 的组件化安装](https://learn.microsoft.com/windows-hardware/drivers/audio/implementing-audio-processing-objects#componentized-apo-installation) [扩展 INF](https://learn.microsoft.com/windows-hardware/drivers/install/using-an-extension-inf-file) [AudioEffectsPackConfiguration](https://learn.microsoft.com/uwp/api/windows.media.audio.audioeffectspackconfiguration)

实验版通过设备现有的 `FxProperties` 挂接系统效果。录音 APO 注册为复合模式效果（MFX）。播放 APO 会检查当前端点的可用位置，普通端点使用可用的端点效果（EFX）槽。Windows 自带驱动的部分合并式蓝牙端点走单一 MFX 槽，auto-asmr 在此路径中继续调用原有的 WM 模式效果。APO 在后台检查启用它的桌面进程是否仍存活，停止或退出后恢复直通。卸载时恢复端点注册。 [Microsoft WM 音频效果](https://learn.microsoft.com/windows-hardware/drivers/audio/windows-11-apis-for-audio-processing-objects#reuse-of-the-wm-sfx-and-mfx-apos-in-windows-11-version-22h2) [复合模式效果属性](https://learn.microsoft.com/windows-hardware/drivers/audio/pkey-compositefx-modeeffectclsid)

系统目录里的 DLL 和设备配置由管理员维护。遇到关闭音频增强、没有可写效果槽或现有驱动效果配置不兼容的设备，管理工具会提示原因。Equalizer APO 有同类端点配置的先例，其文档记录了原有效果与第三方 APO 共存时的兼容性问题。 [Equalizer APO 安装器源码](https://sourceforge.net/p/equalizerapo/code/ci/main/tree/DeviceAPOInfo.cpp) [Equalizer APO 的设备兼容说明](https://sourceforge.net/p/equalizerapo/wiki/Documentation/) [Windows 11 APO 接口与 HLK 要求](https://learn.microsoft.com/windows-hardware/drivers/audio/windows-11-apis-for-audio-processing-objects)

## 现有引擎与验证结果

桌面主播模式和安卓版都使用同一套 Rust DSP。APO 可以直接调用 `Engine`，左右双人可复用现有混音核心。桌面 `Realtime` 的 CPAL 录放流、跨设备缓冲和速率跟踪可以省去。原型可先接 48 kHz、双声道的共享录音图，从麦克风取一路作为声源，将引擎的左右输出写回录音流。 [桌面实时接入](../auto-asmr/src/realtime.rs) [DSP 引擎](../auto-asmr/src/dsp/engine.rs)

Windows 的 `APOProcess` 有实时约束。两种 APO 在 `LockForProcess` 阶段预建引擎和缓冲，按音频图固定 `GetLatency`。APO 在每次建图时读取一份参数快照，重采样缓冲也在这时准备。 [Microsoft APO 实现](https://learn.microsoft.com/windows-hardware/drivers/audio/implementing-audio-processing-objects) [APO DSP 适配](../auto-asmr-apo/src/processor.rs)

- 现有 13 项实时引擎测试通过。同一条合成的单声道输入向左、向右定位时，两耳电平差分别超过 3 dB。11 项 APO 测试覆盖 COM 处理回调、RAW 和不支持格式的旁路、采样率转换、持续播放时改变位置和旁路、摆位结束后接回自动轨迹、控制进程退出时在同一音频流中恢复原声，以及只收到静音缓冲时照样生成背景音、呼吸音和自动掏耳（这一项的处理器部分在 macOS 上跑过；静音流能否让 Windows 的播放链路一直运转，还没在真机上验证）。Windows 位置数据测试另验证单声源、立体声双声源和过期读数。 [实时引擎测试](../auto-asmr/src/live.rs) [APO 实时配置测试](../auto-asmr-apo/src/server/render_live.rs) [位置数据](../auto-asmr/src/apo_live/pose.rs)
- 在 FreeBuds SE 3 上安装后，以普通权限停止并重新启动播放效果。控制进程退出后，Windows 确认播放流中已停用 auto-asmr。若 Windows 音频服务无法直接查询控制进程，自动停用最多等待约 2 秒。
- 本机现有的 release 构建用 `bench` 处理 48 kHz、每块 128 帧的合成输入，默认引擎平均每块约 107 µs，算法延迟约 2.4 ms。带降噪、去齿音和轻声化的配置平均约 147 µs，算法延迟约 22.4 ms。播放 APO 给降噪和底响分离预留固定的算法延迟，48 kHz 时约为 28 ms，以便在保持同一音频图的同时切换效果。实际总延迟还要计入设备与 Windows 缓冲。
- 初期的只读检查验证了默认播放端点查询。OBS 是否最终收到两路独立音频，需要在具备双声道共享录音能力的麦克风上验证。 [默认端点查询](https://learn.microsoft.com/windows/win32/api/mmdeviceapi/nf-mmdeviceapi-immdeviceenumerator-getdefaultaudioendpoint)

## 真机试验的通过条件

1. 在 Windows 11 上选一台能以 48 kHz 立体声共享录音的 USB 麦克风。记下端点关联的默认角色和原有效果状态，用默认麦克风及显式端点各录一份基线。
2. 给该端点挂一个可辨认、可旁路的录音效果，先用固定衰减或左右电平差。保持 OBS 的麦克风端点不变，确认录制文件中的变化确由 APO 产生，并确认停用后能恢复基线。
3. 换用现有 Rust DSP 的固定配置，验证 OBS 的录制文件保有两路独立信号和预期的左右定位。测量延迟、断流、空闲恢复，再验证更换默认设备、重插、重启和卸载。单声道麦克风用相同标准单独验证声道协商。

4. 收听模式用立体声耳机测试。保持播放器的流打开，播放居中测试音。用「手动摆位」把声源从左耳移到右耳，测量两次取样中的左右声道电平差。停止后对比设备原有的播放结果。用只在一侧有声的素材验证「听歌」风格，再验证更换默认输出和重启后效果是否符合预期。
