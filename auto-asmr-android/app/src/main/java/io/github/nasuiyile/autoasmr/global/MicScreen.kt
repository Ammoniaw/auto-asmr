package io.github.nasuiyile.autoasmr.global

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.nasuiyile.autoasmr.AppIcons
import io.github.nasuiyile.autoasmr.BuildConfig
import io.github.nasuiyile.autoasmr.EffectPanel
import io.github.nasuiyile.autoasmr.HelpItem
import io.github.nasuiyile.autoasmr.Ic
import io.github.nasuiyile.autoasmr.PageHeader
import io.github.nasuiyile.autoasmr.Section
import androidx.compose.foundation.layout.Arrangement
import io.github.nasuiyile.autoasmr.Chip
import io.github.nasuiyile.autoasmr.FoldSection
import java.util.Locale

/**
 * 主播模式（Shizuku / root）的页面：相当于电脑版的实时（主播）页。服务进程拦截所有 App 的麦克风录音，换成处理后的
 * 声音（直播、语音房、通话、语音消息里对方听到的就是它），可以在耳机里返听。
 * 从上到下：「屏蔽麦克风」的大开关（最显眼的地方，随时够得着）、服务进程（和全局页是同一个）、主播模式的开关和设置、
 * 效果面板（和别的页面同一份参数，左右双人用实时页的那一份）、日志。
 */
@Composable
fun MicScreen(onImport: () -> Unit, onExport: () -> Unit) {
    EffectPanel(
        tele = Controller.mic.tele,
        status = micStatusLine(),
        onImport = onImport,
        onExport = onExport,
        modifier = Modifier.safeDrawingPadding(),
        header = {
            item { PageHeader("主播模式", help = micHelp()) }
            item { BlockCard() }
            item { ServiceCard(forMic = true) { MicSwitch(it) } }
            item { MicOptions() }
        },
        footer = { item { LogCard() } },
        mic = true,
    )
}

/** 从麦克风到对方 App 读到，一共晚多少（毫秒）；还量不到时为空。 */
private fun sendLatency(m: Controller.Mic): Float? {
    if (m.lagBuf < 0f) return null
    return m.lagBuf + m.engine + (if (m.lagCap >= 0f) m.lagCap else 0f) + (if (m.lagPipe >= 0f) m.lagPipe else 0f)
}

/** 主播页的状态一行（效果面板的标题下面）。 */
fun micStatusLine(): String {
    val c = Controller
    val m = c.mic
    return when {
        c.phase == Controller.Phase.STARTING -> "正在启动服务进程…"
        !c.connected -> "服务进程没在运行：先在上面启动"
        c.poll.fatal != null -> "服务进程出错：${c.poll.fatal}"
        !m.running -> "主播模式没开：各 App 录到的是真麦克风"
        m.note.isNotEmpty() -> m.note
        m.block -> "麦克风已屏蔽 · " + if (m.victims.isEmpty()) "没有 App 在录音" else m.victims.joinToString("、") + " 录到的只有底噪"
        m.victims.isEmpty() -> if (m.capturing) "麦克风开着 · 没有 App 在录音" else "待命 · 有 App 开始录音时自动开麦克风"
        else -> "正在送给 " + m.victims.joinToString("、") + (sendLatency(m)?.let { String.format(Locale.ROOT, " · 延迟约 %.0f ms", it) } ?: "")
    }
}

private fun micHelp(): List<HelpItem> = listOf(
    HelpItem(
        "主播模式是什么",
        "相当于电脑版的实时（主播）页：把麦克风的声音做成 KU100 双耳 ASMR 效果，别的 App 录到的不再是真麦克风，而是处理后的声音。" +
            "直播、语音房、语音 / 视频通话、语音消息、录音 App 都算。对所有 App 起效，不用在各个 App 里设置。",
    ),
    HelpItem("需要什么", "需要 Shizuku 或 root（和「全局」页是同一个服务进程）。从这一页启动时只打开主播模式，不会去处理其他 App 播放的声音。"),
    HelpItem(
        "屏蔽麦克风",
        "页面最上面的大开关，通知栏里也有同一个按钮。打开后本 App 不再采集麦克风，所有 App 录到的只有那层很轻的防静音底噪：没有人声、没有背景音，返听也没有声音。" +
            "临时不想让对方听到（咳嗽、和旁边的人说话），或者干脆不想让任何 App 录到麦克风时用。按下之前约 0.1 秒已经在路上的声音还会送完。\n" +
            "主播模式没开时也能单独用：这时服务进程只为屏蔽去拦截，取消屏蔽后各 App 录到的回到真麦克风。服务进程没启动时也能先打开，存着，启动后马上屏蔽。\n" +
            "屏蔽不了的和下面「哪些录不到 / 换不掉」一样：运营商的普通电话、用「低延迟演唱」录音源的 K 歌类 App；屏蔽之前就已经在录音的 App 要看页面上有没有提示「没被换掉」。" +
            "服务进程退出（或手机重启）后屏蔽也就没有了。",
    ),
    HelpItem(
        "对方听到的是不是双耳效果",
        "送出去的是立体声。对方 App 按立体声录、按立体声传（多数直播推流、录音 App）时，听的人戴耳机就是左右来回的双耳效果；" +
            "按单声道录的（多数语音通话、语音房的普通音质）会被系统合成单声道，剩下远近、音色的变化，没有左右。语音房里把音质调成「高音质 / 立体声 / 音乐模式」一类的选项。",
    ),
    HelpItem(
        "返听",
        "在耳机里同时听到自己处理后的声音（跟媒体音量）。没插耳机时不返听：外放会被麦克风再录进去，啸叫。" +
            "返听比说话晚几十毫秒（采集 + 缓冲 + 耳机本身）；蓝牙耳机本身就有 150–300 ms，返听会像回声，建议用有线耳机。",
    ),
    HelpItem(
        "麦克风常开",
        "关着时（默认）只在有 App 录音、或者开着返听时才用麦克风；别的 App 一开始录音，最开头约 0.15 秒是底噪（麦克风启动 + 系统通道里先有一小段底噪）。" +
            "打开后麦克风一直开着，别的 App 一开始录就接得上，开头的底噪缩到 0.1 秒以内；代价是一直占着麦克风、多耗一点电。",
    ),
    HelpItem(
        "防静音底噪",
        "送出去的声音里一直垫着一层很轻的底噪（默认 −60 dB，相当于安静房间）。真的麦克风不会给出纯数字静音，很多 App 把一串全零当成「麦克风被占用」直接结束录音；" +
            "没人说话、刚开始录的时候我们送出去的正好是全零，所以要垫。对方 App 一录音就自己停掉时把它调大一些；嫌有底噪可以调小或关掉。返听里没有它。",
    ),
    HelpItem(
        "延迟",
        "从你说话到对方 App 读到，约 0.1 秒多一点：采集（麦克风到我们手里）+ 引擎 2.4 ms + 缓冲（约 30–40 ms）+ 管道（系统的拦截通道，约 45–60 ms，减不了）。" +
            "页面上那行数字就是这几段。",
    ),
    HelpItem(
        "哪些录不到 / 换不掉",
        "运营商的普通电话不经过 App，换不掉。用「低延迟演唱」录音源的 K 歌类 App 不拦（我们自己在个别手机上要用它采集）。" +
            "蓝牙耳机上的麦克风不会用，用的是手机 / 有线耳机的麦克风。主播模式开着之前就已经在录音的 App，要让它重新开始录音才换得掉。",
    ),
    HelpItem("效果参数", "下面的效果参数和别的页面共用一份配置；「左右双人」是电脑版实时页的那一份（和文件 / 网页的分开记）。背景音（雨声）开着时会和人声一起送出去。"),
    HelpItem("版本", BuildConfig.VERSION_NAME),
)

/** 一行：标题 + 说明 + 右边的开关。[highlight]：总开关那种，带底色（开着时是主色）。 */
@Composable
private fun SwitchRow(title: String, text: String, checked: Boolean, highlight: Boolean = false, enabled: Boolean = true, maxLines: Int = 5, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(top = 6.dp).clip(MaterialTheme.shapes.small)
            .background(
                if (highlight && checked) MaterialTheme.colorScheme.primaryContainer else if (highlight) MaterialTheme.colorScheme.surfaceContainerHighest else Color.Transparent,
            )
            .clickable(enabled = enabled) { onChange(!checked) }
            .padding(horizontal = if (highlight) 12.dp else 0.dp, vertical = if (highlight) 6.dp else 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = 8.dp)) {
            Text(title, style = if (highlight) MaterialTheme.typography.bodyLarge else MaterialTheme.typography.bodyMedium)
            Text(
                text,
                style = MaterialTheme.typography.bodySmall,
                color = if (highlight) Color.Unspecified else MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = maxLines,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Switch(checked = checked, onCheckedChange = onChange, enabled = enabled)
    }
}

/** 连上服务进程之后的总开关：拦截麦克风。收起时下面一行是谁在录音和断流，展开时写全（电平、延迟各段、采集方式）。 */
@Composable
private fun MicSwitch(detail: Boolean) {
    val c = Controller
    val m = c.mic
    val who = if (m.victims.isEmpty()) "没有 App 在录音" else "正在录音：" + m.victims.joinToString("、")
    val text = if (!m.send) {
        if (m.block) "已关闭：取消屏蔽后各 App 录到的是真麦克风" else "已关闭：各 App 录到的是真麦克风"
    } else if (m.block) {
        if (detail) "麦克风屏蔽着：没有在采集，送出去的只有底噪\n$who" else "麦克风屏蔽着 · $who"
    } else if (!detail) {
        who + " · 断流 ${m.underruns}"
    } else {
        buildString {
            append(String.format(Locale.ROOT, "峰值 %.2f → %.2f · 断流 %d", m.inPeak, m.outPeak, m.underruns))
            if (m.drops > 0) append(" · 丢弃 ${m.drops}")
            if (m.victims.isNotEmpty() && m.lagBuf >= 0f) {
                val parts = buildList {
                    if (m.lagCap >= 0f) add(String.format(Locale.ROOT, "采集 %.0f", m.lagCap))
                    add(String.format(Locale.ROOT, "缓冲 %.0f", m.lagBuf))
                    if (m.lagPipe >= 0f) add(String.format(Locale.ROOT, "管道 %.0f", m.lagPipe))
                }
                append("\n延迟：" + parts.joinToString(" + ") + " ms")
            }
            append(if (m.victims.isEmpty()) "\n没有 App 在录音" else "\n正在录音：" + m.victims.joinToString("、"))
            // 服务进程报的是「虚拟录音源 8」「普通录音源」「测试信号」，这里写成看得懂的话
            when {
                m.how.startsWith("虚拟") -> append("\n采集：独立通道（不和别的 App 抢麦克风）")
                m.how.startsWith("普通") -> append("\n采集：普通方式（对方用普通录音时我们会被系统静音）")
                m.how.isNotEmpty() -> append("\n采集：${m.how}")
            }
        }
    }
    SwitchRow("拦截麦克风，送出处理后的声音", text, m.send, highlight = true, maxLines = if (detail) 6 else 2) { c.setMic(it) }
}

/**
 * 「屏蔽麦克风」的大开关，放在页面最上面：打开后所有 App 都录不到麦克风的声音（只有防静音底噪），本 App 也不采集。
 * 真的屏蔽着时整块是红色；服务进程没连上时也能点（存着，连上后生效），这时明说还没生效。
 */
@Composable
private fun BlockCard() {
    val c = Controller
    val m = c.mic
    val scheme = MaterialTheme.colorScheme
    val active = c.connected && m.block
    val checked = if (c.connected) m.block else c.micBlockWanted
    val title = when {
        active -> "麦克风已屏蔽"
        checked -> "屏蔽麦克风（还没生效）"
        else -> "屏蔽麦克风"
    }
    val text = when {
        active && m.note.isNotEmpty() -> m.note
        active && m.victims.isNotEmpty() -> "录到的只有底噪：" + m.victims.joinToString("、")
        active -> "所有 App 都录不到麦克风"
        checked -> "服务进程启动后马上屏蔽"
        else -> "打开后所有 App 都录不到麦克风"
    }
    val bg = if (active) scheme.errorContainer else scheme.surfaceContainerHighest
    val fg = if (active) scheme.onErrorContainer else scheme.onSurface
    Row(
        Modifier.fillMaxWidth().padding(vertical = 4.dp).clip(MaterialTheme.shapes.large).background(bg)
            .clickable(role = Role.Switch) { c.setMicBlock(!checked) }
            .heightIn(min = 56.dp).padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(34.dp).background(if (active) scheme.error else scheme.surfaceContainerLow, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Ic(if (checked) AppIcons.MicOff else AppIcons.Mic, size = 20.dp, tint = if (active) scheme.onError else scheme.onSurfaceVariant)
        }
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            Text(title, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold, color = fg)
            Text(
                text,
                style = MaterialTheme.typography.bodySmall,
                color = if (active) fg else scheme.onSurfaceVariant,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Switch(
            checked = checked,
            onCheckedChange = { c.setMicBlock(it) },
            // 真的屏蔽着才是红的；只是存着、还没生效时用灰色，免得看成已经屏蔽了
            colors = if (active) {
                SwitchDefaults.colors(checkedTrackColor = scheme.error, checkedThumbColor = scheme.onError, checkedBorderColor = scheme.error)
            } else {
                SwitchDefaults.colors(checkedTrackColor = scheme.outline, checkedThumbColor = scheme.surface, checkedBorderColor = scheme.outline)
            },
        )
    }
}

/**
 * 主播模式的设置：返听、麦克风常开、防静音底噪。服务进程没连上时也能改（存着，下次启动时用）。
 * 标题行右边是返听、麦克风常开两个开关按钮，下面一行是底噪的值（返听中再一行返听的状态）；展开后是说明和底噪滑条。
 */
@Composable
private fun MicOptions() {
    val c = Controller
    // 连着时显示服务进程的状态；没连着时显示存着的选择（改了以后重新读）
    var stamp by remember { mutableStateOf(0) }
    val saved = remember(stamp, c.connected) { c.micPrefs() }
    val m = if (c.connected && c.mic.running) c.mic else saved
    val live = c.connected && c.mic.running
    // 返听开着时的状态（没开时是说明，只在展开后显示）
    val monState = when {
        !m.monitor -> null
        !live -> "主播模式开着时生效"
        m.monState == "blocked" -> if (m.block) "麦克风屏蔽着：返听没有声音" else "主播模式开着时生效"
        m.monState == "speaker" -> "没插耳机：外放会啸叫，插上耳机后自动开始返听"
        m.monBuf >= 0f -> String.format(
            Locale.ROOT, "返听中 · 比说话晚约 %.0f ms（采集 %.0f + 缓冲 %.0f + 耳机 %.0f）",
            maxOf(m.lagCap, 0f) + m.engine + m.monBuf + maxOf(m.monDev, 0f), maxOf(m.lagCap, 0f), m.monBuf, maxOf(m.monDev, 0f),
        )
        else -> "返听中"
    }
    val noise = if (m.noise >= 0f) "底噪 关" else String.format(Locale.ROOT, "底噪 %.0f dB", m.noise.coerceIn(-90f, -40f))
    val setMon = { on: Boolean -> c.setMicMonitor(on); stamp++ }
    val setKeep = { on: Boolean -> c.setMicKeep(on); stamp++ }
    // 两个开关的按钮一直在标题行右边；展开后是它们的说明和底噪滑条
    FoldSection(
        "返听和麦克风",
        noise,
        actions = {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(end = 4.dp)) {
                Chip("返听", m.monitor, { setMon(!m.monitor) })
                Chip("麦克风常开", m.keep, { setKeep(!m.keep) })
            }
        },
        always = {
            monState?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 2, overflow = TextOverflow.Ellipsis) }
        },
    ) {
        val note = @Composable { t: String -> Text(t, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 4.dp)) }
        note("返听：在耳机里同时听到自己处理后的声音（没插耳机时不返听，免得啸叫）。")
        note(
            "麦克风常开：" + if (m.keep) "一直开着，别的 App 一开始录音就接得上（开头的底噪不到 0.1 秒）。" else "关着时只在有 App 录音或返听时才用麦克风（开头约 0.15 秒是底噪）。",
        )
        NoiseSlider(m.noise) {
            c.setMicNoise(it)
            stamp++
        }
    }
}

/** 防静音底噪：−90 … −40 dB，拖到最左是关。松手才生效。 */
@Composable
private fun NoiseSlider(db: Float, onSet: (Float) -> Unit) {
    var drag by remember { mutableStateOf<Float?>(null) }
    val shown = drag ?: if (db >= 0f) -91f else db.coerceIn(-90f, -40f)
    Column(Modifier.padding(top = 6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("防静音底噪", style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
            Text(
                if (shown < -90f) "关" else String.format(Locale.ROOT, "%.0f dB", shown),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
        Slider(
            value = shown,
            onValueChange = { drag = Math.round(it).toFloat() },
            onValueChangeFinished = {
                drag?.let { v -> onSet(if (v < -90f) 0f else v) }
                drag = null
            },
            valueRange = -91f..-40f,
            modifier = Modifier.height(32.dp),
        )
    }
}
