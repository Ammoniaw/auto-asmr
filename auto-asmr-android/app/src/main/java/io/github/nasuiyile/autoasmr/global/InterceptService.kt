package io.github.nasuiyile.autoasmr.global

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import io.github.nasuiyile.autoasmr.MainActivity
import io.github.nasuiyile.autoasmr.R
import io.github.nasuiyile.autoasmr.Settings

/**
 * 前台服务：连着服务进程时一直开着（全局模式和主播模式是同一个服务进程，共用这条通知）。通知栏显示状态，可以暂停 / 继续拦截、退出
 * （安卓版没有原声：拦截着就加效果）；在拦截麦克风时第一个按钮是「屏蔽麦克风 / 取消屏蔽」（这时全局模式没开就不放「继续拦截」）
 * （App 第一次打开时问一次通知权限；没给时服务照常运行，只是通知栏里不显示，在系统设置里打开通知后回到 App 就会出来）。
 * 这期间网页模式的常驻通知不再重复显示（网页在出声时它的播放通知照样有）。
 * root 方式下服务进程跟着 App 进程走，前台服务让 App 进程不容易被系统回收。
 *
 * 被系统杀掉后会被重新拉起（START_STICKY）：这时 App 进程是新的，[Controller] 收到 Shizuku 的 binder 后会连回还在跑的
 * 服务进程（引擎一直在处理声音，不受影响），通知随之恢复；10 秒内没连上就自己关掉。
 */
class InterceptService : Service() {
    private var last = ""
    private val main = Handler(Looper.getMainLooper())
    private val listener: () -> Unit = { main.post { update() } }
    private val giveUp = Runnable { if (!Controller.connected) stopSelf() }

    override fun onCreate() {
        super.onCreate()
        instance = this
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "拦截", NotificationManager.IMPORTANCE_LOW).apply {
                description = "在处理其他 App 的声音时显示，可以暂停拦截"
                setShowBadge(false)
            },
        )
        Controller.addListener(listener)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACT_TOGGLE -> Controller.setIntercept(!Controller.poll.running)
            ACT_BLOCK -> Controller.setMicBlock(!Controller.mic.block)
            ACT_EXIT -> Controller.exit()
        }
        try {
            startForeground(ID, build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } catch (e: Exception) {
            // 系统不让开（被重新拉起时 App 在后台、厂商限制……）：不抛出去（不然 App 一起来就崩，被拉起一次崩一次），
            // 这次就不要通知了，下次在界面上连服务进程时再开
            io.github.nasuiyile.autoasmr.KeepAlive.event("全局模式的前台服务开不起来：${e.javaClass.simpleName}")
            stopSelf()
            return START_NOT_STICKY
        }
        if (!Controller.connected) {
            // 被系统重新拉起（intent 为空）或刚开始连：等一会儿
            main.removeCallbacks(giveUp)
            main.postDelayed(giveUp, 10_000)
        }
        update()
        return START_STICKY
    }

    /** 重发一次通知（回到 App 时调用：用户可能刚在系统设置里打开了通知）。 */
    fun refresh() {
        last = ""
        update()
    }

    private fun update() {
        val c = Controller
        if (c.connected) main.removeCallbacks(giveUp) // 连上了：不再等
        if (c.phase == Controller.Phase.IDLE && !main.hasCallbacks(giveUp)) {
            stopSelf()
            return
        }
        val key = "${c.phase}|${c.poll.running}|${c.poll.rain}|${Settings.bgName}|${c.how}|${c.mic.running}|${c.mic.send}|${c.mic.block}|${c.mic.monState}"
        if (key == last) return
        last = key
        getSystemService(NotificationManager::class.java).notify(ID, build())
    }

    private fun build(): Notification {
        val c = Controller
        val text = when {
            c.phase == Controller.Phase.STARTING -> "正在连接服务进程…"
            !c.connected -> "服务进程没连上"
            else -> {
                // 两种模式各说一句：拦截其他 App 的声音（全局）、拦截麦克风（主播；屏蔽着时只说屏蔽）
                val play = if (c.poll.running) "拦截中" else if (c.mic.running) null else "已暂停拦截"
                val mic = when {
                    c.mic.block -> "麦克风已屏蔽"
                    c.mic.running -> "主播模式（麦克风）" + (if (c.mic.monState == "on") " · 返听" else "")
                    else -> null
                }
                // 暂停拦截时服务进程照样放雨声、呼吸音、自动掏耳：写出来，用户知道声音从哪来（「退出」能停）
                val bg = if (c.poll.rain && !c.poll.running) Settings.bgName else null
                // 没有在处理任何声音（暂停拦截、只屏蔽着麦克风）时不提效果
                val fx = if (c.poll.running || (c.mic.running && !c.mic.block)) "ASMR 效果" else null
                listOfNotNull(play, mic, bg, fx).joinToString(" · ") + "（通过 ${c.how?.label}）"
            }
        }
        // 只开着主播模式时点通知回到主播页
        val page = if (c.mic.running && !c.poll.running) "mic" else "global"
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java).putExtra("page", page).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        fun act(action: String, code: Int) = PendingIntent.getService(this, code, Intent(this, InterceptService::class.java).setAction(action), PendingIntent.FLAG_IMMUTABLE)
        val icon = Icon.createWithResource(this, R.drawable.ic_stat_asmr)
        val b = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_asmr)
            .setContentTitle(
                when {
                    c.mic.block -> "auto-asmr · 麦克风已屏蔽"
                    c.mic.running && !c.poll.running -> "auto-asmr 主播模式"
                    else -> "auto-asmr 全局模式"
                },
            )
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
        if (c.connected) {
            // 最多三个按钮。在拦截麦克风时第一个是屏蔽 / 取消屏蔽（人多半在别的 App 里，要够得着）；只开着主播模式时不放「继续拦截」
            val block = c.mic.running
            if (block) b.addAction(Notification.Action.Builder(icon, if (c.mic.block) "取消屏蔽" else "屏蔽麦克风", act(ACT_BLOCK, 4)).build())
            if (!block || c.poll.running) {
                b.addAction(Notification.Action.Builder(icon, if (c.poll.running) "暂停拦截" else "继续拦截", act(ACT_TOGGLE, 1)).build())
            }
            b.addAction(Notification.Action.Builder(icon, "退出", act(ACT_EXIT, 3)).build())
        }
        return b.build()
    }

    override fun onDestroy() {
        instance = null
        main.removeCallbacks(giveUp)
        Controller.removeListener(listener)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        const val CHANNEL = "intercept"
        /** 网页模式的前台服务（PlaybackService）用 1。 */
        const val ID = 2
        const val ACT_TOGGLE = "io.github.nasuiyile.autoasmr.global.TOGGLE"
        const val ACT_BLOCK = "io.github.nasuiyile.autoasmr.global.BLOCK"
        const val ACT_EXIT = "io.github.nasuiyile.autoasmr.global.EXIT"
        @Volatile var instance: InterceptService? = null

        fun start(ctx: Context) {
            // App 在后台时系统可能不让开前台服务（Android 12 起）；平时是在 App 界面上连服务进程时开，不受影响
            runCatching { ctx.startForegroundService(Intent(ctx, InterceptService::class.java)) }
                .onFailure {
                    Controller.addLog("# 前台服务开不起来：${it.javaClass.simpleName}")
                    io.github.nasuiyile.autoasmr.KeepAlive.event("全局模式的前台服务开不起来：${it.javaClass.simpleName}")
                }
        }
    }
}
