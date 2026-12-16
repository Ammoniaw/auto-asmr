package io.github.nasuiyile.autoasmr

import android.annotation.SuppressLint
import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.app.ApplicationStartInfo
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.lazy.LazyListScope
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.Executors

/**
 * 后台运行。荣耀、华为这类手机的后台管理会在 App 放到后台或熄屏一阵后把它清掉 / 冻结（开着前台服务、正在出声也一样），
 * 系统自带白名单的音乐 App 不受影响，所以要用户自己放行。这里做两件事：
 *
 * - **设置入口**（[BackgroundCard]，背景音、呼吸音、自动掏耳开着时显示在全局页和网页的效果面板里，见 [backgroundCardItem]）：
 *   忽略电池优化（系统对话框）、荣耀 / 华为的「应用启动管理」（关掉自动管理，允许自启动、关联启动、后台活动），
 *   找不到时打开应用详情。
 * - **后台记录**：App 进程什么时候起的、上次是怎么结束的（系统记下的原因和当时的状态）、熄屏 / 亮屏、界面到后台 / 回前台、
 *   服务进程连上 / 断开（PID、已运行多久）、背景音由谁在放；App 崩溃时的异常和调用栈（[crashed]）。
 *   写在 `files/background.log`（最近 [MAX] 条），进程被杀也留着，卡片里点「后台记录」能看到：
 *   声音停了、闪退了以后打开 App 看一眼，就知道是谁停的、崩在哪。
 */
object KeepAlive {
    private const val TAG = "AsmrKeepAlive"
    private const val FILE = "background.log"
    private const val MAX = 150

    private lateinit var app: Context
    private val io = Executors.newSingleThreadExecutor { Thread(it, "asmr-bglog") }
    private val main = Handler(Looper.getMainLooper())
    private val fmt = SimpleDateFormat("MM-dd HH:mm:ss", Locale.ROOT)
    private var written = 0

    /** 后台记录（新的在后面），界面上显示。 */
    val events = mutableStateListOf<String>()

    /** 系统对本 App 不做电池优化（点过「允许后台运行」并同意了）。 */
    var ignoringBattery by mutableStateOf(false)
        private set

    /** 上次 App 进程是在后台被系统结束的：什么时候、原因（卡片上提示）；没有时为空。 */
    var lastKill by mutableStateOf<String?>(null)
        private set

    /** 荣耀、华为：有「应用启动管理」，默认的「自动管理」会清掉后台的 App。 */
    val strictVendor: Boolean
        get() = listOf(Build.MANUFACTURER, Build.BRAND).any { it.lowercase(Locale.ROOT) in setOf("honor", "huawei") }

    /** App 进程启动时调用一次。 */
    fun init(context: Context) {
        app = context.applicationContext
        // 崩溃时先把异常和调用栈写进后台记录（同步写，进程马上就没了），再交给系统照常处理
        val prev = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { t, e ->
            runCatching { crashed(t, e) }
            prev?.uncaughtException(t, e)
        }
        refresh()
        io.execute {
            load()
            add("App 进程启动")
            exitReasons()
        }
        watchStart()
        watchScreen()
    }

    /** 崩溃：异常和最前面的调用栈（本 App 的几行优先）同步写进文件。 */
    private fun crashed(t: Thread, e: Throwable) {
        val root = generateSequence(e) { it.cause }.last()
        val frames = (e.stackTrace.take(6) + root.stackTrace.filter { it.className.startsWith(app.packageName) }.take(6))
            .distinct().joinToString("\n") { "    at $it" }
        val cause = if (root !== e) "\n  起因：${root.javaClass.name}: ${root.message}" else ""
        // 崩溃可能发生在任何线程：不和后台记录的线程共用日期格式（SimpleDateFormat 不是线程安全的）
        val line = SimpleDateFormat("MM-dd HH:mm:ss", Locale.ROOT).format(Date()) + " App 崩溃（线程 ${t.name}）：${e.javaClass.name}: ${e.message}$cause\n$frames"
        Log.e(TAG, line)
        File(app.filesDir, FILE).appendText(line + "\n")
    }

    /** 记一条后台记录（任何线程）。 */
    fun event(text: String) {
        if (!::app.isInitialized) return
        io.execute { add(text) }
    }

    /** 重新看一次电池优化（回到界面时：可能刚在系统设置里改过）。 */
    fun refresh() {
        if (!::app.isInitialized) return
        ignoringBattery = app.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(app.packageName) == true
    }

    private fun add(text: String) {
        val line = fmt.format(Date()) + " " + text
        Log.i(TAG, line)
        val f = File(app.filesDir, FILE)
        runCatching { f.appendText(line + "\n") }
        // 文件只留最近的：攒到两倍再一起截掉
        if (++written >= MAX) {
            written = 0
            runCatching { f.readLines().takeLast(MAX) }.getOrNull()?.let { keep -> runCatching { f.writeText(keep.joinToString("\n", postfix = "\n")) } }
        }
        main.post {
            events.add(line)
            while (events.size > MAX) events.removeAt(0)
        }
    }

    private fun load() {
        val f = File(app.filesDir, FILE)
        val all = runCatching { f.readLines().filter { it.isNotBlank() } }.getOrNull() ?: return
        val old = all.takeLast(MAX)
        // 每次进程启动时也截一次：进程常被杀的话，每次写不满 MAX 条也会越攒越多
        if (all.size > MAX) runCatching { f.writeText(old.joinToString("\n", postfix = "\n")) }
        if (old.isNotEmpty()) main.post { events.addAll(0, old) }
    }

    /** 这次进程是因为什么起来的（Android 15 起系统有记录，启动做完后才齐全，所以等它做完再记）。 */
    private fun watchStart() {
        if (Build.VERSION.SDK_INT < 35) return
        val am = app.getSystemService(ActivityManager::class.java) ?: return
        runCatching {
            // 只回调这个进程这次的启动（系统记录里的 pid 常是 0，不拿它比）
            am.addApplicationStartInfoCompletionListener(io) { s ->
                val why = when (s.reason) {
                    ApplicationStartInfo.START_REASON_LAUNCHER, ApplicationStartInfo.START_REASON_LAUNCHER_RECENTS,
                    ApplicationStartInfo.START_REASON_START_ACTIVITY -> "打开界面"
                    ApplicationStartInfo.START_REASON_SERVICE -> "启动服务：被系统重新拉起，或点了通知栏"
                    ApplicationStartInfo.START_REASON_CONTENT_PROVIDER -> "被别的 App 调用：多半是 Shizuku 送来连接"
                    ApplicationStartInfo.START_REASON_BROADCAST -> "收到广播"
                    ApplicationStartInfo.START_REASON_BOOT_COMPLETE -> "开机"
                    else -> "代码 ${s.reason}"
                }
                add("这次 App 进程启动的原因：$why")
            }
        }.onFailure { Log.w(TAG, "读不到启动原因", it) }
    }

    /** 读系统记下的 App 进程结束原因（Android 11 起），新的写进记录；上次是在后台被系统结束的就在卡片上提示。 */
    private fun exitReasons() {
        if (Build.VERSION.SDK_INT < 30) return
        val am = app.getSystemService(ActivityManager::class.java) ?: return
        val list = runCatching { am.getHistoricalProcessExitReasons(app.packageName, 0, 8) }.getOrNull() ?: return
        val prefs = app.getSharedPreferences("ui", 0)
        val seen = prefs.getLong("bg_exit_seen", 0L)
        val fresh = list.filter { it.processName == app.packageName && it.timestamp > seen }.sortedBy { it.timestamp }
        if (fresh.isEmpty()) return
        prefs.edit().putLong("bg_exit_seen", fresh.last().timestamp).commit() // 马上写下：进程可能紧接着就没了
        for (e in fresh) {
            val desc = e.description?.takeIf { it.isNotBlank() }?.let { "（$it）" } ?: ""
            add("上次 App 进程结束于 ${fmt.format(Date(e.timestamp))}：${reasonName(e)}$desc，当时${importanceName(e.importance)}")
        }
        val last = fresh.last()
        val recent = System.currentTimeMillis() - last.timestamp < 3 * 24 * 3600_000L
        if (recent && systemKill(last.reason) && last.importance > ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND) {
            main.post { lastKill = "${fmt.format(Date(last.timestamp))}，${reasonName(last)}" }
        }
    }

    /** 被系统（或系统的后台管理）结束的；自己退出、崩溃、更新、用户在任务管理里停掉的不算。 */
    private fun systemKill(reason: Int): Boolean = reason in setOf(
        ApplicationExitInfo.REASON_SIGNALED,
        ApplicationExitInfo.REASON_LOW_MEMORY,
        ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE,
        ApplicationExitInfo.REASON_USER_REQUESTED,
        ApplicationExitInfo.REASON_OTHER,
        ApplicationExitInfo.REASON_DEPENDENCY_DIED,
        14, // REASON_FREEZER（Android 14）
        ApplicationExitInfo.REASON_UNKNOWN,
    )

    private fun reasonName(e: ApplicationExitInfo): String = when (e.reason) {
        ApplicationExitInfo.REASON_EXIT_SELF -> "自己退出"
        ApplicationExitInfo.REASON_SIGNALED -> "被信号 ${e.status} 结束"
        ApplicationExitInfo.REASON_LOW_MEMORY -> "内存不足被回收"
        ApplicationExitInfo.REASON_CRASH -> "崩溃"
        ApplicationExitInfo.REASON_CRASH_NATIVE -> "崩溃（原生代码）"
        ApplicationExitInfo.REASON_ANR -> "无响应"
        ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "启动失败"
        ApplicationExitInfo.REASON_PERMISSION_CHANGE -> "权限变了"
        ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> "占用资源过多"
        ApplicationExitInfo.REASON_USER_REQUESTED -> "被强行停止"
        ApplicationExitInfo.REASON_USER_STOPPED -> "用户在任务管理里停止"
        ApplicationExitInfo.REASON_DEPENDENCY_DIED -> "依赖的进程没了"
        ApplicationExitInfo.REASON_OTHER -> "系统结束"
        14 -> "冻结时被结束"
        15 -> "应用状态变化"
        16 -> "应用更新"
        else -> "原因不明（${e.reason}）"
    }

    private fun importanceName(i: Int): String = when {
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND -> "在前台"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE -> "在后台（开着前台服务）"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE -> "可见"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_PERCEPTIBLE -> "在后台（可感知）"
        i < ActivityManager.RunningAppProcessInfo.IMPORTANCE_CACHED -> "在后台"
        i < ActivityManager.RunningAppProcessInfo.IMPORTANCE_GONE -> "在后台（缓存）"
        else -> "已不在运行"
    }

    /** 熄屏 / 亮屏也记下来：声音停在熄屏后多久，一看就知道。 */
    private fun watchScreen() {
        val r = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                when (i.action) {
                    Intent.ACTION_SCREEN_OFF -> event("熄屏")
                    Intent.ACTION_SCREEN_ON -> event("亮屏")
                }
            }
        }
        val f = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_SCREEN_ON)
        }
        runCatching {
            if (Build.VERSION.SDK_INT >= 33) app.registerReceiver(r, f, Context.RECEIVER_NOT_EXPORTED) else app.registerReceiver(r, f)
        }.onFailure { Log.w(TAG, "收不到熄屏广播", it) }
    }

    /** 「允许后台运行」：系统的「忽略电池优化」对话框；打不开时去电池优化列表。 */
    @SuppressLint("BatteryLife")
    fun requestIgnoreBattery(ctx: Context) {
        val tries = listOf(
            Intent(android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${ctx.packageName}")),
            Intent(android.provider.Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS),
        )
        if (tries.none { start(ctx, it) }) openAppDetails(ctx)
    }

    /** 荣耀 / 华为的「应用启动管理」；别的手机或打不开时，打开本 App 的应用详情。 */
    fun openLaunchManager(ctx: Context) {
        if (strictVendor) {
            val pages = listOf(
                "com.hihonor.systemmanager/com.hihonor.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
                "com.huawei.systemmanager/com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
                "com.huawei.systemmanager/com.huawei.systemmanager.appcontrol.activity.StartupAppControlActivity",
            )
            for (p in pages) {
                val c = ComponentName.unflattenFromString(p) ?: continue
                if (start(ctx, Intent().setComponent(c))) return
            }
        }
        openAppDetails(ctx)
    }

    private fun openAppDetails(ctx: Context) {
        start(ctx, Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${ctx.packageName}")))
    }

    private fun start(ctx: Context, i: Intent): Boolean = try {
        ctx.startActivity(i)
        true
    } catch (e: Exception) {
        // 没有这个页面（ActivityNotFoundException），或厂商要求额外权限（SecurityException）：试下一个
        Log.i(TAG, "打不开 ${i.component ?: i.action}：$e")
        false
    }

    /** 卡片上的说明：要设置什么。 */
    fun advice(): String {
        val battery = if (ignoringBattery) "电池优化已经放行。" else "再点「允许后台运行」放行电池优化。"
        return if (strictVendor) {
            "荣耀、华为手机会在后台或熄屏一阵后停掉没放行的 App（开着通知、正在出声也一样）。" +
                "在「应用启动管理」里关掉 auto-asmr 的「自动管理」，打开允许自启动、关联启动和后台活动；$battery" +
                "也可以在最近任务里下拉 auto-asmr 的卡片加锁。"
        } else {
            "有的手机会在后台或熄屏一阵后停掉 App。被停掉时，在系统的应用设置里允许 auto-asmr 后台运行；$battery"
        }
    }
}

/**
 * 效果面板里的「后台运行」卡片（背景音、呼吸音、自动掏耳开着时才有）：上次 App 在后台被系统结束时放在最上面（[top] 为真的那一处），
 * 平时放在效果按钮下面，不挡着效果。header 和 footer 各调用一次。
 */
fun LazyListScope.backgroundCardItem(top: Boolean) {
    item { if (Settings.extrasOn && (KeepAlive.lastKill != null) == top) BackgroundCard() }
}

/**
 * 「后台运行」卡片：平时只有一行状态（电池优化放行了没有）和「允许后台运行」（没放行时）；上次在后台被系统结束时红字写出来。
 * 点开后是说明、「应用启动管理」（荣耀 / 华为；别的手机是「应用设置」）、可以展开的后台记录（见 [KeepAlive]）。
 */
@Composable
fun BackgroundCard() {
    val ctx = LocalContext.current
    val k = KeepAlive
    var showLog by rememberSaveable { mutableStateOf(false) }
    FoldSection(
        "后台运行",
        if (k.ignoringBattery) "电池优化已放行" else "后台或熄屏后可能被系统停掉",
        actions = {
            if (!k.ignoringBattery) {
                Button(onClick = { k.requestIgnoreBattery(ctx) }, modifier = Modifier.height(36.dp), contentPadding = PaddingValues(horizontal = 12.dp)) { Text("允许后台运行") }
            }
        },
        always = {
            k.lastKill?.let {
                Text("上次 App 在后台被系统结束：$it", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            }
        },
    ) {
        Text(k.advice(), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 4.dp))
        Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = { k.openLaunchManager(ctx) }, modifier = Modifier.weight(1f)) {
                Text(if (k.strictVendor) "应用启动管理" else "应用设置")
            }
            OutlinedButton(onClick = { showLog = !showLog }, modifier = Modifier.weight(1f)) {
                Text(if (showLog) "收起记录" else "后台记录")
            }
        }
        if (showLog) {
            SelectionContainer {
                Text(
                    k.events.takeLast(60).joinToString("\n").ifEmpty { "（还没有）" },
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    modifier = Modifier.padding(top = 8.dp),
                )
            }
        }
    }
}
