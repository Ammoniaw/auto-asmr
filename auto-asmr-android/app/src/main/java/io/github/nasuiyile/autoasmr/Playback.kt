package io.github.nasuiyile.autoasmr

import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.webkit.WebViewCompat
import io.github.nasuiyile.autoasmr.global.Controller

/**
 * 播放的总控：每秒看一次（不依赖界面，切到后台也照常跑）。
 *
 * - **前台服务**（[PlaybackService]）：App 的界面开着（[uiAlive]）、全局模式又没在用时一直开着，通知栏里随时找得到
 *   auto-asmr，可以退出（全局模式在用时它自己有一条通知，这条就不重复了）。App 自己有声音（网页在出声、雨声 / 呼吸音 /
 *   自动掏耳在响）时不管界面开没开都开着，换成播放通知（[media]，带媒体会话），可以暂停 / 继续；没声音 30 秒后换回普通通知
 *   （界面也关了就关掉）。用户从通知栏暂停的，10 分钟内都留着播放通知，方便接着放。前台服务让 App 在后台、锁屏时不被冻结，
 *   Android 17 的后台音频限制也认它（有前台服务就不静音）。全局模式的服务进程在放雨声时不开播放通知
 *   （声音不是 App 进程放的，媒体会话写着在播放却没有声音，厂商系统可能当成作弊保活），全局模式自己的通知里写着。
 *   开起来不到 [MIN_RUN_MS] 不关：刚 startForegroundService 就 stopService、服务还没来得及 startForeground 时，系统会直接让 App 崩掉。
 * - **暂停 / 继续**：让正在出声的标签页里所有框架的媒体和 Web Audio 暂停 / 继续（发消息给注入的脚本），雨声也一起停
 *   （服务进程在放的也停，见 [Controller.setExtrasPaused]）；界面没开过（进程是在后台被拉起的）时也能用。
 * - **截取自检**：网页在出声、却 4 秒都没有被截到的 AAudio 流，就装上备用的 inline hook，并让这个标签页静音约 6 秒
 *   再恢复（Chromium 关掉旧流、开一条新流，新流就截得到）；装了还截不到，就提示这个 WebView 不支持。
 */
object Playback {
    private const val TAG = "AsmrPlayback"
    private const val KEEP_MS = 30_000L
    private const val KEEP_PAUSED_MS = 10 * 60_000L
    private const val MIN_RUN_MS = 5_000L

    var browser: Browser? = null
    private lateinit var app: Context
    private val main = Handler(Looper.getMainLooper())

    /** 用户从通知栏 / 耳机按键暂停了。 */
    var pausedByUser by mutableStateOf(false)
        private set
    /** 截取有问题时给用户看的提示；没问题时为 null。 */
    var hookProblem by mutableStateOf<String?>(null)
        private set
    var serviceRunning by mutableStateOf(false)
        private set
    /** 主界面开着（MainActivity 建好、还没被关掉 / 移出最近任务）：这期间通知栏里一直有 auto-asmr。 */
    var uiAlive = false
    /** 通知栏「退出」时关掉主界面（MainActivity 设置）。 */
    var closeUi: (() -> Unit)? = null
    /**
     * 这个进程里打开过界面。App 自己的雨声只在这之后放：Shizuku 送连接、系统重新拉起服务时，进程是在后台起的，
     * 那时没有播放的前台服务（Android 17 起会被静音），也不该突然响起来。
     */
    var uiStarted = false
        private set
    /** 用户在通知栏点了「退出」（再打开界面时清掉）：网页声音和雨声都停下。 */
    var exited = false
        private set
    /** 通知该是播放通知（有声音、刚停不到 30 秒、用户暂停不到 10 分钟），否则是普通的常驻通知。 */
    var media = false
        private set

    private var lastSound = 0L
    private var lastTitle = "auto-asmr"
    private var startedAt = 0L
    private var startBlocked = false
    private var pausedAt = 0L
    private var noHookSec = 0
    private var triedInline = false

    fun init(context: Context) {
        app = context.applicationContext
        main.post(tick)
    }

    private val tick = object : Runnable {
        override fun run() {
            runCatching { check() }.onFailure { Log.w(TAG, "check", it) }
            main.postDelayed(this, 1000)
        }
    }

    /** 此刻 App 自己有没有声音（网页在出声或者 App 自己的雨声在响；全局模式的服务进程放的不算）。 */
    fun sounding(): Boolean = browser?.audibleTab != null || NativeHook.rainPlaying()

    /** 播放通知的标题：出声的网页的标题，或者在放的背景音（「呼吸音 + 掏耳声」）；暂停、刚停时用最后一次的。 */
    fun title(): String {
        val t = browser?.audibleTab
        val now = when {
            t != null -> t.title.ifEmpty { t.url }
            NativeHook.rainPlaying() -> Settings.bgName
            else -> ""
        }
        if (now.isNotEmpty()) lastTitle = now
        // 进程刚被重新拉起、暂停着：还没放过，标题用开着的背景音
        if (now.isEmpty() && lastTitle == "auto-asmr" && Settings.ready && Settings.extrasOn) return Settings.bgName
        return lastTitle
    }

    /** 播放通知的第二行。 */
    fun subtitle(): String = when {
        pausedByUser -> "已暂停"
        browser?.audibleTab != null -> if (Settings.webDry) "原声（效果已关闭）" else "ASMR 效果"
        else -> "auto-asmr"
    }

    private fun check() {
        val now = SystemClock.elapsedRealtime()
        val sounding = sounding()
        if (sounding) lastSound = now
        media = sounding || now - lastSound < KEEP_MS || (pausedByUser && now - pausedAt < KEEP_PAUSED_MS)
        val keep = media || (uiAlive && Controller.phase == Controller.Phase.IDLE)
        if (keep && !serviceRunning && !startBlocked) {
            startService()
        } else if (!keep && serviceRunning && now - startedAt >= MIN_RUN_MS) {
            stopService()
        }
        PlaybackService.instance?.update()
        selfCheck()
    }

    private fun startService() {
        try {
            app.startForegroundService(Intent(app, PlaybackService::class.java))
            serviceRunning = true
            startedAt = SystemClock.elapsedRealtime()
            KeepAlive.event("播放通知（前台服务）开始")
        } catch (e: Exception) {
            // Android 12 起不能从后台启动前台服务：一般是在界面上开始的，那时已经开了，这里只是兜底。
            // 失败了就等回到界面再试（[onForeground]），不每秒重试
            Log.w(TAG, "前台服务启动失败：$e")
            KeepAlive.event("播放通知（前台服务）开不起来：${e.javaClass.simpleName}")
            startBlocked = true
        }
    }

    /** PlaybackService 里 startForeground 被系统拒绝了：当它没开，回到界面再试。 */
    fun serviceFailed(e: Exception) {
        Log.w(TAG, "前台服务开不起来：$e")
        KeepAlive.event("播放通知（前台服务）开不起来：${e.javaClass.simpleName}")
        serviceRunning = false
        startBlocked = true
    }

    /** 回到界面（MainActivity.onResume）：之前在后台没开起来的前台服务可以再试。 */
    fun onForeground() {
        startBlocked = false
    }

    private fun stopService() {
        app.stopService(Intent(app, PlaybackService::class.java))
        serviceRunning = false
        KeepAlive.event("播放通知（前台服务）关掉")
    }

    fun pause() {
        pausedByUser = true
        pausedAt = SystemClock.elapsedRealtime()
        browser?.sendToAudible("pause")
        Settings.resyncRain()
        Controller.setExtrasPaused(true)
        KeepAlive.event("暂停（通知栏 / 耳机按键）")
        PlaybackService.instance?.update()
    }

    fun resume() {
        pausedByUser = false
        lastSound = SystemClock.elapsedRealtime()
        browser?.sendToAudible("play")
        Settings.resyncRain()
        Controller.setExtrasPaused(false)
        KeepAlive.event("继续（通知栏 / 耳机按键）")
        PlaybackService.instance?.update()
    }

    /** 连回的服务进程里雨声是暂停着的（上一个 App 进程里暂停的）：这边也算暂停，通知栏上可以接着放。 */
    fun adoptPause() {
        if (pausedByUser) return
        pausedByUser = true
        pausedAt = SystemClock.elapsedRealtime()
        Settings.resyncRain()
        PlaybackService.instance?.update()
    }

    fun togglePause() = if (pausedByUser) resume() else pause()

    /** 通知栏的「退出」：停掉网页的声音，关掉主界面和通知。全局模式、正在转换的文件不受影响（各自有自己的控制）。 */
    fun exit() {
        exited = true
        browser?.sendToAudible("pause")
        pausedByUser = false
        lastSound = 0L
        media = false
        uiAlive = false
        Settings.resyncRain()
        closeUi?.invoke()
        if (serviceRunning) stopService()
    }

    /** 主界面建好了（MainActivity.onCreate）：通知栏里开始常驻；第一次打开或之前退出过的话，雨声按设置开始 / 恢复。 */
    fun uiCreated() {
        uiAlive = true
        val first = !uiStarted
        uiStarted = true
        if (exited || first) {
            exited = false
            Settings.resyncRain()
        }
    }

    private fun selfCheck() {
        val b = browser ?: return
        val st = NativeHook.hookState()
        if (st[2] > 0) {
            noHookSec = 0
            hookProblem = null
            return
        }
        if (b.audibleTab == null) {
            noHookSec = 0
            return
        }
        noHookSec++
        if (noHookSec != 4) return
        val wv = WebViewCompat.getCurrentWebViewPackage(app)?.let { "${it.packageName} ${it.versionName}" } ?: "未知"
        if (!triedInline && st[1] == 0) {
            triedInline = true
            val fails = NativeHook.installInline()
            Log.w(TAG, "网页在出声但没截到声音（PLT hook 截到的调用方 ${st[0]} 个），改用 inline hook：失败 $fails 个；WebView $wv")
            hookProblem = "没有截获到网页的声音，正在改用备用方式：声音会停几秒再恢复。"
            b.audibleTab?.let { b.reopenAudio(it) }
            noHookSec = -10 // 静音 6 秒、重新开流的这段时间不算
        } else {
            Log.w(TAG, "备用方式也没截到声音；WebView $wv")
            hookProblem = "截不到这个网页的声音（WebView $wv）。声音照常播放，但没有 ASMR 效果。"
        }
    }
}
