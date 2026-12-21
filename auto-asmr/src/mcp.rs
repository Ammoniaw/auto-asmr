//! MCP 服务（`auto-asmr mcp`）：通过标准输入输出说 JSON-RPC（一行一条），让 AI 客户端（Claude 桌面版、Claude Code 等）
//! 调用本程序生成和处理音频。
//!
//! 每个工具只是把参数翻成命令行，再用同一个程序跑一遍子命令（`scene`、`convert`、`measure`），把它打印的说明原样交回去：
//! 选项、预设、范围都只有命令行这一份，不会和命令行对不上；子命令往标准输出打印的东西也不会混进协议里。

use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// 支持的协议版本，按从新到旧。客户端要的版本在里面就用它，否则用第一个。
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "auto-asmr：KU100 双耳 ASMR 音频的生成与处理（纯 CPU，输出 48 kHz 双声道 WAV，戴耳机听）。\
不要人声、只要雨声 / 呼吸 / 喘息 / 掏耳朵这些声音时用 generate_scene；处理一段已有的人声录音（贴耳、走位、加雨声或呼吸音）用 convert_audio。\
各选项的含义、范围和预设先用 list_options 查。生成之后用 measure_audio 量一下：每段在哪只耳朵、有多响，和要求对一对，不对就改参数再生成。";

fn tools() -> Value {
    json!([
        {
            "name": "list_options",
            "description": "列出全部命令行选项、预设和范围（就是 `auto-asmr --help`）。generate_scene 的 scene 和 convert_audio 的 options 里的键就是这些选项名（不带 --）。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "generate_scene",
            "description": "不要人声，把背景雨声、自动生成的呼吸音（呼吸 / 喘息 / 吹气 / 鼻息）和自动掏耳（棉签 / 挖耳勺 / 手指 / 绒毛棒）叠成一段双耳 WAV，可以按时间分段换着来。\
scene 是一个对象：最外层写整段的选项——duration（秒，默认 60）、bg（背景音预设，rain-night = 雨夜；不写就没有雨声）、rain / bg-level / bg-indoor / thunder 等背景音选项、seed、lufs、xfade（换段时淡入淡出秒数，默认 3）；\
segments 是分段数组，每段写 at（从第几秒开始）和这一段的呼吸音 / 掏耳设置：blow（hot / soft / pillow / pant / ear / nose / off）、blow-level、blow-rate、blow-side（−100 左 … 100 右）、blow-rotate（隔多少秒换一种呼吸法）……；pick（swab / scoop / finger / puff / off）、pick-level、pick-side、pick-rate、pick-rotate……\
某一段没写的那一种接着上一段，不重新开始；写 off 关掉。完成后返回每段的统计（呼吸几轮、换耳几次、掏了几下、雨声的落地声几个）。\
例：{\"duration\":300,\"bg\":\"rain-night\",\"segments\":[{\"at\":0,\"blow\":\"pillow\"},{\"at\":60,\"pick\":\"swab\",\"pick-side\":100},{\"at\":180,\"blow\":\"pant\",\"blow-level\":40,\"pick\":\"scoop\"},{\"at\":240,\"pick\":\"off\"}]}",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scene": { "type": "object", "description": "场景：整段的选项 + segments 分段数组（每段必须有 at）" },
                    "output": { "type": "string", "description": "输出的 .wav 路径。不写或写相对路径时放在输出文件夹里（环境变量 AUTO_ASMR_MCP_DIR，默认用户目录下的 Music/auto-asmr）" }
                },
                "required": ["scene"],
                "additionalProperties": false
            }
        },
        {
            "name": "convert_audio",
            "description": "处理已有的音频（人声录音等，wav / m4a / mp3 / flac / ogg）：做成贴耳的双耳 ASMR，可以同时加雨声、呼吸音、自动掏耳；也能多个音频合成、左右双人。\
options 的键是 `auto-asmr convert` 的选项名（不带 --）：值为 true 的只写选项名（如 mix、mix-follow），false 不写，数组用逗号连起来（如 pos: [\"left\",\"right\"]），其余写成「选项 值」。\
常用：style（ear / ku100 / breath / earclean / music）、duration、start、bg（rain-night）、blow、pick、mode、lufs、out-dir（批量时的输出文件夹）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "inputs": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "输入文件或文件夹的路径" },
                    "output": { "type": "string", "description": "输出的 .wav 路径（一个输入或合成时）。不写就放在源文件旁边" },
                    "options": { "type": "object", "description": "convert 的选项，如 {\"style\":\"ku100\",\"bg\":\"rain-night\",\"blow\":\"pillow\",\"duration\":60}" }
                },
                "required": ["inputs"],
                "additionalProperties": false
            }
        },
        {
            "name": "measure_audio",
            "description": "量一个 WAV：时长、整段响度（LUFS）、峰值、左右耳各自的电平，再按 window 秒一段列出每段的左右耳电平、左右差和峰值。\
用来核对生成的结果：比如要求「右耳掏耳」，看那几段是不是右耳明显更响；要求「后半段安静」，看电平有没有降下来。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "WAV 文件路径" },
                    "window": { "type": "number", "description": "每段几秒（默认 10）" }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        }
    ])
}

/// 跑 MCP 服务直到标准输入关闭。返回进程退出码。
pub fn serve() -> i32 {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_line(&line) {
            let mut s = reply.to_string();
            s.push('\n');
            if stdout.write_all(s.as_bytes()).and_then(|_| stdout.flush()).is_err() {
                break;
            }
        }
    }
    0
}

/// 处理一行（一条消息或一批），返回要回的内容（通知不回）。
pub fn handle_line(line: &str) -> Option<Value> {
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(error(Value::Null, -32700, &format!("不是合法的 JSON：{e}"))),
    };
    match msg {
        Value::Array(list) => {
            let out: Vec<Value> = list.iter().filter_map(handle).collect();
            (!out.is_empty()).then_some(Value::Array(out))
        }
        m => handle(&m),
    }
}

fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str);
    let Some(method) = method else {
        // 客户端回给我们的应答（我们不发请求）或不认识的东西：有 id 才回错误
        return id.filter(|_| msg.get("result").is_none() && msg.get("error").is_none()).map(|id| error(id, -32600, "缺少 method"));
    };
    let id = id?; // 通知（没有 id）不回
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let want = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let ver = VERSIONS.iter().find(|v| **v == want).unwrap_or(&VERSIONS[0]);
            ok(
                id,
                json!({
                    "protocolVersion": ver,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "auto-asmr", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS
                }),
            )
        }
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call(name, &args) {
                Ok((text, is_err)) => ok(id, json!({ "content": [{ "type": "text", "text": text }], "isError": is_err })),
                Err(Bad::Unknown) => error(id, -32602, &format!("没有这个工具：{name}")),
                Err(Bad::Args(e)) => ok(id, json!({ "content": [{ "type": "text", "text": format!("参数不对：{e}") }], "isError": true })),
            }
        }
        _ => error(id, -32601, &format!("不支持的方法：{method}")),
    })
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

enum Bad {
    Unknown,
    Args(String),
}

impl From<String> for Bad {
    fn from(e: String) -> Self {
        Bad::Args(e)
    }
}

/// 调一个工具：返回（说明文字，是否出错）。
fn call(name: &str, a: &Value) -> Result<(String, bool), Bad> {
    match name {
        "list_options" => Ok((crate::cli::HELP.to_string(), false)),
        "generate_scene" => {
            let scene = a.get("scene").and_then(Value::as_object).ok_or("scene 要是一个对象".to_string())?;
            let out = output_path(a.get("output").and_then(Value::as_str), "scene")?;
            let file = std::env::temp_dir().join(format!("auto-asmr-mcp-{}-{}.json", std::process::id(), stamp()));
            std::fs::write(&file, serde_json::to_string(scene).unwrap()).map_err(|e| format!("写不了临时文件：{e}"))?;
            let r = run(&["scene".into(), "--file".into(), file.display().to_string(), "-o".into(), out.display().to_string()]);
            let _ = std::fs::remove_file(&file);
            Ok(r)
        }
        "convert_audio" => {
            let inputs: Vec<PathBuf> = a
                .get("inputs")
                .and_then(Value::as_array)
                .filter(|l| !l.is_empty())
                .ok_or("inputs 要是非空的路径数组".to_string())?
                .iter()
                .map(|v| v.as_str().map(input_path).ok_or("inputs 里要是字符串".to_string()))
                .collect::<Result<_, _>>()?;
            let mut args: Vec<String> = vec!["convert".into()];
            args.extend(inputs.iter().map(|p| p.display().to_string()));
            if let Some(o) = a.get("output").and_then(Value::as_str) {
                let out = output_path(Some(o), "convert")?;
                if inputs.iter().any(|p| same_file(p, &out)) {
                    return Err(Bad::Args("输出不能是输入文件本身".into()));
                }
                args.extend(["-o".into(), out.display().to_string()]);
            }
            if let Some(opts) = a.get("options") {
                let m = opts.as_object().ok_or("options 要是一个对象".to_string())?;
                if m.keys().any(|k| matches!(k.trim_start_matches('-'), "o" | "output")) {
                    return Err(Bad::Args("输出路径写在 output 里，不要写进 options".into()));
                }
                args.extend(option_args(m)?);
            }
            Ok(run(&args))
        }
        "measure_audio" => {
            let path = a.get("path").and_then(Value::as_str).ok_or("path 要是 WAV 文件的路径".to_string())?;
            let w = a.get("window").and_then(Value::as_f64).unwrap_or(10.0) as f32;
            Ok(match crate::cli::measure_text(&input_path(path), w.clamp(0.1, 3600.0)) {
                Ok(t) => (t, false),
                Err(e) => (e, true),
            })
        }
        _ => Err(Bad::Unknown),
    }
}

/// convert 的 options 展开成命令行：true 只写选项名，false 不写，数组用逗号连起来，其余写成「选项 值」。
pub fn option_args(m: &Map<String, Value>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (k, v) in m {
        let k = k.trim_start_matches('-');
        let flag = format!("--{k}");
        match v {
            Value::Bool(true) => out.push(flag),
            Value::Bool(false) | Value::Null => {}
            Value::Array(list) => {
                out.push(flag);
                out.push(list.iter().map(|x| scalar(k, x)).collect::<Result<Vec<_>, _>>()?.join(","));
            }
            _ => {
                out.push(flag);
                out.push(scalar(k, v)?);
            }
        }
    }
    Ok(out)
}

fn scalar(k: &str, v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(if *b { "on" } else { "off" }.into()),
        _ => Err(format!("{k} 的值要是数字或字符串")),
    }
}

/// 用同一个程序跑一个子命令，收下它打印的说明。
fn run(args: &[String]) -> (String, bool) {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return (format!("找不到程序本身：{e}"), true),
    };
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match cmd.output() {
        Ok(o) => {
            let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
            let err = String::from_utf8_lossy(&o.stderr);
            if !err.trim().is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(err.trim());
            }
            (text.trim().to_string(), !o.status.success())
        }
        Err(e) => (format!("运行失败：{e}"), true),
    }
}

/// 输出文件夹：环境变量 AUTO_ASMR_MCP_DIR，否则用户目录下的 Music/auto-asmr。
pub fn output_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("AUTO_ASMR_MCP_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join("Music").join("auto-asmr")
}

/// 输出路径：必须是 .wav；不写时按时间起名，相对路径放进输出文件夹。
fn output_path(p: Option<&str>, prefix: &str) -> Result<PathBuf, String> {
    let p = match p.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => PathBuf::from(s),
        None => PathBuf::from(format!("{prefix}-{}.wav", stamp())),
    };
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")) {
        return Err(format!("输出要是 .wav 文件：{}", p.display()));
    }
    let p = if p.is_absolute() { p } else { output_dir().join(p) };
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("建不了文件夹 {}：{e}", d.display()))?;
    }
    Ok(p)
}

/// 输入路径：相对路径先在输出文件夹里找（上一步生成的文件在那里），找不到按当前目录。
fn input_path(s: &str) -> PathBuf {
    let p = PathBuf::from(s);
    if p.is_absolute() {
        return p;
    }
    let q = output_dir().join(&p);
    if q.exists() {
        q
    } else {
        p
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// 起文件名用的时间戳（本地时间不好拿，用 Unix 秒 + 毫秒）。
fn stamp() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{}{:03}", t.as_secs(), t.subsec_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: u32, method: &str, params: Value) -> String {
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
    }

    /// 握手：认得的版本照用，不认得的给最新的；通知不回；列出四个工具；不认识的方法和工具报错。
    #[test]
    fn handshake_and_tool_list() {
        let r = handle_line(&req(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } }))).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["result"]["serverInfo"]["name"], "auto-asmr");
        let r = handle_line(&req(2, "initialize", json!({ "protocolVersion": "1999-01-01" }))).unwrap();
        assert_eq!(r["result"]["protocolVersion"], VERSIONS[0]);
        assert!(handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
        let r = handle_line(&req(3, "tools/list", json!({}))).unwrap();
        let names: Vec<&str> = r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["list_options", "generate_scene", "convert_audio", "measure_audio"]);
        assert_eq!(handle_line(&req(4, "nope", json!({}))).unwrap()["error"]["code"], -32601);
        assert_eq!(handle_line(&req(5, "tools/call", json!({ "name": "nope" }))).unwrap()["error"]["code"], -32602);
        assert_eq!(handle_line("{oops").unwrap()["error"]["code"], -32700);
        let r = handle_line(&req(6, "tools/call", json!({ "name": "list_options" }))).unwrap();
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("--blow-rate"));
    }

    /// 参数错的时候是工具结果里的错误（isError），不是协议错误；输出必须是 .wav。
    #[test]
    fn bad_arguments_are_tool_errors() {
        let r = handle_line(&req(1, "tools/call", json!({ "name": "generate_scene", "arguments": { "scene": 3 } }))).unwrap();
        assert_eq!(r["result"]["isError"], true);
        let r = handle_line(&req(2, "tools/call", json!({ "name": "generate_scene", "arguments": { "scene": {}, "output": "/tmp/x.mp3" } }))).unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains(".wav"));
        let r = handle_line(&req(3, "tools/call", json!({ "name": "convert_audio", "arguments": { "inputs": [] } }))).unwrap();
        assert_eq!(r["result"]["isError"], true);
    }

    #[test]
    fn convert_options_expand_like_the_command_line() {
        let m = json!({ "style": "ku100", "mix": true, "dry": false, "pos": ["left", "45:0.3"], "duration": 60, "--bg": "rain-night" });
        let a = option_args(m.as_object().unwrap()).unwrap();
        let s = a.join(" ");
        assert!(s.contains("--style ku100") && s.contains("--pos left,45:0.3") && s.contains("--duration 60") && s.contains("--bg rain-night"));
        assert!(a.contains(&"--mix".to_string()) && !a.contains(&"--dry".to_string()));
    }
}
