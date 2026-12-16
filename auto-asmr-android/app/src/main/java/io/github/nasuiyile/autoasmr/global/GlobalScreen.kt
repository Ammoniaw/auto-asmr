package io.github.nasuiyile.autoasmr.global

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import io.github.nasuiyile.autoasmr.backgroundCardItem
import io.github.nasuiyile.autoasmr.BuildConfig
import io.github.nasuiyile.autoasmr.EffectPanel
import io.github.nasuiyile.autoasmr.AppIcons
import io.github.nasuiyile.autoasmr.Ic
import io.github.nasuiyile.autoasmr.PageHeader
import io.github.nasuiyile.autoasmr.HelpItem
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextOverflow
import io.github.nasuiyile.autoasmr.Section
import io.github.nasuiyile.autoasmr.FoldSection
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.TextButton
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import java.util.Locale

/**
 * 全局模式（Shizuku / root）的页面：一页里放下服务进程（启动、拦截开关、退出）、
 * 效果参数（和网页模式同一个面板）、日志。
 */
@Composable
fun GlobalScreen(onImport: () -> Unit, onExport: () -> Unit) {
    EffectPanel(
        tele = Controller.poll.tele,
        status = globalStatusLine(),
        onImport = onImport,
        onExport = onExport,
        modifier = Modifier.safeDrawingPadding(),
        header = {
            item { PageHeader("全局模式", help = globalHelp()) }
            item { ServiceCard { InterceptRow(it) } }
            // 雨声、呼吸音、自动掏耳开着时：后台或熄屏后被系统停掉怎么办（荣耀、华为这类手机要放行），后台记录。
            // 上次在后台被系统结束时放在这里，平时放在效果按钮下面
            backgroundCardItem(top = true)
        },
        footer = {
            backgroundCardItem(top = false)
            item { LogCard() }
        },
    )
}

/** 全局模式的状态一行（效果面板的标题下面）。 */
fun globalStatusLine(): String {
    val c = Controller
    val tele = c.poll.tele
    return when {
        c.phase == Controller.Phase.STARTING -> "正在启动服务进程…"
        !c.connected -> "服务进程没在运行：先在上面启动"
        c.poll.fatal != null -> "服务进程出错：${c.poll.fatal}"
        !c.poll.running -> when {
            c.poll.rain -> "已暂停拦截 · ${io.github.nasuiyile.autoasmr.Settings.bgName}照常播放"
            c.poll.rainPaused && io.github.nasuiyile.autoasmr.Settings.extrasOn -> "已暂停拦截 · ${io.github.nasuiyile.autoasmr.Settings.bgName}已暂停（在通知栏里继续）"
            else -> "已暂停拦截"
        }
        tele.isEmpty() || tele[0] <= 0f -> if (c.poll.rain) "${io.github.nasuiyile.autoasmr.Settings.bgName} · 其他 App 没在出声" else "其他 App 没在出声"
        else -> String.format(
            Locale.ROOT, "正在处理其他 App 的声音 · 延迟约 %.0f ms · 占用 %.1f%%%s",
            tele[6], tele[5], if (tele[10] > 0f) " · 引擎出错，暂时没加效果" else "",
        )
    }
}

/** 延迟各段（另起一行）：截取 + 缓冲 + 设备；其他 App 没在出声、还没量到时为空。 */
private fun latencyParts(p: Controller.Poll): String {
    if (p.tele.isEmpty() || p.tele[0] <= 0f || p.lagBuf < 0f) return ""
    val parts = buildList {
        if (p.lagIn >= 0f) add(String.format(Locale.ROOT, "截取 %.0f", p.lagIn))
        add(String.format(Locale.ROOT, "缓冲 %.0f", p.lagBuf))
        if (p.lagDev >= 0f) add(String.format(Locale.ROOT, "设备 %.0f", p.lagDev))
    }
    return "\n延迟：" + parts.joinToString(" + ") + " ms"
}

/** 全局页的说明：都收在标题右边的「?」里，页面上只留控件和状态。 */
private fun globalHelp(): List<HelpItem> = listOf(
    HelpItem("全局模式是什么", "把其他 App 播放的声音截下来，做成 KU100 双耳 ASMR 效果再放出来。戴耳机听。"),
    HelpItem("需要什么", "需要 Shizuku 或 root。都没有的话，用「网页」页在内嵌浏览器里听网页里的声音。"),
    HelpItem(
        "Shizuku 和 root 启动的区别",
        "Shizuku 启动的服务进程是常驻的：App 被系统清掉后声音照常处理，重新打开 App 会自动连回去；" +
            "把 auto-asmr 从最近任务里划掉时，它也停下退出。\n" +
            "root 启动的服务进程跟着 App 走：App 被杀时它也退出。想让它常驻，用 Shizuku（Shizuku 本身也可以用 root 启动）。",
    ),
    HelpItem("拦截其他 App 的声音", "打开时，各 App 的原声不再直接进耳机，听到的是处理后的声音。关掉（暂停）时各 App 的声音照常直接放出，服务进程还在。"),
    HelpItem("拦截时的那行数字", "峰值 a → b：截到的声音（a）和放出去的声音（b）有多响，1 = 满幅。断流：输出没来得及送声音的次数，一直涨说明手机忙不过来。"),
    HelpItem(
        "延迟的三段",
        "截取：声音从 App 放出到被截下来（系统的拦截通道本身，约 60–90 ms）。\n" +
            "缓冲：处理好的声音在放出去之前排队的量，自动调到刚好不断流（约 15–50 ms）；卡顿后会多一阵，十几秒内追回来。\n" +
            "设备：耳机 / 扬声器本身的延迟，不开拦截时也有。有线耳机几十毫秒，蓝牙耳机常有 150–300 ms。\n" +
            "延迟主要在「设备」上时，换有线耳机或低延迟的蓝牙耳机才降得下来。",
    ),
    HelpItem(
        "单独截下 / 截不到",
        "有的 App（语音房、通话类 App 常见）给自己的声音指定了输出设备，系统就不按拦截规则走，原声会直接进耳机。" +
            "发现这种情况时，服务进程单独录一份这个 App 的声音来处理，录到后把它的原声静音；这时拦截开关下面会显示「单独截下：包名」。\n" +
            "这样也录不到的（App 禁止被录、极少数低延迟直通的声音）不静音，照常放原声，开关下面显示「截不到：包名（原因）」，日志里有详细说明。\n" +
            "同一类声音（通话、媒体各算一类）里有别的声音正在处理时不单独截：这时单独截会让系统不停地重建播放流，两边的声音都一卡一卡的。\n" +
            "某个 App 没有效果时，看看日志：截到了的会有「截到 … 的声音」，不在拦截范围的用途（铃声、通知等）也会写出来。",
    ),
    HelpItem("效果参数", "下面的效果参数和「网页」页共用一份配置；输出增益只调主音频，不影响背景音、自动呼吸音、自动掏耳和文件转换。"),
    HelpItem("版本", BuildConfig.VERSION_NAME),
)

/** 状态小圆点 + 文字。 */
@Composable
private fun StatusDot(color: Color, text: String, modifier: Modifier = Modifier) {
    Row(verticalAlignment = Alignment.CenterVertically, modifier = modifier) {
        androidx.compose.foundation.layout.Box(Modifier.size(8.dp).background(color, CircleShape))
        Text(text, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(start = 6.dp))
    }
}

@Composable
private fun SmallNote(text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier,
    )
}

/**
 * 服务进程的卡片（全局页、主播页共用，是同一个服务进程）：平时只有一行状态和要用的控件（没运行时是启动按钮，连上之后是各页自己的
 * 总开关 [connected]，参数是展开着没有：收起时总开关下面只写一行要紧的，展开时写全）；点标题展开后是 Shizuku 状态、
 * 服务进程的版本和身份。「退出服务」在标题行右边。[forMic]：从主播页启动（连上后打开主播模式，见 [Controller.startShizuku]）。
 */
@Composable
internal fun ServiceCard(forMic: Boolean = false, connected: @Composable (detail: Boolean) -> Unit) {
    val c = Controller
    val p = c.poll
    val ok = Color(0xFF3FA66B)
    val warn = Color(0xFFE0A030)
    val off = MaterialTheme.colorScheme.outline
    val (dot, summary) = when (c.phase) {
        Controller.Phase.IDLE -> off to (if (c.shizukuUp) "没在运行 · Shizuku 可用" else "没在运行 · Shizuku：${c.shizuku}")
        Controller.Phase.STARTING -> warn to "正在启动（${c.how?.label}）…"
        Controller.Phase.CONNECTED -> ok to "已连上（${c.how?.label}）"
    }
    FoldSection(
        "服务进程",
        summary,
        dot = dot,
        actions = {
            if (c.phase == Controller.Phase.CONNECTED) {
                TextButton(onClick = { c.exit() }, modifier = Modifier.height(32.dp), contentPadding = PaddingValues(horizontal = 8.dp)) { Text("退出服务") }
            }
        },
        always = { open ->
            p.fatal?.let {
                Text(
                    "出错：$it",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onErrorContainer,
                    modifier = Modifier.fillMaxWidth().padding(top = 2.dp)
                        .background(MaterialTheme.colorScheme.errorContainer, MaterialTheme.shapes.small).padding(8.dp),
                )
            }
            when (c.phase) {
                Controller.Phase.IDLE -> Row(Modifier.fillMaxWidth().padding(top = 2.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = { c.startShizuku(forMic) }, modifier = Modifier.weight(1f)) { Text("用 Shizuku 启动") }
                    OutlinedButton(onClick = { c.startRoot(forMic) }, modifier = Modifier.weight(1f)) { Text("用 root 启动") }
                }
                Controller.Phase.STARTING -> LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 6.dp))
                Controller.Phase.CONNECTED -> connected(open)
            }
        },
    ) {
        if (c.connected) {
            StatusDot(if (c.shizukuUp) ok else off, "Shizuku：${c.shizuku}", Modifier.padding(top = 6.dp))
            c.hello?.let { SmallNote(it, Modifier.padding(top = 2.dp)) }
        } else {
            SmallNote("需要 Shizuku 或 root。两种启动方式的区别见右上角的「?」", Modifier.padding(top = 6.dp))
        }
    }
}

/** 全局页连上服务进程之后的开关：拦截其他 App 的声音（暂停 / 继续）。收起时下面一行是电平和断流，展开时再加延迟各段。 */
@Composable
private fun InterceptRow(detail: Boolean) {
    val c = Controller
    val p = c.poll
    Row(
        Modifier.fillMaxWidth().padding(top = 2.dp).clip(MaterialTheme.shapes.small)
            .background(if (p.running) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHighest)
            .clickable { c.setIntercept(!p.running) }.padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = 8.dp)) {
            Text("拦截其他 App 的声音", style = MaterialTheme.typography.bodyLarge)
            Text(
                if (p.running) {
                    String.format(Locale.ROOT, "峰值 %.2f → %.2f · 断流 %d", p.inPeak, p.outPeak, p.underruns) +
                        (if (detail) latencyParts(p) else "") + (if (p.bypass.isNotEmpty()) "\n${p.bypass}" else "")
                } else {
                    "已暂停：各 App 的声音照常直接放出"
                },
                style = MaterialTheme.typography.bodySmall,
                maxLines = if (detail) 6 else 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Switch(checked = p.running, onCheckedChange = { c.setIntercept(it) })
    }
}

@Composable
internal fun LogCard() {
    var open by rememberSaveable { mutableStateOf(false) }
    val turn by animateFloatAsState(if (open) 180f else 0f, label = "chevron")
    Card(
        Modifier.fillMaxWidth().padding(vertical = 4.dp),
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
    ) {
        Row(
            Modifier.fillMaxWidth().clickable { open = !open }.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("日志", style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
            Ic(AppIcons.ExpandMore, Modifier.rotate(turn), size = 24.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (open) {
            SelectionContainer {
                Text(
                    Controller.logs.takeLast(60).joinToString("\n").ifEmpty { "（还没有）" },
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 14.dp),
                )
            }
        }
    }
}
