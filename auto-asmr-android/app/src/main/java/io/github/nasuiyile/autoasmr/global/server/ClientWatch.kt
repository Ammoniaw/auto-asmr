package io.github.nasuiyile.autoasmr.global.server

import android.app.ActivityManager
import android.os.IBinder
import android.os.RemoteException
import android.os.SystemClock
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

/**
 * 服务进程跟着 App 走（Shizuku 方式；root 方式的服务进程本来就跟着管道走）。App 每次连上时交来一个 binder（[watch]），
 * 服务进程盯着它。App 进程没了（被划掉、被系统清掉、闪退）之后：
 *
 * - App 已经不在最近任务里（用户划掉了、一键清理了）：停止拦截和雨声，服务进程退出（[quit]）；
 * - 还在最近任务里（系统在后台清掉的）：照常处理、照常放，等 App 回来（系统重新拉起、用户点开都会连回来）；
 *   之后它被划掉了也退出；
 * - 两分钟里有 3 次连上不到 20 秒就没了（多半是一打开就闪退）：退出，免得声音停不下来。
 *   连上之后好好运行了一阵才被系统清掉的不算（厂商系统隔一阵清一次后台时，照样放）；
 * - 查不了最近任务时：30 秒内没回来就退出。
 *
 * 不这样的话，App 被划掉后（荣耀等手机会顺手结束进程、去掉通知）服务进程还在放声音，又没有通知能停。
 * 原生安卓上划掉开着前台服务的 App 时进程还在（通知也在），这里什么都不做。
 */
internal class ClientWatch(
    private val pkg: String,
    /** App 的 UID：不在主用户里（应用分身、工作资料）时不用只看主用户的系统接口。 */
    private val uid: Int,
    private val emit: (String) -> Unit,
    private val quit: (String) -> Unit,
) {
    private val lock = Any()
    private var token: IBinder? = null
    private var recipient: IBinder.DeathRecipient? = null
    /** App 进程没了的时间（elapsedRealtime）；0 = 连着。 */
    private var goneAt = 0L
    /** 这次连上的时间（elapsedRealtime）。 */
    private var connectedAt = 0L
    private var saidKept = false
    private val deaths = ArrayDeque<Long>()
    private val timer = Executors.newSingleThreadScheduledExecutor { Thread(it, "asmr-client").apply { isDaemon = true } }
    private var pending: ScheduledFuture<*>? = null
    /** 上一次是怎么查的最近任务（写进日志，真机上出问题时好查）。 */
    @Volatile private var how = ""

    /** App 连上了（每次连上都交一个新的 binder，进程没了它就死掉）。 */
    fun watch(t: IBinder) {
        synchronized(lock) {
            token?.let { old -> recipient?.let { runCatching { old.unlinkToDeath(it, 0) } } }
            val r = IBinder.DeathRecipient { died(t) }
            try {
                t.linkToDeath(r, 0)
            } catch (e: RemoteException) {
                return // 交过来的时候 App 就已经没了
            }
            token = t
            recipient = r
            connectedAt = SystemClock.elapsedRealtime()
            pending?.cancel(false)
            pending = null
            if (goneAt != 0L) emit("log App 回来了")
            goneAt = 0L
            saidKept = false
        }
    }

    private fun died(t: IBinder) {
        val why: String
        synchronized(lock) {
            if (t !== token) return
            token = null
            recipient = null
            val now = SystemClock.elapsedRealtime()
            goneAt = now
            if (now - connectedAt < 20_000) deaths.addLast(now) // 连上不到 20 秒就没了：像是一打开就闪退
            while (deaths.isNotEmpty() && now - deaths.first() > 120_000) deaths.removeFirst()
            if (deaths.size < 3) {
                emit("log App 进程没了：看它还在不在最近任务里")
                schedule(1500)
                return
            }
            why = "App 两分钟里有 ${deaths.size} 次连上不到 20 秒就没了（多半是一打开就闪退）"
        }
        quit(why)
    }

    private fun schedule(ms: Long) {
        pending = timer.schedule(::check, ms, TimeUnit.MILLISECONDS)
    }

    private fun check() {
        val since = synchronized(lock) { goneAt }
        if (since == 0L) return
        val inRecents = hasTask()
        val why: String
        synchronized(lock) {
            if (goneAt != since) return // 回来了（或者又换了一次）
            val gone = SystemClock.elapsedRealtime() - since
            when {
                inRecents == false -> why = "App 已经从最近任务里移除（$how）"
                inRecents == null && gone > 30_000 -> why = "App 30 秒没回来（查不到最近任务）"
                else -> {
                    if (inRecents == true && !saidKept) {
                        saidKept = true
                        emit("log App 还在最近任务里（$how；多半是被系统清掉的）：照常处理，等它回来")
                    }
                    // 刚没的一分钟里看得勤些（被重新拉起、被划掉多在这段时间），之后半分钟看一次
                    schedule(if (gone < 60_000) 5_000 else 30_000)
                    return
                }
            }
        }
        quit(why)
    }

    /** App 还在不在最近任务里；查不了时为 null。 */
    private fun hasTask(): Boolean? {
        // 系统接口：shell 身份有 REAL_GET_TASKS，看得到所有 App 的任务（shell 自己没有任务，列表不空就说明看得全）。
        // 只查主用户的：App 在别的用户里时直接看 dumpsys（它列出所有用户的）
        if (uid / 100_000 == 0) runCatching {
            val am = ProcessEnv.context().getSystemService(ActivityManager::class.java)
            @Suppress("DEPRECATION")
            val list = am.getRecentTasks(100, 0)
            if (list.isNotEmpty()) {
                how = "系统接口"
                return list.any { t ->
                    listOf(t.baseIntent?.component, t.baseActivity, t.topActivity, t.origActivity).any { it?.packageName == pkg }
                }
            }
        }
        // 退一步：dumpsys（最近任务一条一行「Recent #n: Task{… A=<UID>:<包名>}」，下面是它的 intent 等）
        val out = runCatching { run("dumpsys", "activity", "recents") }.getOrNull() ?: return null
        if (!out.contains("Recent #")) return null
        how = "dumpsys"
        return out.contains(pkg)
    }

    private fun run(vararg cmd: String): String? {
        val p = ProcessBuilder(*cmd).redirectErrorStream(true).start()
        val out = StringBuilder()
        val reader = Thread({ runCatching { p.inputStream.bufferedReader().forEachLine { out.appendLine(it) } } }, "asmr-dumpsys")
            .apply { isDaemon = true; start() }
        if (!p.waitFor(5, TimeUnit.SECONDS)) {
            p.destroy()
            return null
        }
        reader.join(1000)
        return out.toString()
    }
}
