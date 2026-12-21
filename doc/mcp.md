# 让 AI 调用（MCP 服务）

`auto-asmr mcp` 以 MCP（Model Context Protocol）服务的方式运行。AI 客户端（Claude 桌面版、Claude Code 等）接上它之后，可以按自然语言生成和处理 ASMR 音频。比如：

> 给我生成一段 5 分钟的真实 ASMR 音频，包含人的呼吸、喘息、掏耳朵，背景是雨声。

AI 会把这句话翻成一个场景（雨夜，前面是枕边呼吸，中间开始掏耳，后面换成喘息），调用 `generate_scene` 生成 WAV，再用 `measure_audio` 量一遍，检查每一段是不是在要求的耳朵里、有多响。

只有桌面版有这个功能。安卓版、浏览器插件和 Python 版都没有。

## 接到客户端上

服务走标准输入输出（stdio），由客户端启动，不需要单独开着。路径换成自己的 `auto-asmr` 程序所在的位置。

Claude Code：

```bash
claude mcp add auto-asmr -- /path/to/auto-asmr mcp
```

Claude 桌面版：在 `claude_desktop_config.json` 的 `mcpServers` 里加一项。Windows 上写 `auto-asmr.exe` 的完整路径，反斜杠写两个：

```json
{
  "mcpServers": {
    "auto-asmr": {
      "command": "C:\\tools\\auto-asmr\\auto-asmr.exe",
      "args": ["mcp"],
      "env": { "AUTO_ASMR_MCP_DIR": "D:\\ASMR\\生成" }
    }
  }
}
```

`env` 可以不写。

## 输出文件夹

`output` 不写或写相对路径时，文件放在输出文件夹里：环境变量 `AUTO_ASMR_MCP_DIR` 指定的文件夹，没设就是用户目录下的 `Music/auto-asmr`，没有时自动建。不写文件名时按时间起名（`scene-<时间戳>.wav`）。输入写相对路径时，先在输出文件夹里找，找不到再按当前目录找，这样 AI 可以直接拿上一步生成的文件接着处理或测量。

输出只能是 `.wav`，`convert_audio` 的输出也不能是输入文件本身，免得 AI 把别的文件盖掉。

## 工具

| 工具 | 做什么 | 对应的命令行 |
|---|---|---|
| `list_options` | 列出全部选项、预设和范围 | `auto-asmr --help` |
| `generate_scene` | 不要人声，把雨声、呼吸音、自动掏耳按分段叠成一段 | [`scene --file`](app-cli.md#场景雨声呼吸音掏耳叠成一段scene) |
| `convert_audio` | 处理已有的音频：贴耳、走位，加雨声 / 呼吸音 / 掏耳，合成、左右双人 | [`convert`](app-cli.md) |
| `measure_audio` | 量一个 WAV：时长、响度、峰值、左右耳电平，按段列出 | `measure` |

- `generate_scene` 的 `scene` 和场景文件的格式一样：最外层是整段的选项，`segments` 是分段，每段有 `at`。
- `convert_audio` 的 `options` 的键是 `convert` 的选项名（不带 `--`）。值为 `true` 时只写选项名（如 `mix`），`false` 不写，数组用逗号连起来（如 `"pos": ["left", "right"]`），其余写成「选项 值」。输出路径写在 `output` 里，不要写进 `options`。
- 返回的内容就是命令行打印的说明：每段的设置，以及呼吸几轮、换耳几次、掏了几下这些统计。出错时返回命令行的错误信息，并标为出错（`isError`），AI 可以照着改参数再试。

每个工具都是把参数翻成命令行，再让同一个程序跑一遍对应的子命令。选项、预设和范围只在命令行里有一份，新增或修改参数时 MCP 不用跟着改，`list_options` 也会自动列出新的选项。

## 测量（`measure`）

命令行也能直接用：

```bash
auto-asmr measure 场景.wav --window 5
```

会打印时长、整段响度（48 kHz 的文件才量 LUFS）、峰值、左右耳整体电平和左右差，再按 `--window` 秒（默认 10）一段列出每段的左耳、右耳电平、左右差和峰值。只读 WAV。

AI 听不到声音，这些数字是它检查结果的依据。比如要求"右耳掏耳"时，掏耳那几段应该右耳明显更响，左右差是负的。

## 协议

- 一行一条 JSON-RPC 2.0 消息，支持批量。
- 支持的协议版本是 2025-11-25、2025-06-18、2025-03-26、2024-11-05。客户端要的版本在里面就用它，否则用 2025-11-25。
- 只提供工具（`tools/list`、`tools/call`），另外响应 `ping`。
- 一次只处理一个请求。生成 10 分钟的场景大约 8 秒，转换长音频会更久，这期间不处理别的请求。
- 标准输出只用来发协议消息，子命令打印的东西由子进程输出、收下后放进结果。Windows 上 `mcp` 不接到父进程的控制台上，子进程也不弹窗口。

## 测试

`src/mcp.rs` 里的 3 个测试检查：

- 握手：认得的协议版本照用，不认得的给最新的；通知不回复。
- 列出的四个工具；不认识的方法、工具和坏 JSON 返回对应的协议错误；`list_options` 返回完整的选项说明。
- 参数错误作为工具结果里的错误返回（`isError`），不是协议错误；输出必须是 `.wav`。
- `options` 展开成命令行的规则。

实际跑一遍的做法：把几行 JSON-RPC 请求写进文件，用 `auto-asmr mcp < 请求.jsonl` 喂进去，看回复。
