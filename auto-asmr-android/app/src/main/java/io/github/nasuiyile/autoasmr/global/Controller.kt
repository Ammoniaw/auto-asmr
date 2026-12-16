package io.github.nasuiyile.autoasmr.global

import android.content.ComponentName
import android.content.Context
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.os.Binder
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Base64
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import io.github.nasuiyile.autoasmr.BuildConfig
import io.github.nasuiyile.autoasmr.KeepAlive
import io.github.nasuiyile.autoasmr.Playback
import io.github.nasuiyile.autoasmr.Settings
import io.github.nasuiyile.autoasmr.global.server.EngineService
import org.json.JSONObject
import rikka.shizuku.Shizuku
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * 全局模式（处理任意 App 的声音）和主播模式（拦截麦克风，同一个服务进程）在 App 这一侧的总控：起服务进程、连上它、
 * 推参数、定时读状态。网页模式（内嵌浏览器）不经过这里；几种模式共用 [Settings] 里的参数。
 *
 * - **Shizuku**（推荐）：服务进程是 Shizuku 的 UserService（server/EngineService.kt），用 daemon 模式绑定：
 *   App 进程被系统杀掉后它**继续处理声音**；App 再启动时（[init] 里收到 Shizuku 的 binder 后）用 peek 连回去，不会新开一个。
 *   每次连上都交给它一个 binder（[clientToken]）：App 被从最近任务里划掉、或者反复闪退时，服务进程停止并退出
 *   （见 server/ClientWatch.kt），不会没了通知还在出声。
 * - **root**：`su -c` 起 server/ServerMain.kt，经标准输入 / 输出控制；它的生命跟着这条管道，App 进程没了它也退出。
 *
 * 所有到服务进程的调用都在一个后台线程里按顺序做；状态（[phase]、[poll]……）是界面上的镜像，在主线程更新。
 */
object Controller {
    private const val TAG = "AsmrController"
    private const val MAX_LOG = 200
    private const val MAIN_CLASS = "io.github.nasuiyile.autoasmr.global.server.ServerMain"
    private const val REQ_SHIZUKU = 1
    private const val SETTLE_MS = 2000L

    enum class How(val label: String) { SHIZUKU("Shizuku"), ROOT("root") }
    enum class Phase { IDLE, STARTING, CONNECTED }

    /** 服务进程的状态（`poll` 的回复）。[tele] 和安卓版 NativeHook.telemetry() 同一排列。 */
    data class Poll(
        val running: Boolean = false,
        /** 服务进程在放雨声、呼吸音、自动掏耳；[rainPaused]：被通知栏暂停了（`rain 0`）。 */
        val rain: Boolean = false,
        val rainPaused: Boolean = false,
        /** 服务进程已经运行的秒数。 */
        val up: Long = 0,
        val tele: FloatArray = FloatArray(0),
        val inPeak: Float = 0f,
        val outPeak: Float = 0f,
        /** 延迟各段（毫秒，量不到时 -1）：截取、输出流里攒着的缓冲、设备（声卡 / 蓝牙耳机）本身。 */
        val lagIn: Float = -1f,
        val lagBuf: Float = -1f,
        val lagDev: Float = -1f,
        val engine: Float = 0f,
        val underruns: Int = 0,
        /** 积压太多、丢掉旧声音追上实时的次数。 */
        val drops: Int = 0,
        /** 指定了输出设备、绕开拦截规则的 App：单独截下的、截不到的和原因（服务进程给的说明，一类一行；没有时为空）。 */
        val bypass: String = "",
        val fatal: String? = null,
    )

    /**
     * 主播模式的状态（`poll` 回复里的 `mic`，见 server/MicRouter.kt）。[running]：在拦截麦克风，原因是 [send]（主播模式开着，
     * 送出处理后的声音）或 [block]（屏蔽着麦克风，各 App 录到的只有底噪；两个都开着时也是屏蔽）。
     * [monState]：返听 off / on / speaker（开着但没插耳机，不出声）/ blocked（麦克风屏蔽着）；
     * [victims]：正在录音、被换成处理后声音的 App；延迟各段量不到时 -1；[tele] 同 [Poll.tele] 的排列。
     */
    data class Mic(
        val running: Boolean = false,
        val send: Boolean = false,
        val block: Boolean = false,
        val monitor: Boolean = false,
        val monState: String = "off",
        val keep: Boolean = false,
        val noise: Float = -60f,
        val capturing: Boolean = false,
        val how: String = "",
        val victims: List<String> = emptyList(),
        val inPeak: Float = 0f,
        val outPeak: Float = 0f,
        val lagCap: Float = -1f,
        val lagBuf: Float = -1f,
        val lagPipe: Float = -1f,
        val monBuf: Float = -1f,
        val monDev: Float = -1f,
        val engine: Float = 0f,
        val startMs: Float = -1f,
        val underruns: Int = 0,
        val drops: Int = 0,
        val note: String = "",
        val tele: FloatArray = FloatArray(0),
    )

    var phase by mutableStateOf(Phase.IDLE)
        private set
    var how by mutableStateOf<How?>(null)
        private set
    /** 服务进程报上来的版本、身份、机型。 */
    var hello by mutableStateOf<String?>(null)
        private set
    var poll by mutableStateOf(Poll())
        private set
    var mic by mutableStateOf(Mic())
        private set
    /** 存着的选择：屏蔽麦克风（服务进程没连上时界面上显示它，连上后照它来）。真的屏蔽着没有看 [Mic.block]。 */
    var micBlockWanted by mutableStateOf(false)
        private set
    /** Shizuku 此刻的状态（界面上显示），binder / 授权变化时更新。 */
    var shizuku by mutableStateOf("没运行")
        private set
    /** Shizuku 在运行、版本够用（不管授没授权）：首页默认进全局模式。 */
    var shizukuUp by mutableStateOf(false)
        private set
    val logs = mutableStateListOf<String>()
    /** 要告诉用户的一句话（界面上用 Toast 显示）。 */
    var message by mutableStateOf<String?>(null)

    val connected: Boolean get() = phase == Phase.CONNECTED

    /**
     * App 进程刚起来时，知道有没有可以连回的服务进程了（收到 Shizuku 的 binder 并 peek 过，或者等了 [SETTLE_MS] 还没有）。
     * 在这之前 App 不自己放雨声：服务进程在放的话，App 先放一下又交出去，会两份叠在一起响一下。
     */
    @Volatile var settled = false
        private set
    val intercepting: Boolean get() = connected && poll.running
    /** 主播模式在返听：麦克风那一路的引擎里带着雨声，别处就不再放一份。 */
    val micMonitoring: Boolean get() = connected && mic.running && mic.monState == "on"

    private lateinit var app: Context
    private val main = Handler(Looper.getMainLooper())
    private val exec = Executors.newSingleThreadScheduledExecutor { Thread(it, "asmr-link") }
    private val listeners = CopyOnWriteArrayList<() -> Unit>()
    @Volatile private var link: Link? = null
    /** 交给服务进程的 binder：这个 App 进程没了，服务进程那边就收到通知（见 server/ClientWatch.kt）。 */
    private val clientToken = Binder()
    @Volatile private var pendingShizukuStart = false
    private var lastLogSeq = 0L
    private var polling = false
    /** 上一次读到的「服务进程在放雨声」（后台记录只记变化）。 */
    private var lastRain: Boolean? = null

    /** 界面在前台时读得勤一些（位置图要动），否则 1.5 秒一次（通知栏用）。 */
    @Volatile var uiVisible = false
        set(v) {
            field = v
            if (v) exec.execute { pollOnce() }
        }

    private val args by lazy {
        Shizuku.UserServiceArgs(ComponentName(app.packageName, EngineService::class.java.name))
            .daemon(true)
            .processNameSuffix("engine")
            // 版本号用 APK 的安装时间：每次更新 / 重装后都不同，Shizuku 会结束旧的服务进程（还在跑旧代码），用新 APK 再起一个
            .version(installStamp())
    }

    private val conn = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            if (binder == null || !binder.pingBinder()) {
                addLog("# Shizuku 服务进程连不上")
                setPhase(Phase.IDLE)
                return
            }
            onConnected(BinderLink(binder), How.SHIZUKU)
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            onDisconnected("Shizuku 服务进程断开了")
        }
    }

    private fun installStamp(): Int = runCatching {
        (app.packageManager.getPackageInfo(app.packageName, 0).lastUpdateTime / 1000 % Int.MAX_VALUE).toInt()
    }.getOrDefault(BuildConfig.VERSION_CODE)

    fun addListener(l: () -> Unit) = listeners.add(l)
    fun removeListener(l: () -> Unit) = listeners.remove(l)
    private fun changed() = listeners.forEach { it() }

    /** App 进程启动时调用一次。 */
    fun init(context: Context) {
        app = context.applicationContext
        micBlockWanted = prefs().getBoolean("mic_block", false)
        Shizuku.addBinderReceivedListenerSticky {
            updateShizuku()
            KeepAlive.event("收到 Shizuku 的连接（Shizuku 在运行）")
            // 服务进程可能还在（App 被杀后它继续跑）：连回去；不在就什么也不做
            if (phase == Phase.IDLE && granted()) peek() else settle()
        }
        // 没有 Shizuku（或者它迟迟不回）：过一会儿就当没有服务进程
        main.postDelayed(::settle, SETTLE_MS)
        Shizuku.addBinderDeadListener {
            updateShizuku()
            KeepAlive.event("Shizuku 停止了")
            if (how == How.SHIZUKU) onDisconnected("Shizuku 停止了")
        }
        Shizuku.addRequestPermissionResultListener { code, result ->
            updateShizuku()
            if (code == REQ_SHIZUKU && pendingShizukuStart) {
                pendingShizukuStart = false
                if (result == PackageManager.PERMISSION_GRANTED) startShizuku() else addLog("# 没有得到 Shizuku 授权")
            }
        }
    }

    private fun granted(): Boolean = runCatching {
        Shizuku.pingBinder() && !Shizuku.isPreV11() && Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED
    }.getOrDefault(false)

    private fun updateShizuku() {
        val s = when {
            !Shizuku.pingBinder() -> "没运行（先在 Shizuku 里启动它）"
            Shizuku.isPreV11() -> "版本太旧，请更新 Shizuku"
            Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED -> "可用，还没授权给本 App"
            else -> "可用（" + (if (Shizuku.getUid() == 0) "root" else "adb") + " 身份）"
        }
        val up = runCatching { Shizuku.pingBinder() && !Shizuku.isPreV11() }.getOrDefault(false)
        main.post {
            shizuku = s
            shizukuUp = up
        }
    }

    /**
     * 从主播页启动服务进程：连上后打开主播模式。全局模式的拦截保持上次的状态，从没用过的话不开
     * （只想当主播的人，不该一启动就把所有 App 的声音都处理了）。
     */
    private fun wantMic() {
        val p = prefs()
        val e = p.edit().putBoolean("mic_on", true)
        if (!p.contains("paused")) e.putBoolean("paused", true)
        e.apply()
    }

    /** 用 Shizuku 起服务进程（常驻）。没授权时先弹 Shizuku 的授权框。[forMic]：从主播页启动（见 [wantMic]）。 */
    fun startShizuku(forMic: Boolean = false) {
        if (phase != Phase.IDLE) return
        if (forMic) wantMic()
        if (!Shizuku.pingBinder()) {
            message = "Shizuku 没在运行：先打开 Shizuku 启动它（无线调试或 root）"
            return
        }
        if (Shizuku.isPreV11()) {
            message = "Shizuku 版本太旧"
            return
        }
        if (Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED) {
            pendingShizukuStart = true
            Shizuku.requestPermission(REQ_SHIZUKU)
            return
        }
        setPhase(Phase.STARTING, How.SHIZUKU)
        addLog("# 用 Shizuku 启动服务进程（常驻）")
        try {
            Shizuku.bindUserService(args, conn)
        } catch (e: Throwable) {
            addLog("# Shizuku 启动失败：${e.javaClass.simpleName}: ${e.message}")
            setPhase(Phase.IDLE)
        }
    }

    /** 连回还在跑的 Shizuku 服务进程；它不在时什么也不做。 */
    private fun peek() {
        try {
            val v = Shizuku.peekUserService(args, conn)
            if (v >= 0) {
                addLog("# 服务进程还在运行，连回去")
                setPhase(Phase.STARTING, How.SHIZUKU)
                return
            }
        } catch (e: Throwable) {
            Log.w(TAG, "peek", e)
        }
        settle()
    }

    /** 主线程上调用：见 [settled]。 */
    private fun settle() {
        if (settled) return
        settled = true
        Settings.resyncRain()
    }

    /** 用 su 起服务进程（跟着 App 进程走）。 */
    fun startRoot(forMic: Boolean = false) {
        if (phase != Phase.IDLE) return
        if (forMic) wantMic()
        setPhase(Phase.STARTING, How.ROOT)
        addLog("# 用 root 启动服务进程")
        exec.execute {
            val p = try {
                ProcessBuilder("su", "-c", serverCommand()).start()
            } catch (e: Throwable) {
                addLog("# root 启动失败：${e.javaClass.simpleName}: ${e.message}")
                setPhase(Phase.IDLE)
                return@execute
            }
            onConnected(PipeLink(p, onLine = ::addLog, onDead = { onDisconnected("root 服务进程退出了") }), How.ROOT)
        }
    }

    /** su 起服务进程的命令（adb 调试时手动跑的也是这条，见 tools/server.sh）。 */
    fun serverCommand(): String {
        val ai = app.applicationInfo
        val apk = ai.sourceDir
        val lib = ai.nativeLibraryDir + "/libasmrglobal.so"
        return "CLASSPATH='$apk' exec app_process /system/bin $MAIN_CLASS --apk '$apk' --lib '$lib' --client-uid ${ai.uid}"
    }

    private fun onConnected(l: Link, h: How) {
        exec.execute {
            link = l
            lastLogSeq = 0L
            val hi = l.call("hello") ?: return@execute onDisconnected("服务进程没有回应")
            addLog("服务进程：$hi")
            noteEngine(hi)
            lastRain = null
            // Shizuku 连回已在跑的服务进程时不看版本号：更新 App 之后连回的可能还是旧进程（跑的是旧代码，
            // 比如暂停拦截时不放背景音）。它的 APK 和现在的不一样（旧版没有 apk 命令）就结束它，用新 APK 再起一个；只试一次
            if (h == How.SHIZUKU && !restartedStale && l.call("apk") != app.applicationInfo.sourceDir) {
                restartedStale = true
                return@execute restartStale(l)
            }
            // 让服务进程盯着这个 App 进程：被划掉、反复闪退时它自己停下退出
            (l as? BinderLink)?.attach(clientToken)
            main.post {
                hello = hi
                how = h
                phase = Phase.CONNECTED
                changed()
                settled = true
                Settings.resyncRain() // 连上了：雨声、呼吸音、自动掏耳改由服务进程放（推过配置后它自己开始）
            }
            // 雨声的暂停（通知栏）：这边暂停着就让服务进程也停（在推配置之前，免得它先响一下）；
            // 服务进程里暂停着（上一个 App 进程暂停的）就跟着它
            val enginePaused = l.call("poll")?.let { runCatching { JSONObject(it).optBoolean("rain_paused") }.getOrNull() } ?: false
            if (Playback.pausedByUser && !enginePaused) l.call("rain 0")
            if (enginePaused && !Playback.pausedByUser) main.post { Playback.adoptPause() }
            // 先把参数推过去，再开始拦截（不然头一下是服务进程默认参数的声音）
            Settings.snapshot()?.let { sendConfig(l, it) }
            // 新起的进程还没在拦截；用户上次没暂停的话就开始。连回已在跑的进程时保持它原来的状态
            if (l.call("status") != "running" && !paused()) {
                val r = l.call("start")
                if (r != "ok") addLog("# 开始拦截失败：$r")
            }
            // 主播模式同理：上次开着（或者屏蔽着麦克风）就照样打开；连回已在跑的进程时保持它原来的状态，
            // 只有「屏蔽麦克风」以存着的选择为准（服务进程还没连上时点的也要算数）
            val p = prefs()
            val r = when {
                l.call("mic status") == "running" -> l.call("mic set block=${if (p.getBoolean("mic_block", false)) 1 else 0}")
                p.getBoolean("mic_on", false) -> l.call("mic start " + micArgs())
                p.getBoolean("mic_block", false) -> l.call("mic set " + micArgs())
                else -> "ok"
            }
            if (r != "ok") addLog("# 主播模式开始失败：$r")
            InterceptService.start(app)
            if (!polling) {
                polling = true
                exec.execute(::pollLoop)
            }
        }
    }

    /** 连上的 Shizuku 服务进程是更新 App 之前起的：让它退出、注销，等断开处理完再用新 APK 起一个。 */
    @Volatile private var restartedStale = false

    private fun restartStale(l: Link) {
        addLog("# 服务进程是更新 App 之前起的（还在跑旧代码）：重新启动")
        KeepAlive.event("服务进程是更新 App 之前起的：重新启动")
        forgetEngine()
        l.call("exit")
        main.post { runCatching { Shizuku.unbindUserService(args, conn, true) } }
        onDisconnected("旧的服务进程已退出")
        exec.schedule({ main.post { startShizuku() } }, 1500, TimeUnit.MILLISECONDS)
    }

    private fun onDisconnected(why: String) {
        exec.execute {
            if (link == null && phase == Phase.IDLE) return@execute
            link?.close()
            link = null
            addLog("# $why")
            KeepAlive.event("服务进程断开：$why")
            main.post {
                phase = Phase.IDLE
                how = null
                hello = null
                poll = Poll()
                mic = Mic()
                changed()
                settled = true
                Settings.resyncRain() // 全局模式停了：雨声改回 App 自己放（网页模式的规则）
            }
        }
    }

    private fun setPhase(p: Phase, h: How? = how) {
        main.post {
            phase = p
            how = if (p == Phase.IDLE) null else h
            changed()
            // 开始连服务进程时 App 先停下自己的雨声（连上后由服务进程放）；没连成时再放回来
            Settings.resyncRain()
        }
    }

    // ---- 配置

    @Volatile private var pendingConfig: String? = null

    /**
     * 配置变了（[Settings] 调用）：把整份配置文件推给服务进程，连续改动只推最新的一份。
     * 推整份而不是只推 `params`：左右双人的延迟、排布、自动平衡存在配置文件里 `params` 之外，
     * 两种模式这样用的是同一份配置。
     */
    fun pushConfig(text: String) {
        val first = synchronized(this) {
            val f = pendingConfig == null
            pendingConfig = text
            f
        }
        if (first) {
            exec.execute {
                val t = synchronized(this) { pendingConfig.also { pendingConfig = null } } ?: return@execute
                link?.let { sendConfig(it, t) }
            }
        }
    }

    private fun sendConfig(l: Link, text: String) {
        val r = l.call("config " + Base64.encodeToString(text.toByteArray(), Base64.NO_WRAP))
        if (r != null && r != "ok") addLog("# 配置没推过去：$r")
    }

    // ---- 控制

    private fun prefs() = app.getSharedPreferences("ui", 0)
    private fun paused() = prefs().getBoolean("paused", false)

    /** 开始 / 暂停拦截（记住选择：下次起服务进程时照这个来）。 */
    fun setIntercept(on: Boolean) {
        prefs().edit().putBoolean("paused", !on).apply()
        exec.execute {
            val l = link ?: return@execute
            val r = l.call(if (on) "start" else "stop")
            if (r != "ok") {
                addLog("# ${if (on) "开始" else "暂停"}拦截失败：$r")
                main.post { message = "${if (on) "开始" else "暂停"}拦截失败，详情见日志" }
            }
            pollOnce()
        }
    }

    // ---- 主播模式（拦截麦克风）

    /** 调试（adb）：没插耳机也返听（模拟器没有耳机）。不存。 */
    @Volatile private var monitorForce = false

    /** 主播模式的设置（`mic start` / `mic set` 的参数），取存着的选择。 */
    private fun micArgs(): String {
        val p = prefs()
        val mon = if (!p.getBoolean("mic_monitor", false)) "0" else if (monitorForce) "force" else "1"
        return "block=${if (p.getBoolean("mic_block", false)) 1 else 0} monitor=$mon keep=${if (p.getBoolean("mic_keep", false)) 1 else 0} " +
            "noise=${p.getFloat("mic_noise", -60f)}"
    }

    /** 打开 / 关闭主播模式（记住选择：下次起服务进程时照这个来）。 */
    fun setMic(on: Boolean) {
        prefs().edit().putBoolean("mic_on", on).apply()
        exec.execute {
            val l = link ?: return@execute
            val r = l.call(if (on) "mic start " + micArgs() else "mic stop")
            if (r != "ok") {
                addLog("# 主播模式${if (on) "开始" else "停止"}失败：$r")
                main.post { message = "主播模式${if (on) "开始" else "停止"}失败，详情见日志" }
            }
            pollOnce()
        }
    }

    /**
     * 屏蔽 / 恢复麦克风（记住选择）：屏蔽时服务进程不采集，各 App 录到的只有底噪。主播模式没开时服务进程只为屏蔽去拦截，
     * 恢复后各 App 录到的回到真麦克风。服务进程没连上时只存下来，连上后生效。
     */
    fun setMicBlock(on: Boolean) {
        prefs().edit().putBoolean("mic_block", on).apply()
        micBlockWanted = on
        exec.execute {
            val l = link ?: return@execute
            val r = l.call("mic set " + micArgs())
            if (r != "ok") {
                addLog("# ${if (on) "屏蔽" else "恢复"}麦克风失败：$r")
                main.post { message = "${if (on) "屏蔽" else "恢复"}麦克风失败，详情见日志" }
            }
            pollOnce()
        }
    }

    /** 返听（[force]：调试用，没插耳机也返听）、麦克风常开、底噪电平（dBFS，≥ 0 = 不垫）：存下来，运行中的话马上生效。 */
    fun setMicMonitor(on: Boolean, force: Boolean = false) {
        monitorForce = on && force
        prefs().edit().putBoolean("mic_monitor", on).apply()
        pushMicOptions()
    }

    fun setMicKeep(on: Boolean) {
        prefs().edit().putBoolean("mic_keep", on).apply()
        pushMicOptions()
    }

    fun setMicNoise(db: Float) {
        prefs().edit().putFloat("mic_noise", db).apply()
        pushMicOptions()
    }

    /** 存着的主播模式设置（服务进程没连上时界面上显示它）。 */
    fun micPrefs(): Mic {
        val p = prefs()
        return Mic(monitor = p.getBoolean("mic_monitor", false), keep = p.getBoolean("mic_keep", false), noise = p.getFloat("mic_noise", -60f))
    }

    private fun pushMicOptions() {
        exec.execute {
            val l = link ?: return@execute
            val r = l.call("mic set " + micArgs())
            if (r != "ok") addLog("# 主播模式的设置没推过去：$r")
            pollOnce()
        }
    }

    /** 让服务进程停止拦截并退出。 */
    fun exit() {
        exec.execute {
            val l = link ?: return@execute
            val h = how
            forgetEngine()
            l.call("exit")
            if (h == How.SHIZUKU) main.post { runCatching { Shizuku.unbindUserService(args, conn, true) } }
            onDisconnected("服务进程已退出")
        }
    }

    /** 背景音那条流暂停 / 继续（通知栏的暂停，见 Playback）：服务进程在放时让它停 / 接着放；没连着时什么也不做。 */
    fun setExtrasPaused(paused: Boolean) {
        exec.execute {
            val l = link ?: return@execute
            val r = l.call("rain ${if (paused) 0 else 1}")
            if (r != null && r != "ok") addLog("# 雨声${if (paused) "暂停" else "继续"}失败：$r")
            pollOnce()
        }
    }

    // ---- 后台记录（见 KeepAlive）

    /**
     * 连上服务进程时记一笔：PID、已经运行了多久。和上次连着的 PID 不一样（中间没有在 App 里退出过），
     * 说明上一个服务进程没了：App 被划掉、反复闪退时它自己退出（server/ClientWatch.kt），或者被结束了（Shizuku 停了……），
     * 后台记录里写出来。
     */
    private fun noteEngine(hi: String) {
        val pid = Regex("""\bpid=(\d+)""").find(hi)?.groupValues?.get(1) ?: "?"
        val up = Regex("""\bup=(\d+)""").find(hi)?.groupValues?.get(1)?.toLongOrNull()
        val p = prefs()
        val last = p.getString("engine_pid", null)
        val lost = if (last != null && last != pid) "；上次连着的 pid $last 已经不在了（自己退出了或被结束了）" else ""
        KeepAlive.event("连上服务进程 pid $pid" + (up?.let { "，已运行 ${duration(it)}" } ?: "") + lost)
        p.edit().putString("engine_pid", pid).commit()
    }

    /** 主动让服务进程退出（退出服务、换掉旧进程）：下次连上新的不算"被结束"。 */
    private fun forgetEngine() = prefs().edit().remove("engine_pid").commit()

    private fun duration(sec: Long): String = when {
        sec < 60 -> "$sec 秒"
        sec < 3600 -> "${sec / 60} 分钟"
        else -> "${sec / 3600} 小时 ${sec % 3600 / 60} 分"
    }

    // ---- 定时读状态

    private fun pollLoop() {
        if (link == null) {
            polling = false
            return
        }
        pollOnce()
        exec.schedule(::pollLoop, if (uiVisible) 250 else 1500, TimeUnit.MILLISECONDS)
    }

    private fun pollOnce() {
        val l = link ?: return
        val r = l.call("poll") ?: return onDisconnected("服务进程没了")
        val o = runCatching { JSONObject(r) }.getOrNull() ?: return
        val t = o.optJSONArray("tele")
        val p = Poll(
            running = o.optBoolean("running"),
            rain = o.optBoolean("rain"),
            rainPaused = o.optBoolean("rain_paused"),
            up = o.optLong("up"),
            tele = if (t != null) FloatArray(t.length()) { t.optDouble(it).toFloat() } else FloatArray(0),
            inPeak = o.optDouble("in").toFloat(),
            outPeak = o.optDouble("out").toFloat(),
            lagIn = o.optDouble("lag_in", -1.0).toFloat(),
            lagBuf = o.optDouble("lag_buf", -1.0).toFloat(),
            lagDev = o.optDouble("lag_dev", -1.0).toFloat(),
            engine = o.optDouble("engine").toFloat(),
            underruns = o.optInt("underruns"),
            drops = o.optInt("drops"),
            bypass = o.optString("bypass"),
            fatal = o.optString("fatal").ifEmpty { null },
        )
        val mo = o.optJSONObject("mic")
        val mt = o.optJSONArray("mic_tele")
        val m = if (mo == null) {
            Mic()
        } else {
            val vs = mo.optJSONArray("victims")
            Mic(
                running = mo.optBoolean("running"),
                send = mo.optBoolean("send"),
                block = mo.optBoolean("block"),
                monitor = mo.optBoolean("monitor"),
                monState = mo.optString("mon_state", "off"),
                keep = mo.optBoolean("keep"),
                noise = mo.optDouble("noise", -60.0).toFloat(),
                capturing = mo.optBoolean("capturing"),
                how = mo.optString("how"),
                victims = if (vs != null) List(vs.length()) { victimLabel(vs.optJSONObject(it)) } else emptyList(),
                inPeak = mo.optDouble("in", 0.0).toFloat(),
                outPeak = mo.optDouble("out", 0.0).toFloat(),
                lagCap = mo.optDouble("lag_cap", -1.0).toFloat(),
                lagBuf = mo.optDouble("lag_buf", -1.0).toFloat(),
                lagPipe = mo.optDouble("lag_pipe", -1.0).toFloat(),
                monBuf = mo.optDouble("mon_buf", -1.0).toFloat(),
                monDev = mo.optDouble("mon_dev", -1.0).toFloat(),
                engine = mo.optDouble("engine", 0.0).toFloat(),
                startMs = mo.optDouble("start_ms", -1.0).toFloat(),
                underruns = mo.optInt("underruns"),
                drops = mo.optInt("drops"),
                note = mo.optString("note"),
                tele = if (mt != null) FloatArray(mt.length()) { mt.optDouble(it).toFloat() } else FloatArray(0),
            )
        }
        val seq = o.optLong("log")
        if (seq != lastLogSeq) {
            val since = if (seq < lastLogSeq) 0L else lastLogSeq // 服务进程换了一个：从头取
            l.call("logs $since")?.takeIf { it.isNotEmpty() }?.lines()?.forEach {
                addLog(it)
                // 雨声那条流出的错也记进后台记录（刚连上时取的是以前的日志，不重复记）
                if (since > 0 && it.startsWith("warn 雨声")) KeepAlive.event("服务进程：" + it.removePrefix("warn "))
            }
            lastLogSeq = seq
        }
        if (p.rain != lastRain) {
            if (lastRain != null || p.rain) KeepAlive.event(if (p.rain) "服务进程开始放" + (if (Settings.ready) Settings.bgName else "背景音") else "服务进程放的背景音停了")
            lastRain = p.rain
        }
        main.post {
            poll = p
            mic = m
            changed()
        }
    }

    /** 一个正在录音的 App 在界面上怎么写：包名，后面是录音的种类（通话、摄像……）和异常情况。 */
    private fun victimLabel(v: JSONObject?): String {
        if (v == null) return ""
        val kind = when (v.optInt("src")) {
            7 -> "（通话）"
            5 -> "（摄像）"
            6 -> "（语音识别）"
            else -> ""
        }
        val bad = if (!v.optBoolean("routed", true)) "，没换掉" else if (v.optBoolean("silenced")) "，被系统静音" else ""
        return v.optString("pkg") + kind + bad
    }

    fun addLog(line: String) {
        Log.i(TAG, line)
        main.post {
            logs.add(line)
            while (logs.size > MAX_LOG) logs.removeAt(0)
        }
    }
}
