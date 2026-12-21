package io.github.nasuiyile.autoasmr

import android.view.Gravity
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import org.json.JSONObject
import java.util.Locale

/**
 * 效果面板：按参数表（和电脑版界面同样的分组、标签、范围、说明）生成。网页模式（底部抽屉）、全局模式、主播模式、文件转换页共用。
 * 从上到下：[header]（各页面自己的卡片）、效果状态和风格（右上角是恢复默认、导入 / 导出配置）、并排的降噪 / 输出增益、
 * 效果按钮（第一格是声源位置：位置图和手动摆位；后面参数表的每一组一个按钮；都是点开弹窗调）、
 * [footer]（全局模式、主播模式的日志）。[status] 是标题下面那一行状态。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun EffectPanel(
    tele: FloatArray,
    status: String,
    onImport: () -> Unit,
    onExport: () -> Unit,
    modifier: Modifier = Modifier,
    header: LazyListScope.() -> Unit = {},
    footer: LazyListScope.() -> Unit = {},
    /** 换掉位置图（文件转换页的多音频合成 / 左右双人：几个声音的位置图）。 */
    map: (@Composable () -> Unit)? = null,
    /** 主播页：「左右双人」用实时页的那一份延迟（`rt_duo_ms`，同电脑版实时页），说明换成麦克风的。 */
    mic: Boolean = false,
    /** 网页模式：标题旁边放效果开关（[Settings.webDry]）。别的页面有自己的开关（拦截、主播），文件转换页的试听总是带效果。 */
    showDry: Boolean = false,
) {
    val spec = Settings.spec
    val p = Settings.params
    val groups = remember(spec, mic) {
        val all = if (spec != null) SpecUi.items(spec.optJSONArray("groups")) else emptyList()
        if (mic) all.map { if (it.optString("id") == "duo") micDuoGroup(it) else it } else all
    }
    // 输出增益从「输出」组里拿出来，和降噪并排放在位置图下面（同电脑版左下角）
    val outGain = groups.firstNotNullOfOrNull { g -> SpecUi.items(g.optJSONArray("items")).firstOrNull { it.optString("key") == OUT_GAIN } }
    val manual = p.optString("mode") == "Manual"
    // 点开的那一组（弹窗）
    var openGroup by rememberSaveable { mutableStateOf<String?>(null) }
    LazyColumn(modifier.fillMaxWidth().padding(horizontal = 12.dp)) {
        header()
        if (!Settings.ready || spec == null) {
            item { Text("正在加载 KU100 数据…", Modifier.padding(24.dp)) }
            footer()
            return@LazyColumn
        }
        item { StyleCard(spec, p, status, onImport, onExport, showDry) }
        item {
            // 降噪和输出增益并排：都是随手要调的（同电脑版左下角）。输出增益只管实时和试听的主音频（说明里写着），所以不放在「输出」组里
            Section {
                Row(horizontalArrangement = Arrangement.spacedBy(14.dp), modifier = Modifier.padding(bottom = 2.dp)) {
                    spec.optJSONObject("denoise")?.let { SliderItem(it, p, true, Modifier.weight(1f)) }
                    outGain?.let { SliderItem(it, p, true, Modifier.weight(1f)) }
                }
            }
        }
        item {
            GroupGrid(groups, p, position = { mod ->
                // 声源位置也是一格：开着手动摆位时填色，第二行是此刻的位置
                Tile("声源位置", positionSummary(p, tele, manual), on = manual, enabled = true, modifier = mod) { openGroup = POSITION }
            }) { openGroup = it }
        }
        footer()
        item { ProjectLinks(Modifier.padding(top = 2.dp)) }
        item { Spacer(Modifier.height(16.dp)) }
    }
    if (openGroup == POSITION && spec != null) {
        PositionDialog(spec, p, tele, manual, map) { openGroup = null }
    }
    groups.firstOrNull { it.optString("id") == openGroup }?.let { g -> GroupDialog(g, p, tele) { openGroup = null } }
}

/**
 * 效果状态和风格放在一张卡片里：标题行右边是「恢复默认」和菜单（导入 / 导出配置），下面一行是风格按钮。
 * 网页模式（[showDry]）在标题左边放效果开关（[Settings.webDry]），关掉时卡片变灰；全局模式、主播模式拦截着就加效果。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StyleCard(spec: JSONObject, p: JSONObject, status: String, onImport: () -> Unit, onExport: () -> Unit, showDry: Boolean) {
    // 网页模式关掉了效果：卡片换成不显眼的颜色，一眼看出没在加效果
    val off = showDry && Settings.webDry
    val styles = SpecUi.items(spec.optJSONArray("styles"))
    val reset = styles.firstOrNull { it.optString("action") == "reset" }
    var menu by remember { mutableStateOf(false) }
    Card(
        Modifier.fillMaxWidth().padding(vertical = 4.dp),
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = if (off) MaterialTheme.colorScheme.surfaceContainerHigh else MaterialTheme.colorScheme.primaryContainer),
    ) {
        Column(Modifier.fillMaxWidth().padding(start = 14.dp, end = 4.dp, top = 4.dp, bottom = 10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (showDry) {
                    Switch(checked = !off, onCheckedChange = { Settings.setDry(!it) }, enabled = Settings.ready, modifier = Modifier.padding(end = 10.dp))
                }
                Column(Modifier.weight(1f).padding(top = 4.dp)) {
                    Text(if (off) "原声（不加效果）" else "ASMR 效果", style = MaterialTheme.typography.titleSmall)
                    Text(status, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.alpha(0.8f))
                }
                if (reset != null) {
                    TextButton(onClick = { Settings.action("reset") }, modifier = Modifier.height(36.dp), contentPadding = PaddingValues(horizontal = 8.dp)) {
                        Text(reset.optString("label"))
                    }
                }
                Box {
                    IconButton(onClick = { menu = true }, modifier = Modifier.size(40.dp)) { Ic(AppIcons.More, size = 22.dp) }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        val sub: @Composable (String, String) -> Unit = { t, s ->
                            Column {
                                Text(t)
                                Text(s, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                        DropdownMenuItem(text = { sub("导入配置", "电脑版导出的 .ron 也行") }, leadingIcon = { Ic(AppIcons.Folder) }, onClick = { menu = false; onImport() })
                        DropdownMenuItem(text = { sub("导出配置", "电脑版也能导入，独有的设置原样保留") }, leadingIcon = { Ic(AppIcons.Save) }, onClick = { menu = false; onExport() })
                    }
                }
            }
            // 选中的风格（参数和它一致）标出来；手动调过风格管的参数后都不标
            val active = p.optString("active_style")
            FlowRow(Modifier.padding(end = 10.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (s in styles) {
                    val action = s.optString("action")
                    if (action == "reset") continue
                    Chip(s.optString("label"), selected = action == active, onClick = { Settings.action(action) })
                }
            }
        }
    }
}

/**
 * 选项按钮（风格、方式、音色……）：比 Material 的 FilterChip 窄，选中的那个实心填色，一行放得下更多。
 * 点按区域仍是 48 dp 高。
 */
@Composable
fun Chip(label: String, selected: Boolean, onClick: () -> Unit, enabled: Boolean = true) {
    val c = MaterialTheme.colorScheme
    Surface(
        selected = selected,
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(8.dp),
        color = if (selected) c.primary else Color.Transparent,
        contentColor = if (selected) c.onPrimary else LocalContentColor.current,
        border = if (selected) null else BorderStroke(1.dp, c.outline.copy(alpha = 0.6f)),
        modifier = Modifier.alpha(if (enabled) 1f else 0.45f),
    ) {
        Text(label, style = MaterialTheme.typography.labelLarge, maxLines = 1, modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp))
    }
}

/** 效果按钮的顺序：先是声源怎么动、贴耳的音色，再是附加的声音，最后是其它（参数表里新加的组排在最后）。 */
private val GROUP_ORDER = listOf("motion", "sway", "updown", "closeness", "inear", "presence", "bg", "blow", "pick", "duo", "music", "voice", "output")

/** 按钮上第二行写哪个参数（按顺序取第一个显示着的）；没写的组取第一个参数。 */
private val SUMMARY_KEYS = mapOf("presence" to listOf("room"), "output" to listOf("target_lufs", "ceiling_db"))

/** 参数表的每一组一个按钮，三列：按钮上是组名和当前最要紧的一个值；能关的组开着时填色。点开是 [GroupDialog]。 */
@Composable
private fun GroupGrid(groups: List<JSONObject>, p: JSONObject, position: @Composable (Modifier) -> Unit, onOpen: (String) -> Unit) {
    val ordered = remember(groups) {
        groups.sortedBy { g -> GROUP_ORDER.indexOf(g.optString("id")).let { if (it < 0) GROUP_ORDER.size else it } }
    }
    // 第一格是声源位置，后面是参数表的各组
    val tiles: List<@Composable (Modifier) -> Unit> = listOf(position) + ordered.map { g -> { m: Modifier -> GroupTile(g, p, m) { onOpen(g.optString("id")) } } }
    Section("效果参数") {
        for (row in tiles.chunked(3)) {
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (t in row) t(Modifier.weight(1f))
                repeat(3 - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

/** 弹窗的编号里代表「声源位置」的那个（参数表的组用组名）。 */
private const val POSITION = "#position"

/** 声源位置那一格的第二行：在放时是此刻的方位和离头距离，手动摆位时是摆好的方位。 */
private fun positionSummary(p: JSONObject, tele: FloatArray, manual: Boolean): String = when {
    manual -> String.format(Locale.ROOT, "手动 · 方位 %.0f°", if (tele.isNotEmpty() && tele[0] > 0f) tele[1] else p.optDouble("manual_az", 270.0).toFloat())
    tele.isNotEmpty() && tele[0] > 0f -> String.format(Locale.ROOT, "方位 %.0f° · %.1f cm", tele[1], (tele[3] - Radar.HEAD_A) * 100f)
    else -> "看位置图"
}

/**
 * 声源位置的弹窗：手动摆位开关（点「手动摆位 ⓘ」展开说明）和位置图（[map] 换成文件转换页的合成位置图）。
 * 内容不长，不滚动，手动摆位时在图上拖动不会和滚动抢。
 */
@Composable
private fun PositionDialog(spec: JSONObject, p: JSONObject, tele: FloatArray, manual: Boolean, map: (@Composable () -> Unit)?, onClose: () -> Unit) {
    val m = spec.optJSONObject("manual")
    // 标签是「手动摆位：说明」：冒号前面是开关的名字，后面和详细说明收进点一下展开的说明里
    val label = m?.optString("label") ?: "手动摆位"
    var tip by remember { mutableStateOf(false) }
    val toggleManual = { on: Boolean ->
        val pose = if (tele.isNotEmpty() && tele[0] > 0f) floatArrayOf(tele[1], tele[2], tele[3]) else null
        Settings.setManual(on, pose)
    }
    SheetDialog("声源位置", onClose, scroll = false) {
        Row(
            Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable { toggleManual(!manual) }.padding(vertical = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(Modifier.weight(1f).clip(MaterialTheme.shapes.small).clickable { tip = !tip }.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(label.substringBefore("："), style = MaterialTheme.typography.bodyLarge)
                Ic(AppIcons.Info, Modifier.padding(start = 4.dp), size = 15.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Switch(checked = manual, onCheckedChange = { toggleManual(it) })
        }
        if (tip) TipText(listOf(label.substringAfter("：", ""), m?.optString("tip").orEmpty()).filter { it.isNotEmpty() }.joinToString("。"))
        Box(Modifier.fillMaxWidth().padding(top = 4.dp), contentAlignment = Alignment.Center) { if (map != null) map() else PositionMap(p, tele, manual) }
    }
}

@Composable
private fun GroupTile(g: JSONObject, p: JSONObject, modifier: Modifier, onClick: () -> Unit) {
    val onIf = g.optJSONObject("open_if")
    // 能关的组（背景音、呼吸音、入耳、左右双人……）：开着时填色、右上角一个点
    val on = onIf != null && SpecUi.cond(onIf, p)
    val enabled = SpecUi.cond(g.optJSONObject("enable_if"), p)
    Tile(SpecUi.str(g, "title").substringBefore("（"), groupSummary(g, p, enabled), on, enabled, modifier, onClick)
}

/** 效果按钮：第一行名字，第二行摘要；[on] 时填色、右上角一个点，不起作用时变淡。 */
@Composable
private fun Tile(title: String, summary: String, on: Boolean, enabled: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val c = MaterialTheme.colorScheme
    Surface(
        onClick = onClick,
        modifier = modifier.alpha(if (enabled) 1f else 0.55f),
        shape = MaterialTheme.shapes.small,
        color = if (on) c.primaryContainer else c.surfaceContainerHighest,
        contentColor = if (on) c.onPrimaryContainer else c.onSurface,
    ) {
        Column(Modifier.padding(horizontal = 10.dp, vertical = 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(title, style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                if (on) Box(Modifier.padding(start = 4.dp).size(7.dp).clip(CircleShape).background(c.primary))
            }
            Text(summary, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis, color = LocalContentColor.current.copy(alpha = 0.72f))
        }
    }
}

/** 按钮上的第二行：关着写「关」，背景音这类写音色 / 工具和比人声低多少，其余写一个参数的当前值。 */
private fun groupSummary(g: JSONObject, p: JSONObject, enabled: Boolean): String {
    val onIf = g.optJSONObject("open_if")
    if (onIf != null && !SpecUi.cond(onIf, p)) return "关"
    if (!enabled) return if (g.optJSONObject("enable_if")?.optString("key") == "mode") "手动摆位时不用" else "不起作用"
    val items = SpecUi.items(g.optJSONArray("items")).filter {
        it.optString("type") != "note" && it.optString("key") != OUT_GAIN && SpecUi.cond(it.optJSONObject("show_if"), p)
    }
    SpecUi.levelBelow(g, p)?.let { db ->
        val choice = items.firstOrNull { it.optString("type") == "choice" }?.let { itemSummary(it, p, g) }
        return listOfNotNull(choice, String.format(Locale.ROOT, "低 %.0f dB", db)).joinToString(" · ")
    }
    val it = SUMMARY_KEYS[g.optString("id")]?.firstNotNullOfOrNull { k -> items.firstOrNull { it.optString("key") == k } } ?: items.firstOrNull() ?: return ""
    return itemSummary(it, p, g)
}

private fun itemSummary(it: JSONObject, p: JSONObject, g: JSONObject): String {
    val key = it.optString("key")
    val label = it.optString("label").substringBefore("（")
    return when (it.optString("type")) {
        "choice" -> {
            val cur = p.opt(key)?.toString()
            SpecUi.items(it.optJSONArray("options")).firstOrNull { o -> o.opt("value")?.toString() == cur }?.optString("label") ?: cur.orEmpty()
        }
        "check" -> label + if (p.optBoolean(key)) " 开" else " 关"
        "int" -> "$label ${p.optLong(key)}"
        else -> {
            val v = SpecUi.format(it, p.optDouble(key, it.optDouble("min")))
            // 参数名和组名一样时（左右双人）、加上参数名按钮上放不下时（目标响度 −16 LUFS）只写值
            if (label == SpecUi.str(g, "title").substringBefore("（") || textWidth("$label $v") > 16) v else "$label $v"
        }
    }
}

/** 大致的显示宽度：汉字算 2，其余算 1。 */
private fun textWidth(s: String): Int = s.sumOf { c -> if (c.code >= 0x2E80) 2 else 1 }

/** 一组参数的弹窗：最上面是组名（背景音这类带上比人声低多少），下面是这一组的预设按钮和参数。 */
@Composable
private fun GroupDialog(g: JSONObject, p: JSONObject, tele: FloatArray, onClose: () -> Unit) {
    SheetDialog(SpecUi.groupTitle(g, p), onClose) { GroupBody(g, p, tele) }
}

/**
 * 效果面板的弹窗：贴在屏幕下方（拇指够得着），背景只稍微压暗，最高占屏幕的 80%；标题行右边是关闭。
 * [scroll] 时内容太长在弹窗里滚动。
 */
@Composable
private fun SheetDialog(title: String, onClose: () -> Unit, scroll: Boolean = true, content: @Composable ColumnScope.() -> Unit) {
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val view = LocalView.current
        SideEffect {
            (view.parent as? DialogWindowProvider)?.window?.let { w ->
                w.setGravity(Gravity.BOTTOM)
                w.setDimAmount(0.3f)
            }
        }
        val maxH = (LocalConfiguration.current.screenHeightDp * 0.8f).dp
        Surface(
            Modifier.fillMaxWidth().padding(8.dp).heightIn(max = maxH),
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            shadowElevation = 8.dp,
        ) {
            Column {
                Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 4.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                    IconButton(onClick = onClose) { Ic(AppIcons.Close, size = 22.dp) }
                }
                Column(
                    (if (scroll) Modifier.verticalScroll(rememberScrollState()) else Modifier).padding(start = 18.dp, end = 18.dp, bottom = 16.dp),
                    content = content,
                )
            }
        }
    }
}

/**
 * 主播页的「左右双人」：和参数表里的那一组一样，只是延迟读写 `rt_duo_ms`（电脑版实时页的那一份，和文件 / 网页的分开记），
 * 说明换成麦克风的（文字同电脑版实时页）。
 */
private fun micDuoGroup(g: JSONObject): JSONObject {
    val o = JSONObject(g.toString().replace("\"duo_ms\"", "\"rt_duo_ms\""))
    val items = o.optJSONArray("items") ?: return o
    for (i in 0 until items.length()) {
        val it = items.optJSONObject(i) ?: continue
        when {
            it.optString("key") == "rt_duo_ms" && it.optString("type") == "slider" -> it.put(
                "tip",
                "把你的声音当成两个人：同一个麦克风的声音一个在左耳、一个在右耳（各自忽远忽近），第 2 个整体晚这么多毫秒，听得出是两个人一前一后地说。" +
                    "30 ms 以下两边容易融成一个声音，50–120 ms 像两个人，150 ms 以上像回声。只有第 2 个声音晚，第 1 个和平时一样及时。" +
                    "打开时排布默认是「一起移动」。和电脑版「实时（主播）」页的左右双人是同一个设置（文件 / 网页的左右双人另外记）。0 = 关闭",
            )
            it.optString("key") == "mix_balance" -> it.put(
                "tip",
                "让两个声音每一段时间听起来都差不多一样响（各自忽远忽近时，常常一个退开了另一个正贴着耳朵）。按两个声音此刻听起来多响往平均拉，" +
                    "最多 ±15 dB，0.25 秒平滑；停顿里不往上拉。响度边听边算。100% = 一样响，50% = 差距减半，0 = 关闭",
            )
        }
    }
    return o
}

/** 输出增益的参数名：效果面板里放在降噪下面，不在「输出」组里重复。 */
private const val OUT_GAIN = "out_gain_db"

/** 项目的 GitHub 和研发人的 B 站主页（同电脑版右下角），一行两个按钮：GitHub 用系统浏览器打开，B 站优先唤起 B 站 App（见 [AppLinks]）。 */
@Composable
fun ProjectLinks(modifier: Modifier = Modifier) {
    val ctx = LocalContext.current
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
        LinkButton(AppIcons.Star, "GitHub 给个star") { AppLinks.start(ctx, AppLinks.GITHUB_URL) }
        LinkButton(AppIcons.Play, "B站 随意Official") { AppLinks.openBilibili(ctx) }
    }
}

@Composable
private fun LinkButton(icon: androidx.compose.ui.graphics.vector.ImageVector, text: String, onClick: () -> Unit) {
    TextButton(onClick = onClick, contentPadding = PaddingValues(horizontal = 10.dp)) {
        Ic(icon, size = 16.dp)
        Spacer(Modifier.width(4.dp))
        Text(text)
    }
}

fun statusLine(tele: FloatArray, audibleTitle: String?, rain: Boolean = false, bgName: String = "雨声"): String {
    if (tele.isEmpty() || tele[0] <= 0f) return if (audibleTitle != null) "等待声音：$audibleTitle" else if (rain) "$bgName · 没有正在出声的网页" else "没有正在出声的网页"
    val rate = if (tele[8] >= 44000f && tele[8] < 45000f) "44.1 kHz" else String.format(Locale.ROOT, "%.0f kHz", tele[8] / 1000f)
    val err = if (tele[10] > 0f) " · 引擎出错，暂时没加效果" else ""
    return String.format(Locale.ROOT, "正在处理%s · %s · 延迟 %.1f ms · 占用 %.1f%%%s", audibleTitle?.let { "：$it" } ?: "", rate, tele[6], tele[5], err)
}

/** 一组的内容（弹窗里）：预设按钮、各参数。这一组不起作用时（手动摆位时的忽远忽近、上下）写明原因、参数变灰。 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun GroupBody(g: JSONObject, p: JSONObject, tele: FloatArray) {
    val enabled = SpecUi.cond(g.optJSONObject("enable_if"), p)
    if (!enabled) {
        Text(
            if (g.optJSONObject("enable_if")?.optString("key") == "mode") "手动摆位打开时，这一组不起作用" else "现在这一组不起作用",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.error,
            modifier = Modifier.padding(bottom = 2.dp),
        )
    }
    val actions = SpecUi.items(g.optJSONArray("actions")).filter { SpecUi.cond(it.optJSONObject("show_if"), p) }
    if (actions.isNotEmpty()) {
        Text("预设", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 2.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for (a in actions) {
                val action = a.optString("action")
                val pad = PaddingValues(horizontal = 14.dp)
                // 「关」用描边按钮，和预设分开
                if (action.endsWith("_off")) {
                    OutlinedButton(onClick = { Settings.action(action) }, contentPadding = pad) { Text(a.optString("label")) }
                } else {
                    FilledTonalButton(onClick = { Settings.action(action) }, contentPadding = pad) { Text(a.optString("label")) }
                }
            }
        }
        HorizontalDivider(Modifier.padding(top = 6.dp, bottom = 2.dp))
    }
    Column(Modifier.alpha(if (enabled) 1f else 0.45f)) {
        for (it in SpecUi.items(g.optJSONArray("items"))) {
            if (!SpecUi.cond(it.optJSONObject("show_if"), p) || it.optString("key") == OUT_GAIN) continue
            val en = enabled && SpecUi.cond(it.optJSONObject("enable_if"), p)
            when (it.optString("type")) {
                "slider" -> SliderItem(it, p, en)
                "check" -> CheckItem(it, p, en)
                "choice" -> ChoiceItem(it, p, en, tele)
                "int" -> IntItem(it, p, en)
                "note" -> Text(
                    it.optString("text"),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(vertical = 4.dp),
                )
            }
        }
    }
}

/** 标签（点一下展开说明）。 */
@Composable
private fun Label(item: JSONObject, value: String?, modifier: Modifier = Modifier) {
    var tip by remember { mutableStateOf(false) }
    val t = item.optString("tip")
    Column(modifier) {
        Row(Modifier.fillMaxWidth().clickable(enabled = t.isNotEmpty()) { tip = !tip }, verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f).padding(end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(item.optString("label"), style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f, fill = false))
                if (t.isNotEmpty()) Ic(AppIcons.Info, Modifier.padding(start = 4.dp), size = 15.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (value != null) Text(value, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
        }
        if (tip && t.isNotEmpty()) TipText(t)
    }
}

@Composable
fun SliderItem(item: JSONObject, p: JSONObject, enabled: Boolean, modifier: Modifier = Modifier) {
    val key = item.optString("key")
    val stored = p.optDouble(key, item.optDouble("min"))
    var drag by remember(key) { mutableStateOf<Float?>(null) }
    val pos = drag ?: SpecUi.toPos(item, stored)
    val shown = if (drag != null) SpecUi.fromPos(item, drag!!) else stored
    Column(modifier.padding(top = 6.dp)) {
        Label(item, SpecUi.format(item, shown))
        Slider(
            value = pos,
            onValueChange = { t ->
                drag = t
                Settings.setNumber(key, SpecUi.fromPos(item, t))
            },
            onValueChangeFinished = { drag = null },
            enabled = enabled,
            modifier = Modifier.height(32.dp),
        )
    }
}

@Composable
private fun CheckItem(item: JSONObject, p: JSONObject, enabled: Boolean) {
    val key = item.optString("key")
    val on = p.optBoolean(key)
    Row(Modifier.fillMaxWidth().padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Label(item, null, Modifier.weight(1f).padding(end = 12.dp))
        Switch(checked = on, onCheckedChange = { Settings.setBool(key, it) }, enabled = enabled)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChoiceItem(item: JSONObject, p: JSONObject, enabled: Boolean, tele: FloatArray) {
    val key = item.optString("key")
    val cur = p.opt(key)?.toString()
    val opts = SpecUi.items(item.optJSONArray("options"))
    val choose = { o: JSONObject ->
        val v = o.opt("value")
        if (key == "mode" && (v == "Manual") != (cur == "Manual")) {
            // 进出手动和位置图下面的勾选框是同一套逻辑（同电脑版）
            val pose = if (tele.isNotEmpty() && tele[0] > 0f) floatArrayOf(tele[1], tele[2], tele[3]) else null
            if (v == "Manual") Settings.setManual(true, pose) else Settings.set(key, SpecUi.jsonLiteral(v))
        } else {
            Settings.set(key, SpecUi.jsonLiteral(v))
        }
    }
    Column(Modifier.padding(top = 6.dp)) {
        if (item.optString("style") == "menu") {
            var open by remember { mutableStateOf(false) }
            val label = opts.firstOrNull { it.opt("value")?.toString() == cur }?.optString("label") ?: cur.orEmpty()
            Label(item, null)
            Box {
                OutlinedButton(onClick = { open = true }, enabled = enabled) {
                    Text(label)
                    Ic(AppIcons.ExpandMore, Modifier.padding(start = 4.dp), size = 18.dp)
                }
                DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                    for (o in opts) DropdownMenuItem(text = { Text(o.optString("label")) }, onClick = { open = false; choose(o) })
                }
            }
        } else {
            Label(item, null)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (o in opts) Chip(o.optString("label"), selected = o.opt("value")?.toString() == cur, onClick = { choose(o) }, enabled = enabled)
            }
        }
    }
}

@Composable
private fun IntItem(item: JSONObject, p: JSONObject, enabled: Boolean) {
    val key = item.optString("key")
    val v = p.optLong(key, 1)
    Row(Modifier.padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Label(item, null, Modifier.weight(1f))
        Stepper(v.toString(), enabled, onMinus = { Settings.set(key, (v - 1).coerceAtLeast(0).toString()) }, onPlus = { Settings.set(key, (v + 1).toString()) })
    }
}

/** 标签下面展开的说明。 */
@Composable
fun TipText(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.fillMaxWidth().padding(top = 4.dp, bottom = 2.dp)
            .background(MaterialTheme.colorScheme.surfaceContainerHighest, MaterialTheme.shapes.small)
            .padding(horizontal = 10.dp, vertical = 8.dp),
    )
}

/** − 数值 + 的步进器。 */
@Composable
fun Stepper(text: String, enabled: Boolean, onMinus: () -> Unit, onPlus: () -> Unit) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.background(MaterialTheme.colorScheme.surfaceContainerHighest, CircleShape),
    ) {
        IconButton(onClick = onMinus, enabled = enabled, modifier = Modifier.size(36.dp)) { Text("−", style = MaterialTheme.typography.titleMedium) }
        Text(text, style = MaterialTheme.typography.labelLarge, textAlign = TextAlign.Center, modifier = Modifier.widthIn(min = 40.dp))
        IconButton(onClick = onPlus, enabled = enabled, modifier = Modifier.size(36.dp)) { Text("+", style = MaterialTheme.typography.titleMedium) }
    }
}
