package io.github.nasuiyile.autoasmr

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.IBinder

/**
 * 前台服务（媒体播放类型）：App 开着时通知栏里一直有 auto-asmr（什么时候开、关由 [Playback] 决定）。
 * 安卓版没有原声：网页的声音总是加效果，通知里不再有「启用 / 关闭效果」。
 *
 * - **有声音**（网页在出声，或者雨声、呼吸音、自动掏耳在响：App 自己放的、全局模式的服务进程放的都算；
 *   刚停、用户刚暂停也算）：带媒体会话的播放通知，通知栏和锁屏上可以暂停 / 继续，耳机按键也能暂停 / 继续（MediaSession）。
 * - **没有声音**：普通的常驻通知「auto-asmr 正在运行」，可以退出（关掉界面和这条通知）。
 *   媒体控件暂停久了会被系统收起，所以没声音时不用播放通知。
 */
class PlaybackService : Service() {
    private var session: MediaSession? = null
    private var last: String? = null

    override fun onCreate() {
        super.onCreate()
        instance = this
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "运行和播放", NotificationManager.IMPORTANCE_LOW).apply {
                description = "App 开着时的常驻通知：暂停 / 继续网页声音、退出"
                setShowBadge(false)
            },
        )
        session = MediaSession(this, "auto-asmr").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() = Playback.resume()
                override fun onPause() = Playback.pause()
                override fun onStop() = Playback.pause()
            })
            isActive = true
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACT_TOGGLE -> Playback.togglePause()
            ACT_EXIT -> {
                Playback.exit()
                stopSelf()
                return START_NOT_STICKY
            }
        }
        try {
            startForeground(ID, build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
        } catch (e: Exception) {
            // 系统不让开（在后台、厂商限制……）：不抛出去，等回到界面再试（见 Playback.onForeground）
            Playback.serviceFailed(e)
            stopSelf()
        }
        return START_NOT_STICKY
    }

    /** 状态变了就更新通知和 MediaSession（[Playback] 每秒调一次，没变化时什么都不做）。 */
    fun update() {
        val key = "${Playback.media}|${Playback.pausedByUser}|${Playback.title()}|${Playback.subtitle()}"
        if (key == last) return
        last = key
        getSystemService(NotificationManager::class.java).notify(ID, build())
    }

    /** 重发一次通知（回到 App、刚给了通知权限时调用）。 */
    fun refresh() {
        last = null
        update()
    }

    private fun build(): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE)
        fun act(action: String, code: Int) = PendingIntent.getService(this, code, Intent(this, PlaybackService::class.java).setAction(action), PendingIntent.FLAG_IMMUTABLE)
        val b = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_asmr)
            .setContentIntent(open)
            .setOngoing(true)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
        val s = session
        if (!Playback.media) {
            // 没有声音：普通常驻通知（不带媒体会话，免得媒体控件里挂着一个不在播放的会话）
            s?.setPlaybackState(PlaybackState.Builder().setState(PlaybackState.STATE_NONE, PlaybackState.PLAYBACK_POSITION_UNKNOWN, 0f).build())
            return b.setContentTitle("auto-asmr 正在运行")
                .setContentText("ASMR 效果已启用")
                .setCategory(Notification.CATEGORY_SERVICE)
                .addAction(Notification.Action.Builder(Icon.createWithResource(this, R.drawable.ic_stat_asmr), "退出", act(ACT_EXIT, 3)).build())
                .build()
        }
        val paused = Playback.pausedByUser
        val title = Playback.title()
        val sub = Playback.subtitle()
        s?.setMetadata(MediaMetadata.Builder().putString(MediaMetadata.METADATA_KEY_TITLE, title).putString(MediaMetadata.METADATA_KEY_ARTIST, "auto-asmr").build())
        s?.setPlaybackState(
            PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP)
                .setState(if (paused) PlaybackState.STATE_PAUSED else PlaybackState.STATE_PLAYING, PlaybackState.PLAYBACK_POSITION_UNKNOWN, 1f)
                .build(),
        )
        val icon = Icon.createWithResource(this, R.drawable.ic_stat_asmr)
        return b.setContentTitle(title)
            .setContentText(sub)
            .setCategory(Notification.CATEGORY_TRANSPORT)
            .addAction(Notification.Action.Builder(icon, if (paused) "继续" else "暂停", act(ACT_TOGGLE, 1)).build())
            .setStyle(Notification.MediaStyle().setMediaSession(s?.sessionToken).setShowActionsInCompactView(0))
            .build()
    }

    override fun onDestroy() {
        instance = null
        session?.release()
        session = null
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        const val CHANNEL = "playback"
        const val ID = 1
        const val ACT_TOGGLE = "io.github.nasuiyile.autoasmr.TOGGLE"
        const val ACT_EXIT = "io.github.nasuiyile.autoasmr.EXIT"
        @Volatile var instance: PlaybackService? = null
    }
}
