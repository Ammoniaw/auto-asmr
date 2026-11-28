package io.github.nasuiyile.autoasmr.global.server

import android.annotation.SuppressLint
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTimestamp
import android.os.Build
import java.util.Locale
import kotlin.math.abs
import kotlin.math.sqrt

/**
 * 测主播模式用的"别的 App"：录 N 秒麦克风，每 250 ms 打印一行——有没有被系统静音（几个 App 同时录音时系统只让
 * 一部分录到声音）、实际录的是哪个设备（25 = remote submix，也就是被主播模式换成了处理后的声音）、电平、
 * 中间有没有断（连着一串全零的样本：主播模式送出去的声音里一直垫着底噪，全零只可能是没送上）。
 *
 * 服务进程用 `mic start test=1` 时不录真麦克风，改成每秒送一个短音，并打印每个短音"采到"的时刻（`click cap_ns=`）；
 * 这里打印每个短音被录到的时刻（`onset cap_ns=`，同一个时钟），两者相减就是主播模式多出来的延迟。
 *
 * ```
 * CLASSPATH=<apk> app_process /system/bin io.github.nasuiyile.autoasmr.global.server.MicProbe [秒数] [选项…]
 * ```
 * 选项：`src=N` 录音源（默认 1 = MIC；7 = 语音通话，5 = 摄像，6 = 语音识别，9 = 不处理，10 = 低延迟演唱；
 * 1998 = FM 收音、8 = remote submix、1997 = 回声参考，这几个是"虚拟"的，不参与同时录音的排队）、
 * `dev=mic|submix|<类型号>` 指定录音设备、`ch=2` 立体声、`pkg=<包名>`（用 run-as 以某个 App 的身份跑时要给）、
 * `label=<名字>`（打印在每行前面）。
 *
 * 身份：直接用 adb 跑是 shell（和 Shizuku 的 adb 模式同一个 UID，服务进程不拦自己这个 UID 时要换一个身份）；
 * `su 0` 是 root；`run-as <可调试的 App> … pkg=<包名>` 是普通 App。
 */
@SuppressLint("MissingPermission")
object MicProbe {
    private const val SR = 48_000

    @JvmStatic
    fun main(args: Array<String>) {
        val seconds = args.firstOrNull()?.toDoubleOrNull() ?: 5.0
        val opts = args.drop(if (args.firstOrNull()?.toDoubleOrNull() != null) 1 else 0)
        fun opt(name: String): String? = opts.firstOrNull { it.startsWith("$name=") }?.substringAfter('=')
        val source = opt("src")?.toIntOrNull() ?: 1
        val channels = if (opt("ch") == "2") 2 else 1
        val label = opt("label") ?: "probe"
        opt("pkg")?.let { ProcessEnv.packageOverride = it }
        println("[$label] uid=${android.os.Process.myUid()} src=$source ch=$channels " + ProcessEnv.apply())

        val rec = try {
            build(source, channels, opt("dev"))
        } catch (e: Throwable) {
            println("[$label] 建不起来：${HiddenAudio.describe(e)}")
            kotlin.system.exitProcess(1)
        }
        if (rec.state != AudioRecord.STATE_INITIALIZED) {
            println("[$label] 录音初始化失败")
            kotlin.system.exitProcess(1)
        }
        val startNs = System.nanoTime()
        rec.startRecording()
        println("[$label] startRecording 用了 ${(System.nanoTime() - startNs) / 1_000_000} ms，缓冲 ${rec.bufferSizeInFrames} 帧")

        val block = SR / 100
        val buf = FloatArray(block * channels)
        val ts = AudioTimestamp()
        var frames = 0L
        var firstData = -1L
        var firstSound = -1L
        var firstLoud = -1L
        // 这 250 ms 里的统计
        var peak = 0f
        var sum = 0.0
        var count = 0
        var zeroRuns = 0
        var zeroRun = 0
        var totalZeroRuns = 0
        var quiet = SR.toLong()
        var next = startNs + 250_000_000L
        val end = startNs + (seconds * 1e9).toLong()
        while (System.nanoTime() < end) {
            val n = rec.read(buf, 0, buf.size, AudioRecord.READ_BLOCKING)
            if (n <= 0) {
                println("[$label] read=$n")
                Thread.sleep(20)
                continue
            }
            val now = System.nanoTime()
            if (firstData < 0) firstData = now
            val got = n / channels
            for (i in 0 until got) {
                var a = 0f
                for (c in 0 until channels) a = maxOf(a, abs(buf[i * channels + c]))
                if (a > 0f && firstSound < 0) firstSound = now
                // 连着 16 帧以上全零算断了一次（真的声音、垫着的底噪都不会这样）
                if (a == 0f) {
                    zeroRun++
                    if (zeroRun == 16 && firstSound >= 0) zeroRuns++
                } else {
                    zeroRun = 0
                }
                if (a > peak) peak = a
                sum += a.toDouble() * a
                count++
                // 一个声音的开头：静了 ≥ 0.2 秒之后第一个超过 0.05 的样本
                if (a < 0.02f) {
                    quiet++
                } else {
                    if (a > 0.05f && quiet >= SR / 5) {
                        val frame = frames + i
                        val cap = if (rec.getTimestamp(ts, AudioTimestamp.TIMEBASE_MONOTONIC) == AudioRecord.SUCCESS) {
                            ts.nanoTime + (frame - ts.framePosition) * 1_000_000_000L / SR
                        } else {
                            -1L
                        }
                        println("[$label] onset cap_ns=$cap read_ns=$now")
                    }
                    if (a > 0.05f) {
                        quiet = 0
                        if (firstLoud < 0) firstLoud = now
                    }
                }
            }
            frames += got
            if (now >= next) {
                next += 250_000_000L
                val silenced = runCatching { rec.activeRecordingConfiguration?.isClientSilenced }.getOrNull()
                println(
                    String.format(
                        Locale.ROOT, "[%s] t=%.2f silenced=%s dev=%s peak=%.4f rms=%.5f zero_runs=%d",
                        label, (now - startNs) / 1e9, silenced, rec.routedDevice?.type, peak, sqrt(sum / maxOf(1, count)), zeroRuns,
                    ),
                )
                totalZeroRuns += zeroRuns
                peak = 0f; sum = 0.0; count = 0; zeroRuns = 0
            }
        }
        rec.stop()
        rec.release()
        println(
            "[$label] 结束：第一块数据 ${if (firstData < 0) "没有" else "${(firstData - startNs) / 1_000_000} ms"}，" +
                "第一个非零样本 ${if (firstSound < 0) "没有" else "${(firstSound - startNs) / 1_000_000} ms"}，" +
                "第一个超过 0.05 的样本（人声）${if (firstLoud < 0) "没有" else "${(firstLoud - startNs) / 1_000_000} ms"}，全零的段 $totalZeroRuns 次",
        )
        System.out.flush()
        kotlin.system.exitProcess(0)
    }

    private fun build(source: Int, channels: Int, dev: String?): AudioRecord {
        val fmt = AudioFormat.Builder().setSampleRate(SR).setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
            .setChannelMask(if (channels == 2) AudioFormat.CHANNEL_IN_STEREO else AudioFormat.CHANNEL_IN_MONO).build()
        val b = AudioRecord.Builder().setAudioFormat(fmt)
        if (source in HiddenAudio.VIRTUAL_SOURCES) HiddenAudio.setInternalSource(b, source) else b.setAudioSource(source)
        if (Build.VERSION.SDK_INT >= 31) b.setContext(ProcessEnv.context())
        val rec = b.build()
        if (dev != null) {
            val type = when (dev) {
                "mic" -> AudioDeviceInfo.TYPE_BUILTIN_MIC
                "submix" -> AudioDeviceInfo.TYPE_REMOTE_SUBMIX
                else -> dev.toInt()
            }
            val d = HiddenAudio.devices(AudioManager.GET_DEVICES_INPUTS).firstOrNull { it.type == type }
            println("setPreferredDevice(${d?.type} ${d?.address}) = ${d?.let { rec.setPreferredDevice(it) }}")
        }
        return rec
    }
}
