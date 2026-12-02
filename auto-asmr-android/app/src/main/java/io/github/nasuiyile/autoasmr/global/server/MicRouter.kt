package io.github.nasuiyile.autoasmr.global.server

import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTimestamp
import android.media.AudioTrack
import android.os.Build
import android.os.HandlerThread
import android.os.Process
import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import java.util.concurrent.locks.LockSupport
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * 主播模式：拦截所有 App 的麦克风录音，换成处理后的声音（相当于电脑版主播模式的"虚拟声卡"），可以同时返听。
 *
 * ```
 * 真麦克风 ─► 采集 ─► 引擎（主播模式的处理器）─┬─► 注入输出流 ─► remote submix ─► 别的 App 的录音
 *                                              └─► 返听输出流 ─► 耳机（可选）
 * ```
 *
 * 1. **拦截**：注册一个"录音这一侧"的动态音频策略（混音规则按录音源匹配，只回环）。别的 App 用麦克风、语音通话、摄像、
 *    语音识别、不处理这几种录音源录音时，系统不再给它接真麦克风，而是接到 remote submix 的录音端——里面是我们往
 *    注入输出流里写的声音。注入输出流要一直在放（没人录音时写底噪），停了系统会把这条通道标成不可用，新开始的录音
 *    就接回真麦克风，原声漏出去。
 * 2. **采集**：真麦克风由服务进程自己录。几个 App 同时录音时系统只让一部分录到声音（AOSP
 *    `AudioPolicyService::updateUidStates_l`：普通录音里只有"在前台 / 最后开始"的那个 UID 录得到，其余被静音），
 *    所以用"虚拟"的录音源（remote submix，再指定录音设备 = 麦克风）：这类源不参与排队，既不会被静音，也不会把被拦的
 *    App 挤掉。建不起来或读到的一直是全零时退回普通的录音源（低延迟演唱，不在拦截范围里）：对方用语音通话类的源时
 *    两边都录得到（我们有 CAPTURE_AUDIO_OUTPUT），对方用普通麦克风源时我们会被静音，状态里会写出来。
 *    只在有 App 录音、开着返听或「麦克风常开」时才采集。
 * 3. **延迟**：送进 remote submix 的声音要经过它的管道（AOSP `MonoPipe`，85 ms 长）。写的一头（系统的混音线程）按
 *    管道里的水位调自己的快慢，把它保持在一半到大半满（约 45–75 ms）：水位低了就从我们的输出流里取得比实时快，
 *    取不到就补零。所以这一段减不了，硬要压低只会断断续续。我们能控制的是注入输出流里攒的量：有 App 在录的时候
 *    交给输出节拍（rust/src/pace.rs），只留够混音线程一次取走的一块（21 ms）加一点余量，卡顿后多出来的追回去。
 *    引擎本身 2.4 ms。
 *    没人录时管道是关着的（写进去的被系统丢掉），一有 App 开始录，管道从空的开始、系统一下子取走几十毫秒把它灌到水位。
 *    所以没人录时输出流里多攒这么一截（[RESERVE]）：平时是底噪；采集开着（返听、麦克风常开）时是刚才那几十毫秒的人声，
 *    这样对方一开始录就接得上，不用先等管道灌满。对方开始录之后这一截挪进了管道，没被取走的零头丢掉，
 *    输出流里回到平时的量，总的延迟不变。
 * 4. **清掉旧声音**：一次录音结束后，remote submix 的管道里留着最后几十毫秒的声音，下一个开始录音的 App 会先读到它
 *    （可能是几分钟前的半句话）。所以每次录音结束后自己接上去读 0.3 秒，这期间只往里写底噪：管道里留下的就只有底噪。
 *    读的时候用被拦截的录音源（麦克风），系统按规则把它接到这条通道上（做法同 mobile-rvc）。不能用"虚拟录音源 +
 *    指定这条通道的录音设备"：那样系统会把它当成老式的整机内录，顺手把 remote submix 的输出设备（地址 0）标成可用，
 *    整机的媒体声音会被改道过去（AOSP `AudioPolicyManager::startInput`）。期间有 App 开始录音就立刻停下，不和它抢着读。
 * 5. **返听**：处理后的声音另写一份到媒体用途的输出流（自己的输出节拍）。没插耳机时不返听（外放会啸叫）。
 * 6. **屏蔽麦克风**（[block]）：照样拦截，但不采集（真麦克风根本不打开），注入输出流里只写底噪，返听停下：各 App 录到的
 *    只有底噪，没有人声和背景音。主播模式的开关（[send]）关着时也能单独屏蔽：这时只为屏蔽在拦截，取消屏蔽就停止拦截
 *    （由 [EngineCore] 按 "send 或 block" 决定开不开）。已经写进输出流和管道的那约 0.1 秒声音照常送完（不能清输出流：
 *    一停系统就把通道标成不可用）。
 *
 * 停止时注销策略，各 App 的录音回到真麦克风。服务进程被杀时系统发现回调 binder 断了，也会自动注销。
 */
internal class MicRouter(private val emit: (String) -> Unit) {
    companion object {
        const val SR = 48_000
        const val CH = 2
        /** 一次最多处理多少帧（同 rust/src/pace.rs 的 MAX_FRAMES）。 */
        const val MAX_FRAMES = 4096
        const val OUT_PAD = 64 + SR / 10
        /** 录音端没有数据时先等这么多帧（2 ms）。 */
        const val WAIT_FRAMES = 96
        /** 拦截的录音源：麦克风、摄像、语音识别、语音通话、不处理。 */
        val INTERCEPT = intArrayOf(1, 5, 6, 7, 9)
        /** 普通的采集用的录音源：低延迟演唱（VOICE_PERFORMANCE），不在拦截范围里，不然会录到自己送出去的声音。 */
        const val NORMAL_SOURCE = 10
        /** 依次试的虚拟录音源（见类注释第 2 条）。 */
        val VIRTUAL_TRY = intArrayOf(HiddenAudio.SOURCE_REMOTE_SUBMIX, HiddenAudio.SOURCE_FM_TUNER)
        /** 没有 App 在录之后，再过这么久才停止采集（毫秒）：连着录几段语音时不用每次重新开麦克风。 */
        const val LINGER_MS = 1200L
        /** 这么久（纳秒）没读到麦克风数据：按系统时钟写底噪顶着；再久（[DEAD_NS]）就重新开采集。 */
        const val STALL_NS = 60_000_000L
        const val DEAD_NS = 500_000_000L
        /** 采集到的一直是全零的时间（帧）：这种采集方式在这台手机上不行，换下一种。 */
        const val ZERO_FRAMES = SR * 3L / 2
        /**
         * 没人录时注入输出流里多攒这么多帧（一开始按 40 ms，之后按实际取走的量调）：对方一开始录，系统要先把
         * remote submix 的管道灌到它的水位（4096 帧的管道，水位的下沿是 44 ms），这一截就是给它取的；
         * 开始录之后的 [RAMP_NS] 里算作"已经挪进管道"。
         */
        const val RESERVE = 1920
        const val RAMP_NS = 150_000_000L
        /** 按系统时钟写底噪时一块多少帧（10 ms）。 */
        const val FEED = 480
        /** 输出流的容量（毫秒）。 */
        const val CAPACITY_MS = 400
        const val STUCK_NS = 500_000_000L
        /** 注入那一路的输出节拍：一开始多留这么多毫秒（remote submix 的混音线程一次取 21 ms），多出这么多毫秒就丢旧的。 */
        const val INJECT_EXTRA_MS = 20f
        const val INJECT_DROP_MS = 50f
        /**
         * 一个 App 的录音这么久（毫秒）还接在真麦克风上才算"没被换掉"：开始拦截时已经在录音的 App，系统要过一小会儿
         * （模拟器上约 0.2 秒）才把它换到注入通道上。
         */
        const val LEAK_MS = 1000L
        /** 一次录音结束后自己接上去读这么久（纳秒），把管道里的旧声音换成底噪。 */
        const val DRAIN_NS = 300_000_000L
        /** 默认的底噪电平（dBFS，有效值）。 */
        const val NOISE_DB = -60f
        /** 能返听的输出设备（耳机类）。只有扬声器 / 听筒时不返听。 */
        val HEADPHONES = setOf(
            AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_USB_HEADSET,
            AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, AudioDeviceInfo.TYPE_BLE_HEADSET,
            AudioDeviceInfo.TYPE_HEARING_AID, AudioDeviceInfo.TYPE_LINE_ANALOG,
        )
        /** 采集用哪个麦克风：有线 / USB 耳机的麦克风优先，其次机身麦克风（蓝牙耳机的麦克风要另开通话链路，不用）。 */
        val MIC_ORDER = intArrayOf(
            AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_USB_DEVICE,
            AudioDeviceInfo.TYPE_BUILTIN_MIC,
        )
    }

    /** 一个正在录音、被我们换了声音的 App。[routed] = 它录的确实是 remote submix（否则是漏到真麦克风上了）。 */
    class Victim(val uid: Int, val pkg: String, val source: Int, val silenced: Boolean, val routed: Boolean)

    // ---- 设置（`mic start` / `mic set` 给）
    /** 主播模式的开关：把处理后的声音送给各 App（`mic start` 打开、`mic stop` 关掉）。关着而 [block] 开着时只为屏蔽在拦截。 */
    @Volatile var send = false
        private set
    /** 屏蔽麦克风：不采集，各 App 录到的只有底噪，返听也没有声音（见类注释第 6 条）。 */
    @Volatile var block = false
        private set
    /** 此刻不送人声：屏蔽着，或者主播模式的开关关着（只为屏蔽在拦截）。 */
    private val quiet: Boolean get() = block || !send
    /** 返听。[monitorForce]：没插耳机也返听（调试用，模拟器没有耳机）。 */
    @Volatile var monitor = false
        private set
    @Volatile private var monitorForce = false
    /** 麦克风常开：没人录音时也采集，别的 App 一开始录就有声音。 */
    @Volatile var keep = false
        private set
    /** 底噪电平（dBFS）；≥ 0 = 不垫。 */
    @Volatile var noiseDb = NOISE_DB
        private set
    /** 调试：不录真麦克风，每秒送一个短音，并报出每个短音"采到"的时刻（配合 [MicProbe] 测延迟）。 */
    @Volatile private var test = false
    /** 调试：`virtual=0` 时不用虚拟录音源，直接走普通录音源（看退路的表现）。 */
    @Volatile private var useVirtual = true

    @Volatile private var running = false
    val isRunning: Boolean get() = running
    private val policyThread = HandlerThread("asmr-mic-policy").apply { start() }
    private var policy: Any? = null
    private var mix: Any? = null
    private var worker: Thread? = null
    private var watcher: Thread? = null
    private val watchWake = Object()
    private var recordingCb: Any? = null
    @Volatile private var proc = 0L
    @Volatile private var inject: Out? = null
    @Volatile private var monitorOut: Out? = null
    private val noise = Noise()

    // ---- 采集（只在音频线程上改；别的线程只读 @Volatile 的那几个）
    private var cap: AudioRecord? = null
    @Volatile private var capHow = ""
    private val badSources = HashSet<Int>()
    @Volatile private var capDeviceId = 0
    @Volatile private var rebuildCapture = false
    @Volatile private var loopAt = 0L

    // ---- 监视线程给音频线程的
    @Volatile private var wantCapture = false
    @Volatile private var hasVictims = false
    @Volatile private var headphones = false
    /** 正在清管道里的旧声音（见类注释第 4 条）：这期间注入输出流里只写底噪。[needDrain]：有过录音（或刚启动），还没清。 */
    @Volatile private var draining = false
    @Volatile private var needDrain = false
    private var drainer: Thread? = null

    // ---- 状态（界面上显示）
    @Volatile var victims: List<Victim> = emptyList()
        private set
    @Volatile private var capSilenced = false
    @Volatile var peakIn = 0f
    @Volatile var peakOut = 0f
    @Volatile var procNs = 0L
        private set
    @Volatile var framesIn = 0L
        private set
    @Volatile private var lagCapMs = Float.NaN
    @Volatile private var startMs = -1f
    @Volatile private var readErrors = 0
    @Volatile private var note = ""
    var engineLatencyMs = 0f
        private set
    private val warned = HashSet<String>()

    private fun warnOnce(key: String, msg: String) {
        if (synchronized(warned) { warned.add(key) }) emit("warn $msg")
    }

    /** 读设置：`send=0|1 block=0|1 monitor=0|1|force keep=0|1 noise=<dB>|off`，调试用的 `test=0|1 virtual=0|1`；没写的不动。返回读不懂的那一项，都读懂时为空。 */
    fun configure(args: String): String? {
        for (kv in args.split(' ').filter { it.isNotBlank() }) {
            val k = kv.substringBefore('=')
            val v = kv.substringAfter('=', "")
            when (k) {
                "send" -> send = v == "1" || v == "true"
                "block" -> {
                    val b = v == "1" || v == "true"
                    if (b != block) {
                        block = b
                        if (running) emit(if (b) "log 屏蔽麦克风：不再采集，各 App 录到的只有底噪" else "log 取消屏蔽麦克风")
                    }
                }
                "monitor" -> {
                    monitor = v == "1" || v == "force" || v == "true"
                    monitorForce = v == "force"
                }
                "keep" -> keep = v == "1" || v == "true"
                "noise" -> noiseDb = if (v == "off") 0f else (v.toFloatOrNull() ?: return kv).coerceIn(-96f, 0f)
                "test" -> test = v == "1" || v == "true"
                "virtual" -> useVirtual = v != "0"
                else -> return kv
            }
        }
        noise.setLevel(noiseDb)
        synchronized(watchWake) { watchWake.notifyAll() }
        return null
    }

    /** 开始拦截麦克风；返回出错原因，成功时 null。 */
    @Synchronized
    fun start(): String? {
        if (running) return null
        synchronized(warned) { warned.clear() }
        badSources.clear()
        note = ""
        startMs = -1f
        try {
            val fmt = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(SR)
                .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build()
            val m = HiddenAudio.loopbackMix(HiddenAudio.buildRecordRule(INTERCEPT), fmt)
            mix = m
            val p = HiddenAudio.buildPolicy(ProcessEnv.context(), listOf(m), policyThread.looper)
            val r = HiddenAudio.register(p)
            if (r != 0) return fail("registerAudioPolicy 返回 $r（这个身份没有 MODIFY_AUDIO_ROUTING？）")
            policy = p

            val floatFmt = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_FLOAT).setSampleRate(SR)
                .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build()
            val minOut = AudioTrack.getMinBufferSize(SR, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_FLOAT)
            val track = try {
                HiddenAudio.injectTrack(m, floatFmt, max(minOut, SR * CAPACITY_MS / 1000 * CH * 4))
            } catch (e: Throwable) {
                emit("warn 自己建注入输出流失败（${HiddenAudio.describe(e)}），改用系统建的（缓冲小，卡顿时容易断）")
                HiddenAudio.injectTrackDefault(p, m) ?: return fail("createAudioTrackSource 返回空")
            }
            if (track.state != AudioTrack.STATE_INITIALIZED) {
                track.release()
                return fail("注入输出流初始化失败")
            }
            inject = Out("注入", track, noise, INJECT_EXTRA_MS, INJECT_DROP_MS, RESERVE)

            proc = Engine.procNewMic(SR)
            if (proc == 0L) emit("warn 主播模式的引擎处理器建不起来，只做直通")
            engineLatencyMs = if (proc != 0L) Engine.procLatencyMs(proc) else 0f

            running = true
            needDrain = false
            recordingCb = HiddenAudio.watchRecordings(policyThread.looper) { synchronized(watchWake) { watchWake.notifyAll() } }
            worker = Thread(::loop, "asmr-mic").apply { start() }
            watcher = Thread(::watch, "asmr-mic-watch").apply { isDaemon = true; start() }
            emit(
                "log 主播模式开始：拦截录音源 ${INTERCEPT.joinToString(",")}；注入输出流 ${track.format.encoding.let { if (it == AudioFormat.ENCODING_PCM_FLOAT) "浮点" else "16 位" }}、" +
                    "容量 ${track.bufferCapacityInFrames} 帧；返听 ${if (monitor) "开" else "关"}，麦克风常开 ${if (keep) "开" else "关"}" +
                    (if (test) "；测试信号" else "") +
                    (if (block) "；麦克风屏蔽着（不采集，只送底噪）" + (if (send) "" else "，主播模式没开：只为屏蔽在拦截") else ""),
            )
            return null
        } catch (e: Throwable) {
            android.util.Log.e("AsmrShizuku", "mic start", e)
            return fail(HiddenAudio.describe(e))
        }
    }

    @Synchronized
    fun stop() {
        if (!running && policy == null) return
        running = false
        synchronized(watchWake) { watchWake.notifyAll() }
        worker?.let { w ->
            // 音频线程可能正等在录音端上：停一下录音让它返回
            w.join(300)
            if (w.isAlive) cap?.let { r -> runCatching { HiddenAudio.stopRecording(r) } }
            w.join(2000)
        }
        worker = null
        watcher?.join(1000)
        watcher = null
        drainer?.join(1000)
        drainer = null
        release()
        emit("log 主播模式停止：各 App 的录音回到真麦克风")
    }

    private fun fail(why: String): String {
        running = false
        release()
        return why
    }

    private fun release() {
        HiddenAudio.unwatchRecordings(recordingCb)
        recordingCb = null
        cap?.let { r -> runCatching { HiddenAudio.stopRecording(r) }; runCatching { r.release() } }
        cap = null
        capHow = ""
        inject?.release()
        inject = null
        monitorOut?.release()
        monitorOut = null
        policy?.let { p -> runCatching { HiddenAudio.unregister(p) }.onFailure { emit("warn 注销策略失败：${HiddenAudio.describe(it)}") } }
        policy = null
        mix = null
        if (proc != 0L) Engine.procFree(proc)
        proc = 0L
        victims = emptyList()
        hasVictims = false
        wantCapture = false
        capSilenced = false
        lagCapMs = Float.NaN
    }

    // ---- 监视线程：谁在录音、要不要采集、有没有耳机

    private fun watch() {
        val me = Process.myUid()
        var idleSince = 0L
        var nextDevices = 0L
        /** 各 UID 的录音从什么时候起接在真麦克风上（见 [LEAK_MS]）。 */
        val leakSince = HashMap<Int, Long>()
        while (running) {
            try {
                val now = SystemClock.elapsedRealtime()
                var silenced = false
                val vs = ArrayList<Victim>()
                val leaking = HashSet<Int>()
                for (c in HiddenAudio.recordings()) {
                    if (c.uid == me) {
                        if (c.source == NORMAL_SOURCE && c.silenced) silenced = true
                        continue
                    }
                    if (c.source !in INTERCEPT) continue
                    var routed = c.deviceType == null || c.deviceType == AudioDeviceInfo.TYPE_REMOTE_SUBMIX
                    if (!routed) {
                        leaking += c.uid
                        routed = now - leakSince.getOrPut(c.uid) { now } < LEAK_MS
                    }
                    vs += Victim(c.uid, HiddenAudio.packageOf(c.uid) ?: "UID ${c.uid}", c.source, c.silenced, routed)
                }
                leakSince.keys.retainAll(leaking)
                capSilenced = silenced
                victims = vs
                for (v in vs) {
                    if (!v.routed) warnOnce("leak${v.uid}", "${v.pkg} 的录音没有被换掉（它录的是真麦克风）：注入通道当时不可用，让它重新开始录音试试")
                }
                if (vs.isNotEmpty()) idleSince = 0L else if (idleSince == 0L) idleSince = now
                hasVictims = vs.isNotEmpty()
                // 录音结束了：采集停下之后（常开 / 返听时不等）把管道里的旧声音清掉
                if (vs.isNotEmpty()) {
                    needDrain = true
                } else if (needDrain && !draining && inject?.playing == true && (cap == null || keep || monitor || test)) {
                    startDrain()
                }
                // 屏蔽着（或只为屏蔽在拦截）时不采集
                wantCapture = !quiet &&
                    (test || monitor || keep || vs.isNotEmpty() || (idleSince != 0L && now - idleSince < LINGER_MS && cap != null))

                if (now >= nextDevices) {
                    nextDevices = now + 2000
                    headphones = runCatching { HiddenAudio.devices(AudioManager.GET_DEVICES_OUTPUTS).any { it.type in HEADPHONES } }.getOrDefault(true)
                    // 插拔耳机后该用的麦克风变了：让音频线程重新开采集（普通的录音源由系统自己换，不用管）
                    val want = pickMic()?.id ?: 0
                    if (cap != null && capHow.startsWith("虚拟") && want != 0 && capDeviceId != 0 && want != capDeviceId) {
                        emit("log 录音设备变了，重新开采集")
                        rebuildCapture = true
                    }
                }
                // 音频线程等在录音端上不动了（录音流卡死）：停一下录音让它返回，它会重新开采集
                val la = loopAt
                if (cap != null && la != 0L && System.nanoTime() - la > DEAD_NS) {
                    cap?.let { r -> runCatching { HiddenAudio.stopRecording(r) } }
                }
                note = problem(vs, silenced)
            } catch (e: Throwable) {
                warnOnce("watch", "读不到各 App 的录音状态：${HiddenAudio.describe(e)}")
            }
            synchronized(watchWake) { if (running) watchWake.wait(100) }
        }
    }

    /** 自己接到注入通道上读 [DRAIN_NS]，把管道里的旧声音换成底噪（见类注释第 4 条）。有 App 开始录音就停。 */
    private fun startDrain() {
        draining = true
        needDrain = false
        drainer = Thread({
            var r: AudioRecord? = null
            try {
                r = openDrain()
                if (r != null) {
                    HiddenAudio.startRecording(r)
                    val buf = ShortArray(SR / 100 * CH)
                    val end = System.nanoTime() + DRAIN_NS
                    while (running && !hasVictims && System.nanoTime() < end) {
                        if (r.read(buf, 0, buf.size) <= 0) break
                    }
                }
            } catch (e: Throwable) {
                warnOnce("drain", "清不掉注入通道里的旧声音（下一次录音开头可能听到上一次的结尾）：${HiddenAudio.describe(e)}")
            } finally {
                r?.let { x -> runCatching { HiddenAudio.stopRecording(x) }; runCatching { x.release() } }
                // 被新的录音打断了：等它结束再清
                if (hasVictims) needDrain = true
                draining = false
            }
        }, "asmr-mic-drain").apply { isDaemon = true; start() }
    }

    /**
     * 读注入通道的录音端：用被拦截的录音源，系统按规则把它接到注入通道上。没被接上（通道这会儿不可用，
     * 那读到的会是真麦克风）时为空。
     */
    private fun openDrain(): AudioRecord? {
        val fmt = AudioFormat.Builder().setSampleRate(SR).setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setChannelMask(AudioFormat.CHANNEL_IN_STEREO).build()
        val b = AudioRecord.Builder().setAudioFormat(fmt).setAudioSource(INTERCEPT[0])
        if (Build.VERSION.SDK_INT >= 31) b.setContext(ProcessEnv.context())
        val r = b.build()
        val type = r.routedDevice?.type
        if (r.state != AudioRecord.STATE_INITIALIZED || (type != null && type != AudioDeviceInfo.TYPE_REMOTE_SUBMIX)) {
            r.release()
            return null
        }
        return r
    }

    /** 界面上要提醒的一句话（没有问题时为空）。 */
    private fun problem(vs: List<Victim>, silenced: Boolean): String = when {
        vs.any { !it.routed } -> "有 App 的录音没被换掉（录的是真麦克风），让它重新开始录音"
        // 普通录音源（退路）：对方也用普通麦克风源时，系统只让"在前台 / 最后开始"的一边录到声音，另一边被静音
        !quiet && capHow.startsWith("普通") && vs.isNotEmpty() && (silenced || vs.any { it.silenced }) ->
            "这台手机上独立的采集通道用不了：对方用普通麦克风录音时系统只让一边录到声音（通话类的录音不受影响）"
        vs.any { it.silenced } -> "系统把对方 App 的录音静音了（它在后台，或者别的 App 正占着麦克风）"
        else -> ""
    }

    private fun pickMic(): AudioDeviceInfo? {
        val ins = runCatching { HiddenAudio.devices(AudioManager.GET_DEVICES_INPUTS) }.getOrNull() ?: return null
        for (t in MIC_ORDER) ins.firstOrNull { it.type == t && it.isSource }?.let { return it }
        return null
    }

    // ---- 采集（音频线程）

    private fun buildRecord(source: Int): AudioRecord {
        val fmt = AudioFormat.Builder().setSampleRate(SR).setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
            .setChannelMask(AudioFormat.CHANNEL_IN_MONO).build()
        val minIn = AudioRecord.getMinBufferSize(SR, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_FLOAT)
        val b = AudioRecord.Builder().setAudioFormat(fmt).setBufferSizeInBytes(max(minIn, SR / 5 * 4))
        if (source in HiddenAudio.VIRTUAL_SOURCES) HiddenAudio.setInternalSource(b, source) else b.setAudioSource(source)
        if (Build.VERSION.SDK_INT >= 31) b.setContext(ProcessEnv.context())
        val r = b.build()
        if (r.state != AudioRecord.STATE_INITIALIZED) {
            r.release()
            error("录音初始化失败")
        }
        return r
    }

    /** 开采集并开始录：先试虚拟录音源 + 指定麦克风，不行再用普通的录音源。都开不起来返回 false。 */
    private fun openCapture(): Boolean {
        val dev = pickMic()
        val tries = ArrayList<Int>()
        if (dev != null && useVirtual) for (s in VIRTUAL_TRY) if (s !in badSources) tries += s
        tries += NORMAL_SOURCE
        for (src in tries) {
            val virtual = src != NORMAL_SOURCE
            var r: AudioRecord? = null
            try {
                r = buildRecord(src)
                if (virtual && !r.setPreferredDevice(dev)) error("指定不了录音设备")
                HiddenAudio.startRecording(r)?.let { emit("warn startRecording 出错（$it），已绕开厂商代码直接开始录音") }
                if (r.recordingState != AudioRecord.RECORDSTATE_RECORDING) error("开不起来")
                cap = r
                capDeviceId = if (virtual) dev?.id ?: 0 else 0
                val how = if (virtual) "虚拟录音源 $src" else "普通录音源"
                if (how != capHow) emit("log 采集麦克风：$how" + if (virtual) "（不和别的 App 的录音抢）" else "（对方用普通麦克风源录音时会被系统静音）")
                capHow = how
                return true
            } catch (e: Throwable) {
                r?.let { x -> runCatching { x.release() } }
                if (virtual) {
                    badSources += src
                    emit("log 虚拟录音源 $src 用不了（${HiddenAudio.describe(e)}），换下一种")
                } else {
                    warnOnce("cap", "麦克风采集开不起来：${HiddenAudio.describe(e)}")
                }
            }
        }
        return false
    }

    private fun closeCapture() {
        cap?.let { r -> runCatching { HiddenAudio.stopRecording(r) }; runCatching { r.release() } }
        cap = null
        lagCapMs = Float.NaN
    }

    // ---- 音频线程

    private fun loop() {
        try {
            loopInner()
        } catch (e: Throwable) {
            android.util.Log.e("AsmrShizuku", "mic loop", e)
            if (running) emit("error 主播模式的音频线程出错：${HiddenAudio.describe(e)}")
        } finally {
            loopAt = 0L
        }
    }

    private fun loopInner() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        val inj = inject ?: return
        val mono = FloatArray(MAX_FRAMES)
        val buf = FloatArray(MAX_FRAMES * CH)
        val zeros = FloatArray(FEED * 2 * CH)
        val tsIn = AudioTimestamp()
        /** 没有麦克风数据时按系统时钟写底噪：已经写到哪个时刻。 */
        var feedNs = System.nanoTime()
        var lastMic = 0L
        /** 刚开采集、第一块数据还没到。 */
        var warming = false
        var capStartNs = 0L
        var capRetryAt = 0L
        var capFrames = 0L
        var zeroFrames = 0L
        var fade = 0
        var nextMeasure = 0L
        // 测试信号
        var testNs = 0L
        var testFrame = 0L
        while (running) {
            val now = System.nanoTime()
            loopAt = now
            // 屏蔽着：不采集、不送人声（下面走"没有麦克风数据"那一路，注入输出流里只写底噪），返听停下。
            // 这里直接看开关，不等监视线程（它 100 ms 才转一圈）
            val quiet = this.quiet
            val want = wantCapture && !test && !quiet
            if (rebuildCapture) {
                rebuildCapture = false
                closeCapture()
            }
            if (want && cap == null && now >= capRetryAt) {
                if (openCapture()) {
                    warming = true
                    capStartNs = now
                    capFrames = 0
                    zeroFrames = 0
                } else {
                    capRetryAt = now + 2_000_000_000L
                }
            } else if (!want && cap != null) {
                closeCapture()
                feedNs = now
            }
            val rec = cap
            val live = rec != null && !warming && now - lastMic < STALL_NS
            var frames = 0
            if (test && !quiet) {
                // 每 10 ms 一块；每秒开头 50 ms 的 1 kHz 短音
                if (testNs == 0L || now - testNs > 200_000_000L) testNs = now
                if (now >= testNs) {
                    frames = FEED
                    for (i in 0 until frames) {
                        val k = (testFrame + i) % SR
                        mono[i] = if (k < SR / 20) 0.3f * sin(2 * PI * 1000 * k / SR).toFloat() else 0f
                    }
                    if (testFrame % SR == 0L) emit("click cap_ns=$now")
                    testFrame += frames
                    testNs += FEED * 1_000_000_000L / SR
                }
            } else if (rec != null) {
                var n = rec.read(mono, 0, mono.size, AudioRecord.READ_NON_BLOCKING)
                if (n == 0 && live) {
                    n = rec.read(mono, 0, WAIT_FRAMES, AudioRecord.READ_BLOCKING)
                    if (n > 0) {
                        val more = rec.read(mono, n, mono.size - n, AudioRecord.READ_NON_BLOCKING)
                        if (more > 0) n += more
                    }
                }
                if (n < 0) {
                    readErrors++
                    warnOnce("read$n", "读麦克风出错（$n），重新开采集")
                    closeCapture()
                    capRetryAt = now + 200_000_000L
                    feedNs = now
                    continue
                }
                frames = n
            }
            if (frames > 0) {
                val t = System.nanoTime()
                var off = 0
                if (!test) {
                    capFrames += frames
                    if (warming) {
                        // 采集刚起来：这之前按系统时钟写的底噪已经把时间填到 feedNs 了，第一块里比它早的不要（不然多出一截延迟）
                        warming = false
                        startMs = (t - capStartNs) / 1e6f
                        val keepFrames = ((t - feedNs) * SR / 1_000_000_000L).coerceIn(0L, frames.toLong()).toInt()
                        off = frames - keepFrames
                        fade = SR / 200
                    }
                    lastMic = t
                    if (t >= nextMeasure) {
                        nextMeasure = t + 500_000_000L
                        // 刚读到的最后一帧是什么时候录下的
                        lagCapMs = if (rec != null && rec.getTimestamp(tsIn, AudioTimestamp.TIMEBASE_MONOTONIC) == AudioRecord.SUCCESS) {
                            (t - (tsIn.nanoTime + (capFrames - tsIn.framePosition) * 1_000_000_000L / SR)) / 1e6f
                        } else {
                            Float.NaN
                        }
                    }
                }
                val n = frames - off
                var pk = 0f
                for (i in 0 until n) {
                    var v = mono[off + i]
                    val a = abs(v)
                    if (a > pk) pk = a
                    if (fade > 0) {
                        v *= 1f - fade.toFloat() / (SR / 200)
                        fade--
                    }
                    buf[2 * i] = v
                    buf[2 * i + 1] = v
                }
                framesIn += n
                if (pk > peakIn) peakIn = pk
                if (!test) {
                    // 一直是全零：这种采集方式在这台手机上录不到（被系统静音时也是全零，那种情况监视线程会报）
                    zeroFrames = if (pk == 0f) zeroFrames + frames else 0
                    if (zeroFrames >= ZERO_FRAMES) {
                        zeroFrames = 0
                        onDeadAir()
                    }
                }
                if (n > 0) {
                    if (proc != 0L) {
                        val t0 = System.nanoTime()
                        Engine.procProcess(proc, buf, n)
                        procNs += System.nanoTime() - t0
                    }
                    var po = 0f
                    for (i in 0 until n * CH) {
                        val a = abs(buf[i])
                        if (a > po) po = a
                    }
                    if (po > peakOut) peakOut = po
                    // 没人录时也写进去（系统那头丢掉）：输出流里留着刚才的几十毫秒人声，对方一开始录就接得上
                    // （正在清管道里的旧声音时只写底噪）
                    if (hasVictims) inj.write(buf, n) else inj.idle(if (draining) null else buf, n)
                    writeMonitor(buf, n)
                }
                feedNs = System.nanoTime()
            } else {
                if (!live) {
                    // 没有麦克风数据（没在采集、刚开始采集、采集卡住了）：按系统时钟写底噪，注入通道不能断
                    val due = (now - feedNs) * SR / 1_000_000_000L
                    if (due >= FEED) {
                        val k = if (due > SR / 10) FEED else min(due, 2L * FEED).toInt()
                        if (due > SR / 10) feedNs = now - k * 1_000_000_000L / SR
                        // 有 App 在录（采集还没起来 / 卡住了）：按节拍送；否则只喂着
                        if (hasVictims) inj.write(zeros, k) else inj.idle(null, 0)
                        feedNs += k * 1_000_000_000L / SR
                    }
                    if (rec != null && !warming && now - lastMic > DEAD_NS) {
                        warnOnce("stall", "麦克风 ${DEAD_NS / 1_000_000} ms 没有数据，重新开采集")
                        closeCapture()
                        capRetryAt = now + 200_000_000L
                    } else if (rec != null && warming && now - capStartNs > 4 * DEAD_NS) {
                        warnOnce("nostart", "采集开始后一直没有数据，重新开")
                        if (capHow.startsWith("虚拟")) onDeadAir() else closeCapture()
                        capRetryAt = now + 200_000_000L
                    }
                    if (monitorOut?.playing == true && (quiet || now - lastMic > DEAD_NS)) monitorOut?.pause()
                }
                LockSupport.parkNanos(2_000_000L)
            }
        }
        closeCapture()
    }

    /** 采集到的一直是全零（或者根本没有数据）：虚拟录音源换下一种；普通录音源也这样，说明是麦克风本身没声音，下次从头再试。 */
    private fun onDeadAir() {
        val how = capHow
        if (how.startsWith("虚拟")) {
            how.substringAfterLast(' ').toIntOrNull()?.let { badSources += it }
            emit("warn 用${how}录到的一直是全零，换一种采集方式")
            rebuildCapture = true
        } else if (!capSilenced) {
            warnOnce("deadmic", "麦克风录到的一直是全零：系统里的麦克风开关关着，或者这台手机不让这样录")
            badSources.clear()
        }
    }

    /** 返听：开着、而且插着耳机（或强制）时把处理后的声音另写一份到媒体输出流。 */
    private fun writeMonitor(buf: FloatArray, frames: Int) {
        val on = monitor && (headphones || monitorForce)
        var m = monitorOut
        if (!on) {
            if (m?.playing == true) m.pause()
            return
        }
        if (m == null) {
            m = try {
                Out("返听", buildMonitorTrack(), null, 5f, 150f, 0)
            } catch (e: Throwable) {
                warnOnce("monitor", "返听的输出流建不起来：${HiddenAudio.describe(e)}")
                return
            }
            monitorOut = m
        }
        m.write(buf, frames)
    }

    private fun buildMonitorTrack(): AudioTrack {
        val fmt = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_FLOAT).setSampleRate(SR)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build()
        val attrs = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
        val minOut = AudioTrack.getMinBufferSize(SR, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_FLOAT)
        val t = AudioTrack.Builder().setAudioAttributes(attrs).setAudioFormat(fmt)
            .setBufferSizeInBytes(max(minOut, SR * CAPACITY_MS / 1000 * CH * 4))
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .setTransferMode(AudioTrack.MODE_STREAM).build()
        if (t.state != AudioTrack.STATE_INITIALIZED) {
            t.release()
            error("初始化失败")
        }
        return t
    }

    /**
     * 一条输出流 + 它的输出节拍。[noise] 不为空时（注入那一路）写进去的声音垫上底噪。只在音频线程上用。
     * [devMs] 是被混音线程取走之后还要多久才出去：返听那一路是耳机 / 声卡本身的延迟；注入那一路是 remote submix 的管道
     * （它的输出把管道里的量算在"还没放出来"里）。
     *
     * 注入那一路分两种状态：
     * - 没人录（[idle]）：对面没有读的一头，系统取得不匀，不走输出节拍，只把输出流里的量保持在 [idleLevel] 上下——
     *   平时是底噪，采集开着时是刚才的人声（多了就丢，这时没人听）。
     * - 有 App 在录（[write]）：走输出节拍。刚开始录的 [RAMP_NS] 里系统要从输出流里取走一截去灌管道
     *   （[reserve]，取了多少事先不知道），这段时间把它当作已经取走；过了之后让输出节拍对齐一次，多出来的丢掉。
     */
    private inner class Out(val name: String, val track: AudioTrack, private val noise: Noise?, extraMs: Float, dropMs: Float, private var reserve: Int) {
        private val pace = Engine.paceNewWith(extraMs, dropMs)
        private val out = FloatArray((MAX_FRAMES + OUT_PAD) * CH)
        private val pad = FloatArray(MAX_FRAMES * CH)
        private val ts = AudioTimestamp()
        @Volatile var playing = false
        /** 按输出节拍在送（[write]）；否则只是攒着（[idle]）。 */
        private var paced = false
        private var opened = false
        private var startFill = 0
        private var written = 0L
        private var headLast = 0L
        private var headWraps = 0L
        private var headSeen = 0L
        private var headMovedAt = 0L
        private var fillSum = 0L
        private var fillCount = 0
        private var nextMeasure = 0L
        /** 这次有 App 开始录的时刻、当时的断流次数；[settled] = 开始之后已经对齐过了。 */
        private var rampAt = 0L
        private var rampUnder = 0
        private var settled = true
        private var wasDropping = false
        /** 有 App 在录的时候丢掉旧声音的次数（刚开始录时对齐的那一下不算）。 */
        @Volatile var liveDrops = 0
        /** 写不进去（输出流满了）而丢掉的次数。 */
        @Volatile var overflows = 0
        @Volatile var bufMs = Float.NaN
        @Volatile var devMs = Float.NaN
        @Volatile var targetMs = extraMs + 3f
        @Volatile var trimPpm = 0f
        val underruns: Int get() = runCatching { track.underrunCount }.getOrDefault(0)
        val reserveMs: Float get() = reserve * 1000f / SR

        /** 没人录时输出流里保持多少帧：多攒的一截 + 输出节拍的目标 + 混音线程的一块（挪走那一截之后剩下的还够它取一次）。 */
        private fun idleLevel(): Int = reserve + (targetMs * SR / 1000).toInt() + 1024

        private fun head(): Long {
            val raw = track.playbackHeadPosition.toLong() and 0xFFFFFFFFL
            if (raw < headLast && headLast - raw > (1L shl 31)) headWraps++
            headLast = raw
            return (headWraps shl 32) + raw
        }

        /** 写进输出流（不等：满了就丢，音频线程不能卡在这里）。 */
        private fun put(a: FloatArray, frames: Int) {
            val n = frames * CH
            val w = track.write(a, 0, n, AudioTrack.WRITE_NON_BLOCKING)
            if (w > 0) written += w / CH
            if (w < n) overflows++
        }

        /** 写 [frames] 帧底噪（没有底噪的那一路是静音）。用 [pad]，不动 [out]（里面可能是输出节拍刚交出来、还没写的一块）。 */
        private fun fill(frames: Int) {
            var left = frames
            while (left > 0) {
                val k = min(left, pad.size / CH)
                java.util.Arrays.fill(pad, 0, k * CH, 0f)
                noise?.add(pad, k)
                put(pad, k)
                left -= k
            }
        }

        /**
         * （重新）开始放，接着要写进 [fill] 帧。输出流要写够"开始放的门槛"才开始放：Android 12 起直接把门槛设成 [fill]；
         * 之前的系统门槛就是输出缓冲的大小，先把输出缓冲压到正好这么多，放起来再放开（[advance]）。
         */
        private fun begin(fill: Int, now: Long) {
            startFill = fill
            if (Build.VERSION.SDK_INT >= 31) {
                track.setBufferSizeInFrames(track.bufferCapacityInFrames)
                runCatching { track.setStartThresholdInFrames(max(1, fill)) }
            } else {
                startFill = max(fill, track.setBufferSizeInFrames(min(track.bufferCapacityInFrames, max(fill, 256))))
            }
            track.play()
            playing = true
            opened = false
            written = 0
            headLast = 0
            headWraps = 0
            headSeen = 0
            headMovedAt = now
        }

        /** 播放位置动了之后把输出缓冲的上限放开；返回已经被取走多少帧。 */
        private fun advance(now: Long): Long {
            val h = head()
            if (h != headSeen) {
                headSeen = h
                headMovedAt = now
                if (!opened) {
                    opened = true
                    track.setBufferSizeInFrames(track.bufferCapacityInFrames)
                }
            }
            if (written < h) written = h // 输出流被系统重建过：里面的声音没了，从这里接着算
            return h
        }

        /**
         * 在放、里面也有声音，播放位置却不动。返听那一路：清空，下次从头开始（返回 true，这一块不写了）。
         * 注入那一路不能停（一停系统就把注入通道标成不可用，正要开始的录音会接回真麦克风），而且多半不是坏了：
         * 有 App 建好了录音还没开始读时，老的 remote submix 会让写的一头等着。只把"开始放的门槛"降到眼下的量
         * （输出流被系统重建过、在等填满的话这样就放起来了），照常往里写。
         */
        private fun stuck(queued: Long, now: Long): Boolean {
            if (queued <= 0 || now - headMovedAt < STUCK_NS) return false
            headMovedAt = now
            if (noise == null) {
                emit("warn ${name}输出流卡住了，重新开始")
                runCatching { track.pause(); track.flush() }
                playing = false
                return true
            }
            if (Build.VERSION.SDK_INT >= 31) {
                runCatching { track.setStartThresholdInFrames(1) }
            } else {
                runCatching { track.setBufferSizeInFrames(max(256, min(queued, track.bufferCapacityInFrames.toLong()).toInt())) }
                opened = false
            }
            return false
        }

        /**
         * 没人录时（注入那一路）：把输出流里的量保持在 [idleLevel] 上下。[buf] 不为空时是刚处理好的 [frames] 帧人声
         * （采集开着）：输出流里装得下就写进去，装不下丢掉；为空时不够就补一块底噪。
         */
        fun idle(buf: FloatArray?, frames: Int) {
            val now = System.nanoTime()
            paced = false
            settled = true
            val level = idleLevel()
            if (!playing) {
                begin(level, now)
                fill(level)
                return
            }
            val queued = written - advance(now)
            if (stuck(queued, now)) return
            // 少了一大截（对方刚录完，那一截留在了管道里）：用底噪补上
            if (queued < level - 2 * FEED) fill((level - FEED - queued).toInt())
            if (buf != null) {
                if (queued < level + FEED) {
                    System.arraycopy(buf, 0, out, 0, frames * CH)
                    noise?.add(out, frames)
                    put(out, frames)
                }
            } else if (queued < level) {
                fill(FEED)
            }
            bufMs = Float.NaN
        }

        /** 按输出节拍送一块处理好的声音。 */
        fun write(buf: FloatArray, frames: Int) {
            val now = System.nanoTime()
            val under = underruns
            val m: Int
            if (!playing) {
                val prefill = Engine.paceBegin(pace, frames)
                m = Engine.pacePush(pace, buf, frames, prefill, under, out)
                // 注入那一路：连同要被取去灌管道的那一截一起垫上
                begin(prefill + reserve + m, now)
                fill(startFill - m)
                paced = true
                settled = reserve == 0
                rampAt = now
                rampUnder = under
                fillSum += prefill + m / 2
            } else {
                if (!paced) {
                    // 从"攒着"换成按节拍送（有 App 开始录了）：输出流里已经有 idleLevel 那么多，不用再垫
                    Engine.paceBegin(pace, frames)
                    paced = true
                    settled = reserve == 0
                    rampAt = now
                    rampUnder = under
                }
                val h = advance(now)
                val queued = written - h
                if (stuck(queued, now)) return
                val q = min(queued, Int.MAX_VALUE.toLong()).toInt()
                var f = q
                if (!settled) {
                    if (now - rampAt < RAMP_NS) {
                        // 系统正在取那一截：当作已经取走，输出节拍先别管它
                        f = (q - reserve).coerceAtLeast(0)
                    } else {
                        // 取完了：这次取了多少现在知道了。断过流 = 留得不够，下次多留；多出一大截 = 留多了，下次少留。
                        // 多出来的让输出节拍这就丢掉（录音才刚开始，这时丢最不碍事）
                        settled = true
                        val excess = q - (targetMs * SR / 1000).toInt() - 1024 - FEED
                        if (under > rampUnder) reserve = min(reserve + 480, 4800) else if (excess > 1440) reserve = max(480, reserve - excess / 2)
                        Engine.paceResync(pace, SR / 4)
                    }
                }
                m = Engine.pacePush(pace, buf, frames, f, under, out)
                fillSum += f + m / 2
                if (m == 0 && settled && now - rampAt > 3 * RAMP_NS && !wasDropping) liveDrops++
                wasDropping = m == 0
            }
            fillCount++
            if (m > 0) {
                noise?.add(out, m)
                put(out, m)
            }
            if (now >= nextMeasure) {
                nextMeasure = now + 500_000_000L
                if (fillCount > 0) bufMs = fillSum * 1000f / SR / fillCount
                fillSum = 0
                fillCount = 0
                if (track.getTimestamp(ts)) {
                    val presented = ts.framePosition + (System.nanoTime() - ts.nanoTime) * SR / 1_000_000_000L
                    devMs = max(0, (head() - presented).toInt()) * 1000f / SR
                }
                val st = Engine.paceStats(pace)
                targetMs = st[0]
                trimPpm = st[1]
            }
        }

        fun pause() {
            runCatching { track.pause(); track.flush() }
            playing = false
            bufMs = Float.NaN
            devMs = Float.NaN
        }

        fun release() {
            runCatching { track.pause(); track.flush() }
            runCatching { track.release() }
            playing = false
            Engine.paceFree(pace)
        }
    }

    /**
     * 底噪。真的麦克风不会给出纯数字静音；很多 App 把一串全零当成"麦克风被占用 / 没有权限"，直接结束录音。
     * 而我们送出去的声音在这些时候正好是全零：没在采集（没人录、刚开始录）、降噪把停顿压到了零。所以送进注入通道的
     * 声音里始终垫一层安静房间那样的底噪（粉噪，默认 −60 dBFS），返听里不垫。做法同 mobile-rvc。
     */
    private class Noise {
        private var seed = 0x2F6E2B1
        private var b0 = 0f
        private var b1 = 0f
        private var b2 = 0f
        /** 归一到有效值 1 的系数（先量出来）。 */
        private val unit: Float
        @Volatile private var gain = 0f

        init {
            var sum = 0.0
            val n = 48_000
            repeat(n) { val v = raw(); sum += v * v }
            unit = (1.0 / sqrt(sum / n)).toFloat()
        }

        fun setLevel(db: Float) {
            gain = if (db >= 0f) 0f else unit * 10.0.pow(db / 20.0).toFloat()
        }

        // xorshift 白噪过 Paul Kellet 的简化粉噪滤波器
        private fun raw(): Float {
            var x = seed
            x = x xor (x shl 13)
            x = x xor (x ushr 17)
            x = x xor (x shl 5)
            seed = x
            val white = x * (1f / 2147483648f)
            b0 = 0.99765f * b0 + white * 0.0990460f
            b1 = 0.96300f * b1 + white * 0.2965164f
            b2 = 0.57000f * b2 + white * 1.0526913f
            return b0 + b1 + b2 + white * 0.1848f
        }

        /** 往 [a] 的前 [frames] 帧（交错立体声）上加底噪，左右一样。 */
        fun add(a: FloatArray, frames: Int) {
            val g = gain
            if (g == 0f) return
            for (i in 0 until frames) {
                val v = raw() * g
                a[2 * i] += v
                a[2 * i + 1] += v
            }
        }
    }

    // ---- 状态

    /** 处理器此刻的状态（见 [Engine.procTele]）；没在运行时为空。和 [stop] 互斥。 */
    @Synchronized
    fun tele(): FloatArray? = if (proc != 0L) Engine.procTele(proc) else null

    /** 有没有麦克风的声音在处理（位置图要不要动）。 */
    val active: Boolean get() = running && !quiet && (cap != null || test)

    /** 返听此刻的状态：off / on / speaker（开着但没插耳机，不出声）/ blocked（麦克风屏蔽着，没有声音）。 */
    private fun monitorState(): String = when {
        !monitor -> "off"
        running && quiet -> "blocked"
        headphones || monitorForce -> "on"
        else -> "speaker"
    }

    /** 返听真的在出声（雨声由谁放要看它）。 */
    val monitoring: Boolean get() = running && !quiet && monitor && (headphones || monitorForce)

    private fun ms(v: Float): Double = if (v.isFinite()) (Math.round(v * 10.0) / 10.0) else -1.0

    /** `poll` 回复里的 `mic` 一项。 */
    fun status(): JSONObject {
        val o = JSONObject()
        // running = 在拦截麦克风；send = 主播模式开着（送处理后的声音）；block = 屏蔽着（只送底噪）
        o.put("running", running)
        o.put("send", running && send)
        o.put("block", running && block)
        o.put("monitor", monitor)
        o.put("mon_state", monitorState())
        o.put("keep", keep)
        o.put("noise", noiseDb.toDouble())
        if (!running) return o
        val inj = inject
        val mon = monitorOut
        o.put("capturing", cap != null || (test && !quiet))
        o.put("how", if (test) "测试信号" else capHow)
        o.put("cap_silenced", capSilenced)
        o.put(
            "victims",
            JSONArray().apply {
                for (v in victims) put(JSONObject().put("uid", v.uid).put("pkg", v.pkg).put("src", v.source).put("silenced", v.silenced).put("routed", v.routed))
            },
        )
        // 延迟各段（毫秒，量不到时 -1）：采集（麦克风到我们手里）、缓冲（注入输出流里攒着的）、管道（remote submix，系统的）、
        // 返听的缓冲和设备
        o.put("lag_cap", ms(lagCapMs))
        o.put("lag_buf", ms(inj?.bufMs ?: Float.NaN))
        o.put("lag_pipe", ms(inj?.devMs ?: Float.NaN))
        o.put("mon_buf", ms(mon?.bufMs ?: Float.NaN))
        o.put("mon_dev", ms(mon?.devMs ?: Float.NaN))
        o.put("engine", engineLatencyMs.toDouble())
        o.put("start_ms", ms(startMs))
        o.put("underruns", inj?.underruns ?: 0)
        o.put("mon_underruns", mon?.underruns ?: 0)
        o.put("drops", inj?.liveDrops ?: 0)
        o.put("note", note)
        return o
    }

    /** 每秒一行的统计（标准输出模式）。 */
    fun statLine(cpu: Float, peakIn: Float, peakOut: Float): String {
        val inj = inject
        val mon = monitorOut
        return String.format(
            Locale.ROOT,
            "in=%.3f out=%.3f send=%b block=%b cap=%s how=%s victims=%d lag_cap=%.1f buf=%.1f pipe=%.1f target=%.1f trim=%.0f reserve=%.0f under=%d drops=%d over=%d mon=%s mon_buf=%.1f mon_dev=%.1f mon_under=%d start=%.0f cpu=%.1f",
            peakIn, peakOut, send, block, cap != null || (test && !quiet), capHow.replace(' ', '_').ifEmpty { "-" }, victims.size, lagCapMs, inj?.bufMs ?: Float.NaN,
            inj?.devMs ?: Float.NaN, inj?.targetMs ?: 0f, inj?.trimPpm ?: 0f, inj?.reserveMs ?: 0f, inj?.underruns ?: 0, inj?.liveDrops ?: 0, inj?.overflows ?: 0,
            monitorState(), mon?.bufMs ?: Float.NaN, mon?.devMs ?: Float.NaN, mon?.underruns ?: 0, startMs, cpu,
        )
    }
}
