package io.github.nasuiyile.autoasmr.global.server

import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.util.Base64
import android.util.Log
import io.github.nasuiyile.autoasmr.BuildConfig
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

/**
 * 服务进程的核心：引擎、拦截（[AudioRouter]）、雨声（[RainPlayer]）、命令处理、统计和日志。
 * 两种入口用的是同一份：
 * - [EngineService]：Shizuku 的 UserService（常驻进程，App 被杀也继续跑），命令经 binder 传；
 * - [ServerMain]：app_process 直接起（root 的 su、adb 调试），命令经标准输入 / 输出传。
 *
 * 命令一行一条，每条有一个回复（字符串）：
 * - `hello` → 版本、身份、系统版本、机型、已经运行了多久（`up=<秒>`，App 拿它判断服务进程是不是换过了）
 * - `apk` → 起这个进程用的 APK 路径（App 拿它和自己的比：不一样就是更新 App 之前起的旧进程，见 Controller）
 * - `start [only=UID,UID]` / `stop` → `ok` 或 `error …`
 * - `params <base64 的 RON>`：换参数（App 改了参数就推过来，和配置文件里 params 那一段同一格式）
 * - `config <base64 的 .ron>`：导入整份配置（App 每次改动都推整份）。安卓版没有原声：配置里桌面版的 `dry` 不起作用，拦截着就加效果
 * - `style 0..3`、`action <名字>`：调试用，直接改服务进程里的参数
 * - `rain 0|1`：背景音那条流（雨声、呼吸音、自动掏耳）暂停 / 继续（App 通知栏的暂停按钮）→ `ok`
 * - `poll` → JSON：是否在拦截、雨声（`rain` 在放、`rain_paused` 被暂停）、位置等状态（和安卓版 telemetry() 同一排列）、统计、
 *   日志序号、已经运行的秒数（`up`）
 * - `logs <序号>` → 这个序号之后的日志，一行一条
 * - `status` → `running` / `stopped`
 * - 主播模式（拦截麦克风，见 [MicRouter]）：`mic start [block=0|1] [monitor=0|1] [keep=0|1] [noise=<dB>|off]`、`mic set <同上>`（只改设置）、
 *   `mic stop` → `ok` 或 `error …`；`mic status` → `running` / `stopped`（在不在拦截麦克风）。状态在 `poll` 的 `mic`、`mic_tele` 里。
 *   `block=1` 是屏蔽麦克风（各 App 录到的只有底噪）：主播模式没开（`mic stop` 之后、或者从没 `mic start` 过）时 `mic set block=1`
 *   也会开始拦截，只为屏蔽；`block=0` 之后就不拦了
 */
internal object EngineCore {
    private const val TAG = "AsmrShizuku"
    private const val MAX_LOG = 200

    private lateinit var router: AudioRouter
    private lateinit var rain: RainPlayer
    private lateinit var mic: MicRouter
    private var excludeUids = intArrayOf()
    @Volatile private var fatal: String? = null
    @Volatile private var hello = ""
    @Volatile private var apkPath = ""
    /** 标准输出（ServerMain 模式）；为空时只写 logcat 和日志缓冲。 */
    @Volatile private var stdout: ((String) -> Unit)? = null

    private val logs = ArrayDeque<String>()
    @Volatile private var logSeq = 0L

    // 最近 1 秒的统计（统计线程每秒算一次）
    @Volatile private var statLine = ""
    @Volatile private var cpuPct = 0f
    @Volatile private var peakIn = 0f
    @Volatile private var peakOut = 0f
    @Volatile private var bgLevel = 0.0
    /** 背景音那条流被暂停了（App 通知栏的暂停，`rain 0`）。 */
    @Volatile private var rainPaused = false
    private val startedAt = SystemClock.elapsedRealtime()
    @Volatile private var micCpuPct = 0f
    @Volatile private var micPeakIn = 0f
    @Volatile private var micPeakOut = 0f

    /** 发一条消息：logcat；日志缓冲（`logs` 命令取）；ServerMain 模式下还写标准输出。 */
    fun emit(line: String) {
        Log.i(TAG, line)
        if (!line.startsWith("stat ") && !line.startsWith("micstat ") && !line.startsWith("onset ") && !line.startsWith("click ")) {
            synchronized(logs) {
                logs.addLast(line)
                while (logs.size > MAX_LOG) logs.removeFirst()
                logSeq++
            }
        }
        stdout?.invoke(line)
    }

    /**
     * 初始化：补进程环境、加载引擎。出错不抛出，记在 [fatal] 里（`hello` / `poll` 里能看到），服务进程照样能回答命令。
     * [clientUid] 是 App 的 UID：App 自己的声音不拦。
     */
    @Synchronized
    fun init(apk: String, lib: String?, clientUid: Int?, out: ((String) -> Unit)?, reportOnsets: Boolean = false) {
        stdout = out
        apkPath = apk
        val uid = Process.myUid()
        hello = "ver=${BuildConfig.VERSION_NAME} uid=$uid pid=${Process.myPid()} sdk=${Build.VERSION.SDK_INT} device=${Build.MANUFACTURER} ${Build.MODEL}"
        emit("hello $hello")
        // 先补上 ActivityThread / Application / 包名：厂商改过的音频框架会用到（见 ProcessEnv）
        emit("log " + ProcessEnv.apply())
        Engine.load(apk, lib, ::emit)?.let {
            fatal = it
            emit("fatal $it")
        }
        // 自己的输出流不能再被拦回来：排除自己的 UID；root 身份下系统可能把播放记在 system（1000）名下，一起排除
        excludeUids = buildList {
            add(uid)
            if (uid == 0) add(Process.SYSTEM_UID)
            if (clientUid != null && clientUid != uid) add(clientUid)
        }.toIntArray()
        router = AudioRouter(::emit).apply { this.reportOnsets = reportOnsets }
        rain = RainPlayer(::emit)
        mic = MicRouter(::emit)
        Thread(::statsLoop, "asmr-stats").apply { isDaemon = true; start() }
        emit("ready")
    }

    val running: Boolean get() = ::router.isInitialized && router.isRunning

    /** 处理一条命令，返回回复。 */
    fun call(line: String): String {
        val cmd = line.substringBefore(' ').trim()
        val arg = line.substringAfter(' ', "").trim()
        if (cmd == "hello") return "$hello up=${upSec()}" + (fatal?.let { " fatal=$it" } ?: "")
        if (cmd == "apk") return apkPath
        if (cmd == "poll") return poll()
        if (cmd == "logs") return logsSince(arg.toLongOrNull() ?: 0L)
        if (fatal != null) return "error 引擎没加载：$fatal"
        return synchronized(this) { handle(cmd, arg) }
    }

    private fun handle(cmd: String, arg: String): String = when (cmd) {
        "start" -> {
            val only = arg.removePrefix("only=").takeIf { arg.startsWith("only=") }
                ?.split(',')?.mapNotNull { it.trim().toIntOrNull() }?.toIntArray() ?: intArrayOf()
            val err = router.start(excludeUids, only)
            syncRain()
            if (err != null) {
                emit("error 开始拦截失败：$err")
                "error $err"
            } else {
                emit("state running")
                "ok"
            }
        }
        "stop" -> {
            router.stop()
            syncRain()
            emit("state stopped")
            "ok"
        }
        "params" -> {
            val ron = decode(arg) ?: return "error 参数不是 base64"
            if (Engine.setParamsRon(ron) == 0) {
                readParams()
                "ok"
            } else {
                "error 参数读不懂：${Engine.lastError()}"
            }
        }
        "config" -> {
            val text = decode(arg) ?: return "error 配置不是 base64"
            if (Engine.loadConfig(text) == 0) {
                readParams()
                "ok"
            } else {
                "error 导入配置失败：${Engine.lastError()}"
            }
        }
        "style" -> {
            if (Engine.setStyle(arg.toIntOrNull() ?: 0) == 0) readParams().let { "ok" } else "error ${Engine.lastError()}"
        }
        "action" -> {
            if (Engine.action(arg) == 0) readParams().let { "ok" } else "error ${Engine.lastError()}"
        }
        "status" -> if (router.isRunning) "running" else "stopped"
        "rain" -> {
            rainPaused = arg == "0"
            syncRain()
            "ok"
        }
        "mic" -> micCommand(arg.substringBefore(' ').trim(), arg.substringAfter(' ', "").trim())
        else -> "error 不认识的命令：$cmd"
    }

    /**
     * 主播模式的命令：`start` / `set` 后面跟设置（见 [MicRouter.configure]）。`start` = 打开主播模式（`send=1`），
     * `stop` = 关掉（`send=0`），`set` 只改设置；改完之后按"主播模式开着、或者屏蔽着麦克风"决定拦不拦（[micSync]）。
     */
    private fun micCommand(sub: String, args: String): String = when (sub) {
        "start", "set", "stop" -> {
            val bad = mic.configure(
                when (sub) {
                    "start" -> "send=1 $args"
                    "stop" -> "send=0"
                    else -> args
                },
            )
            if (bad != null) "error 不认识的设置：$bad" else micSync()
        }
        "status" -> if (mic.isRunning) "running" else "stopped"
        else -> "error 不认识的命令：mic $sub"
    }

    /** 主播模式开着（送出处理后的声音）或者屏蔽着麦克风时拦截麦克风，两样都没有时停下。 */
    private fun micSync(): String {
        val want = mic.send || mic.block
        var err: String? = null
        if (want && !mic.isRunning) {
            err = mic.start()
            if (err != null) {
                emit("error 主播模式开始失败：$err")
                // 没拦起来：两个开关都算关着（各 App 录到的是真麦克风），不然状态里还写着"屏蔽着"
                mic.configure("send=0 block=0")
            } else {
                emit("state mic running")
            }
        } else if (!want && mic.isRunning) {
            mic.stop()
            emit("state mic stopped")
        }
        syncRain()
        return if (err != null) "error $err" else "ok"
    }

    private fun decode(b64: String): String? =
        runCatching { String(Base64.decode(b64, Base64.DEFAULT), Charsets.UTF_8) }.getOrNull()

    /** 参数换过之后：记下背景音、呼吸音、自动掏耳里最大的音量（决定那条输出流开不开）。 */
    private fun readParams() {
        val p = Engine.getParamsJson()?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return
        bgLevel = maxOf(p.optDouble("bg_level", 0.0), p.optDouble("blow_level", 0.0), p.optDouble("pick_level", 0.0))
        syncRain()
    }

    /**
     * 雨声、呼吸音和自动掏耳：几样里有音量 > 0 的时开，拦截没拦截都开（暂停拦截时也由服务进程放）。
     * App 连着服务进程时它自己的那条流关着：App 进程放在后台会被冻结、清掉，Android 17 起还会被静音（后台音频限制），
     * 服务进程不受这些影响。
     * 主播模式在返听时不开：麦克风那一路的引擎里已经带着雨声（和人声一起送出去、一起返听），再放一份就响两份。
     * 用户在 App 的通知栏里暂停了（`rain 0`）也不开。
     */
    private fun syncRain() {
        rain.set(bgLevel > 0 && !mic.monitoring && !rainPaused)
    }

    private fun upSec(): Long = (SystemClock.elapsedRealtime() - startedAt) / 1000

    /** 停掉一切（退出前调用）。 */
    @Synchronized
    fun shutdown() {
        if (!::router.isInitialized) return
        mic.stop()
        router.stop()
        rain.set(false)
    }

    private fun poll(): String {
        val o = JSONObject()
        o.put("running", running)
        o.put("log", logSeq)
        o.put("up", upSec())
        fatal?.let { o.put("fatal", it) }
        if (!::router.isInitialized) return o.toString()
        val r = router
        o.put("rain", rain.playing)
        o.put("rain_paused", rainPaused)
        // 和安卓版 NativeHook.telemetry() 同一排列：[0] 有没有在处理声音 [1] 方位角 [2] 仰角 [3] 距离 [4] 说话活动
        // [5] 处理占用 [6] 延迟 [7] 断流 [8] 采样率 [9] 流编号 [10] 引擎出过错 [11] 左右双人 [12..15] 2 号
        val tele = FloatArray(16)
        val t = r.tele()
        if (t != null && r.isRunning && !r.gated) {
            tele[0] = 1f
            for (i in 0 until 4) tele[1 + i] = t[i]
            tele[5] = cpuPct
            tele[6] = latencyMs(r)
            tele[7] = r.underruns.toFloat()
            tele[8] = AudioRouter.SR.toFloat()
            tele[10] = t[5]
            for (i in 0 until 5) tele[11 + i] = t[6 + i]
        }
        o.put("tele", JSONArray().apply { tele.forEach { put(it.toDouble()) } })
        o.put("in", peakIn.toDouble())
        o.put("out", peakOut.toDouble())
        // 延迟各段（毫秒，量不到时 -1）：截取（录音端）、缓冲（输出流里攒着的）、设备（声卡 / 蓝牙耳机本身）
        o.put("lag_in", r.lagInMs.toDouble().takeIf { it.isFinite() } ?: -1.0)
        o.put("lag_buf", r.lagBufMs.toDouble().takeIf { it.isFinite() } ?: -1.0)
        o.put("lag_dev", r.lagDevMs.toDouble().takeIf { it.isFinite() } ?: -1.0)
        o.put("engine", r.engineLatencyMs.toDouble())
        // 指定了输出设备、单独截下来的 App（没有时为空）
        o.put("bypass", r.bypassNote)
        o.put("underruns", r.underruns)
        o.put("drops", r.drops)
        o.put("stat", statLine)
        // 主播模式：状态，和它的处理器的位置等（同 tele 的排列）
        val ms = mic.status()
        ms.put("in", micPeakIn.toDouble())
        ms.put("out", micPeakOut.toDouble())
        o.put("mic", ms)
        val mt = FloatArray(16)
        val t2 = if (mic.active) mic.tele() else null
        if (t2 != null) {
            mt[0] = 1f
            for (i in 0 until 4) mt[1 + i] = t2[i]
            mt[5] = micCpuPct
            mt[6] = mic.engineLatencyMs
            mt[8] = MicRouter.SR.toFloat()
            mt[10] = t2[5]
            for (i in 0 until 5) mt[11 + i] = t2[6 + i]
        }
        o.put("mic_tele", JSONArray().apply { mt.forEach { put(it.toDouble()) } })
        return o.toString()
    }

    /** 从声音被截下到真正放出来的延迟估计：截取 + 引擎 + 输出节拍 + 输出流里攒着的 + 设备本身。 */
    private fun latencyMs(r: AudioRouter): Float {
        val a = r.lagInMs.takeIf { it.isFinite() } ?: 0f
        val b = r.lagBufMs.takeIf { it.isFinite() } ?: 0f
        val c = r.lagDevMs.takeIf { it.isFinite() } ?: 0f
        return a + b + c + r.paceLatencyMs + r.engineLatencyMs
    }

    private fun logsSince(seq: Long): String = synchronized(logs) {
        val n = (logSeq - seq).coerceIn(0, logs.size.toLong()).toInt()
        logs.toList().takeLast(n).joinToString("\n")
    }

    /** 每秒算一次统计；ServerMain 模式下拦截中每秒往标准输出写一行 stat。 */
    private fun statsLoop() {
        var lastFrames = 0L
        var lastProcNs = 0L
        var lastMicNs = 0L
        var micMonitoring = false
        while (true) {
            Thread.sleep(1000)
            // 主播模式：每秒的统计；返听开始 / 停下（插拔耳机）时重新决定雨声由谁放
            val m = mic
            if (m.isRunning) {
                val ns = m.procNs
                micCpuPct = ((ns - lastMicNs) / 1e7).toFloat()
                lastMicNs = ns
                micPeakIn = m.peakIn
                micPeakOut = m.peakOut
                m.peakIn = 0f
                m.peakOut = 0f
                if (stdout != null) emit("micstat " + m.statLine(micCpuPct, micPeakIn, micPeakOut))
            } else {
                lastMicNs = 0; micCpuPct = 0f; micPeakIn = 0f; micPeakOut = 0f
            }
            if (m.monitoring != micMonitoring) {
                micMonitoring = m.monitoring
                synchronized(this) { syncRain() }
            }
            val r = router
            if (!r.isRunning) {
                lastFrames = 0; lastProcNs = 0
                cpuPct = 0f; peakIn = 0f; peakOut = 0f
                continue
            }
            // 找出指定了输出设备、绕开了拦截规则的 App，单独截下来（见 AudioRouter.watchBypass）
            runCatching { r.watchBypass() }.onFailure { emit("warn 检查绕开拦截的 App 时出错：${HiddenAudio.describe(it)}") }
            val frames = r.framesIn
            val procNs = r.procNs
            cpuPct = ((procNs - lastProcNs) / 1e7).toFloat() // 占单核的百分比（1 s = 1e9 ns）
            peakIn = r.peakIn
            peakOut = r.peakOut
            statLine = String.format(
                Locale.ROOT,
                "in=%.3f out=%.3f frames=%d gated=%b lag_in=%.1f buf=%.1f dev=%.1f engine=%.1f cpu=%.1f underruns=%d target=%.1f trim=%.0f drops=%d read_err=%d",
                peakIn, peakOut, frames - lastFrames, r.gated, r.lagInMs, r.lagBufMs, r.lagDevMs,
                r.engineLatencyMs, cpuPct, r.underruns, r.targetMs, r.trimPpm, r.drops, r.readErrors,
            )
            if (stdout != null) emit("stat $statLine")
            r.peakIn = 0f
            r.peakOut = 0f
            lastFrames = frames
            lastProcNs = procNs
        }
    }
}
