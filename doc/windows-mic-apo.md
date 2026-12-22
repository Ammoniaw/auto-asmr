# Windows 系统音频 APO（实验）

Windows x64 桌面版在「主播模式」和「收听」提供两个独立的端点效果。它们都使用现有的 KU100 实时引擎。

| 模式 | 处理的声音 |
|---|---|
| 主播模式 · 直接处理默认麦克风 | 处理 OBS 等应用从默认通信麦克风收到的声音，没有默认通信设备时使用系统默认录音设备。采用主播模式的动作和设置，包括所选输入声道、左右双人延迟、排布和摆位。 |
| 收听 | 处理普通应用送到当前默认扬声器或耳机的声音。立体声宽度大于零时，左右输入各成为一个声源。可用「听歌」风格获得这套设置。 |

## 使用

从 Windows ZIP 解压程序，保留 EXE 同级的 `apo/` 目录。设备需要支持共享模式下的音频增强。APO 在交错的 32 位浮点单声道与立体声图中处理，其他声道布局和格式会原样通过。立体声耳机可听到完整的左右定位，单声道会合并两耳。受保护的音频链路可能拒绝加载实验版 DLL。 [APO 实现与受保护的音频](https://learn.microsoft.com/windows-hardware/drivers/audio/implementing-audio-processing-objects)

### 主播模式

1. 在「主播模式」展开「麦克风处理」，选择「直接处理默认麦克风（Windows APO）」。选好输入声道和效果后点「开始」。首次安装或更新时确认管理员授权。想使用程序的输入、输出设备选择，切回「应用内处理 · 耳机 / 虚拟声卡」。
2. 「直接处理默认麦克风」启动后，主播页会为已绑定的麦克风打开一条监控流。位置图、3D 视图和电平表可直接显示 APO 的实时数据。程序只使用位置和电平，丢弃监控流的音频样本。点「停止」、切离主播页或最小化时会关闭这条流。在 OBS 中选界面显示的同一支麦克风。点「刷新状态」可以查看 Windows 的共享录音测试流和声道数。如果提示更新麦克风 APO，点「开始」更新，再重新打开录音。
3. 使用同一设备时，可以用普通权限点击「开始」「停止」。拖动声源或调整参数会同步到已打开的录音流。取消勾选「手动摆位」会恢复原来的移动方式。「监听原声」会把麦克风原声送给录音应用，电平表仍显示实时电平，位置图显示灰色预览点。停止或退出程序后恢复直通。想单独试听背景音时，先停止麦克风处理，再点「试听背景音」。音频设备区可设置本地试听的输出设备和缓冲。
4. 点「卸载 APO」并确认管理员授权。若 Windows 仍占用麦克风 DLL，程序会重启 Windows 音频服务并重试，播放和录音可能短暂中断。看到「麦克风 APO 已卸载」即可。若仍提示无法删除文件，请重启 Windows 后再点「卸载 APO」。收听端的安装会保留。换默认麦克风前可先卸载，换好后再安装到新设备。

「入梦麦克风」（VB-CABLE A 1.0.3.5）已用 44.1 kHz 双声道共享流实测。普通和通信录音测试流均报告 auto-asmr。合成输入的手动摆位测试中，摆向左耳时左声道高约 66 dB，摆向右耳时右声道高约 66 dB。在同一条录音流里从手动切到环绕后，实时位置越过了左右两侧，左右电平差随之变化。实测还覆盖左右双人、输入声道选择、原声旁路和静音输入时分别生成雨声、呼吸音、自动掏耳。连续切换设置的录音测试出现了驱动不连续标记，随后在常用设置下持续录音 12 秒，未收到此类标记。

如果普通和通信共享录音都没有加载效果，且监控流已在采集但没有收到 APO 位置数据，「开始」会变为「修复并启动」。确认管理员授权后，程序会重启 Windows 音频服务并复查麦克风的效果，播放和录音可能短暂中断。首次安装或更换 DLL 时，如果普通和通信测试流都没有加载效果，安装程序也会尝试重建录音链路。

Windows 内置高清音频驱动的物理麦克风已验证这一恢复流程。原录音链路有采集数据但未上报位置。重新加载后，普通和通信共享测试流均报告双声道和 auto-asmr，监控流连续收到 24 帧位置数据。

### 收听

以下步骤用于「系统音效（Windows APO）」。遇到已有驱动音效冲突时，也可以在「收听方式」里选[兼容收听（虚拟声卡）](app-usage.md#windows-兼容收听虚拟声卡)，用 WASAPI 回环采集虚拟播放设备的声音。

1. 在 Windows 中把要用的扬声器或耳机设为默认输出，然后打开「主播模式」和「文件转换」之间的「收听」页。
2. 选好风格和摆位后点「启动」。首次安装、更新 DLL 或绑定新的默认设备时确认管理员授权。应用照常向默认设备播放。程序会用一条静音的共享模式流检测 Windows 是否报告 auto-asmr，检测通过后按钮会变成「停止」。旧版遗留的播放效果注册会在启动时升级。
3. 收听期间，位置图和 3D 视图显示 APO 正在播放的声源位置。位置图右侧显示输入、输出、限幅、自动响度、说话检测和算法延迟，等待播放时用短横线表示暂无读数。可以手动拖动声源，切换风格和调整各项效果也会同步到正在播放的声音。取消手动摆位后，声源从当前的位置接回原来的移动方式。选择「固定」或使用保留固定位置的「听歌」风格时，声源会停在设定位置。Windows 仍在运行旧版 DLL 时，收听按钮会显示「更新 APO」。点一次即可载入当前版本。
4. 开着背景音、呼吸音或自动掏耳时，系统没有声音也照样一直播放：没有应用在播放时，Windows 会停掉这台设备的播放链路、不再调用 APO，所以收听期间程序在收听的播放设备上开一条静音的共享模式流，让链路一直运转，APO 收到静音缓冲后照样加上生成的效果。三项都关掉、点「停止」或退出程序时关掉这条流。这条流开着时，Windows 可能因为有音频在播放而不自动睡眠。
5. 「停止」和退出程序都会让音频跳过 auto-asmr。安装注册保留在设备上，下次使用同一设备可直接用普通权限启动。安装、更新或切换绑定设备时，Windows 音频服务可能短暂重启。

#### 收听无法启动

旧版的 `exit code: 4` 可能表示默认设备变了，也可能是驱动音效冲突。新版在「收听」页点「刷新状态」即可检查当前默认输出。已知不兼容时会显示原因并禁用「启动」，无需反复确认管理员授权。

| 提示 | 处理方法 |
|---|---|
| 默认设备已切换（退出码 11） | 若还在处理原设备，先点「停止」。刷新后确认设备名，再点「启动」。新设备检查出冲突时保留原设备的绑定。 |
| 已关闭音频增强 | 在 Windows 声音设置中打开对应输出设备的「音频增强」，再刷新状态。 |
| `UnsupportedWmMfx` | 蓝牙耳机优先选择立体声输出，避开免提通话输出，再刷新状态。 |
| `ExistingEfx`、`LegacyEffects`、`MalformedEfx`、`UnsupportedEfxModes` | 现有驱动配置不支持安全接入。可换输出设备，或使用[兼容收听（虚拟声卡）](app-usage.md#windows-兼容收听虚拟声卡)。 |
| 另一项操作正在配置 Windows 音效（退出码 12） | 等当前安装、更新或卸载结束，再刷新状态并重试。 |
| 安装期间驱动音效配置发生变化（退出码 13） | 等设备连接稳定后刷新，确认播放设备再启动。 |
| 安装目录包含重解析点（退出码 14） | 检查系统 `Program Files` 下的 `auto-asmr` 和 `APO` 目录是否为链接。安装器不会向重定向的目录写入 DLL。 |

如果某个播放器仍是原声，检查它是否在向同一台设备播放，以及是否用了 WASAPI 独占模式。

HUAWEI FreeBuds SE 3（Stereo）已实测通过。在同一条持续打开的 48 kHz 播放流里送入居中测试音，运行中将手动声源从 270° 改到 90°。声源在左时左声道高 21.93 dB，改到右侧后右声道高 22.77 dB。手动切回环绕后，2.2 秒内的累计角度变化为 651.3°。立体声宽度设为 85° 时，14 次采样都读到了两个独立声源的位置。

PHL 345M2R 经 NVIDIA 显示音频输出的 48 kHz 双声道共享流已实测通过。测试确认左右手动定位、自动环绕、立体声宽度、旁路和静音输入时分别生成雨声、呼吸音、自动掏耳。自动环绕测试中，回录的左右声道电平差由左侧高约 16 dB 变到右侧高约 16 dB。想从手动摆位恢复自动走位时，取消勾选「手动摆位」。

使用 Windows 内置高清音频驱动的 48 kHz 双声道扬声器已验证。保持共享播放流打开，测试声源放左时左声道高 19.25 dB，移到右侧后右声道高 20.45 dB。普通权限启停、退出自动停止和卸载恢复也已验证。

### 查询状态

在发布包目录中，用 Windows PowerShell 可以查询端点注册状态。卸载后界面只用 `Status` 读取注册状态，麦克风的 `Registered` 为 `False` 表示已解除绑定。

点「刷新状态」会运行 `Probe`，初始化共享模式测试流，查询 Windows 报告的效果和实际声道数。录音端点还会检查通信类别的测试流。监控区读到 APO 实时电平后会显示实际的录音处理状态。若看到 `Initialize shared audio client` 报错，说明测试流初始化失败，卸载结果请看注册状态。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\apo\Manage-Apo.ps1 -Action Status -Target Capture
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\apo\Manage-Apo.ps1 -Action Probe -Target Capture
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

实验版通过设备现有的 `FxProperties` 挂接系统效果。普通录音端点使用复合模式效果（MFX）。VB-CABLE A 的 1.0.3.5 版驱动使用旧式录音前置效果（LFX）。该版本已绑到旧 MFX 槽时，点「开始」会迁移配置并重载 Windows 音频服务。普通播放端点使用可用的端点效果（EFX）槽。部分合并式蓝牙端点，以及使用 Windows 内置 WM 音效链的高清音频扬声器和 NVIDIA HDMI / DisplayPort 端点使用原有的单一 MFX 槽。auto-asmr 继续调用原有的 WM 模式效果，并保留驱动的流效果。APO 在后台检查启用它的桌面进程是否仍存活，停止或退出后恢复直通。卸载时恢复端点注册。 [Microsoft WM 音频效果](https://learn.microsoft.com/windows-hardware/drivers/audio/windows-11-apis-for-audio-processing-objects#reuse-of-the-wm-sfx-and-mfx-apos-in-windows-11-version-22h2) [复合模式效果属性](https://learn.microsoft.com/windows-hardware/drivers/audio/pkey-compositefx-modeeffectclsid)

播放设备已有端点效果时，管理脚本可将 auto-asmr 追加到支持默认模式的[复合端点效果列表](https://learn.microsoft.com/windows-hardware/drivers/audio/pkey-compositefx-endpointeffectclsid)。对于单一端点效果或只用于发现效果的列表，脚本保留原配置，尝试使用空闲或可追加的复合模式效果槽。卸载时保留驱动音效及其顺序。合并式设备若有驱动节点且使用完整的 Windows WM 流效果和默认模式效果组合，也可以沿用原有的 WM 处理方式。新增配置已通过模拟测试，实际是否加载以共享播放流检测为准。

VB-CABLE 和 VB-CABLE A 的录音端点按驱动硬件 ID 识别，改过显示名称也能进入 APO 安装流程。端点仍须通过音频增强和效果配置检查，安装后可重开共享模式录音验证 Windows 是否加载了效果。

系统目录里的 DLL 和设备配置由管理员维护。遇到关闭音频增强、没有可写效果槽或现有驱动效果配置不兼容的设备，管理工具会提示原因。Equalizer APO 有同类端点配置的先例，其文档记录了原有效果与第三方 APO 共存时的兼容性问题。 [Equalizer APO 安装器源码](https://sourceforge.net/p/equalizerapo/code/ci/main/tree/DeviceAPOInfo.cpp) [Equalizer APO 的设备兼容说明](https://sourceforge.net/p/equalizerapo/wiki/Documentation/) [Windows 11 APO 接口与 HLK 要求](https://learn.microsoft.com/windows-hardware/drivers/audio/windows-11-apis-for-audio-processing-objects)

## 现有引擎与验证结果

桌面主播模式和安卓版都使用同一套 Rust DSP。APO 可以直接调用 `Engine`，左右双人可复用现有混音核心。桌面 `Realtime` 的 CPAL 录放流、跨设备缓冲和速率跟踪可以省去。原型可先接 48 kHz、双声道的共享录音图，从麦克风取一路作为声源，将引擎的左右输出写回录音流。 [桌面实时接入](../auto-asmr/src/realtime.rs) [DSP 引擎](../auto-asmr/src/dsp/engine.rs)

Windows 的 `APOProcess` 有实时约束。两种 APO 在 `LockForProcess` 阶段预建引擎和重采样缓冲，按音频图固定 `GetLatency`。配置更新由后台线程准备，再交给正在运行的引擎。 [Microsoft APO 实现](https://learn.microsoft.com/windows-hardware/drivers/audio/implementing-audio-processing-objects) [APO DSP 适配](../auto-asmr-apo/src/processor.rs)

- 现有 13 项实时引擎测试通过。同一条合成的单声道输入向左、向右定位时，两耳电平差分别超过 3 dB。13 项 APO 测试覆盖 COM 处理回调、RAW 和不支持格式的旁路、采样率转换、持续播放时改变位置和旁路、摆位结束后接回自动轨迹、控制进程退出时恢复原声，以及静音缓冲中的背景音、呼吸音和自动掏耳。录音测试验证左右双人摆位、旁路、电平和固定延迟。播放测试验证输入电平会先于延迟后的输出电平出现，以及立体声两个声源的位置。 [实时引擎测试](../auto-asmr/src/live.rs) [APO 实时配置测试](../auto-asmr-apo/src/server/render_live.rs) [位置数据](../auto-asmr/src/apo_live/pose.rs)
- 在 FreeBuds SE 3 上安装后，以普通权限停止并重新启动播放效果。控制进程退出后，Windows 确认播放流中已停用 auto-asmr。若 Windows 音频服务无法直接查询控制进程，自动停用最多等待约 2 秒。
- 本机现有的 release 构建用 `bench` 处理 48 kHz、每块 128 帧的合成输入，默认引擎平均每块约 107 µs，算法延迟约 2.4 ms。带降噪、去齿音和轻声化的配置平均约 147 µs，算法延迟约 22.4 ms。录音和播放 APO 给降噪和底响分离预留固定的算法延迟，48 kHz 时约为 28 ms，以便在保持同一音频图的同时切换效果。实际总延迟还要计入设备与 Windows 缓冲。
- 初期的只读检查验证了默认播放端点查询。OBS 是否最终收到两路独立音频，需要在具备双声道共享录音能力的麦克风上验证。 [默认端点查询](https://learn.microsoft.com/windows/win32/api/mmdeviceapi/nf-mmdeviceapi-immdeviceenumerator-getdefaultaudioendpoint)

## 真机试验的通过条件

1. 在 Windows 11 上选一台能以 48 kHz 立体声共享录音的 USB 麦克风。记下端点关联的默认角色和原有效果状态，用默认麦克风及显式端点各录一份基线。
2. 给该端点挂一个可辨认、可旁路的录音效果，先用固定衰减或左右电平差。保持 OBS 的麦克风端点不变，确认录制文件中的变化确由 APO 产生，并确认停用后能恢复基线。
3. 换用现有 Rust DSP 的固定配置，验证 OBS 的录制文件保有两路独立信号和预期的左右定位。测量延迟、断流、空闲恢复，再验证更换默认设备、重插、重启和卸载。单声道麦克风用相同标准单独验证声道协商。

4. 收听模式用立体声耳机测试。保持播放器的流打开，播放居中测试音。用「手动摆位」把声源从左耳移到右耳，测量两次取样中的左右声道电平差。停止后对比设备原有的播放结果。用只在一侧有声的素材验证「听歌」风格，再验证更换默认输出和重启后效果是否符合预期。
