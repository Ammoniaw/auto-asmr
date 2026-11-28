// 全局模式服务进程（global/server/Engine.kt）调用的 JNI 函数：把 Rust 层的 C 接口（asmr_core.h）原样转过去，
// 编成 libasmrglobal.so。只有服务进程加载它（处理声音、放雨声）；App 进程用的是 libasmrhook.so（NativeHook）。
#include <jni.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#include "asmr_core.h"

#define JNI_FN(name) Java_io_github_nasuiyile_autoasmr_global_server_Engine_##name

JNIEXPORT jint JNICALL JNI_FN(provideData)(JNIEnv *env, jclass cls, jbyteArray ku100, jbyteArray pinna) {
    (void)cls;
    jsize kl = (*env)->GetArrayLength(env, ku100), pl = (*env)->GetArrayLength(env, pinna);
    jbyte *k = (*env)->GetByteArrayElements(env, ku100, NULL);
    jbyte *p = (*env)->GetByteArrayElements(env, pinna, NULL);
    int r = asmr_provide_data((const uint8_t *)k, (size_t)kl, (const uint8_t *)p, (size_t)pl);
    (*env)->ReleaseByteArrayElements(env, ku100, k, JNI_ABORT);
    (*env)->ReleaseByteArrayElements(env, pinna, p, JNI_ABORT);
    return r;
}

JNIEXPORT jint JNICALL JNI_FN(initEngine)(JNIEnv *env, jclass cls) {
    (void)env, (void)cls;
    return asmr_init();
}

JNIEXPORT jlong JNICALL JNI_FN(procNew)(JNIEnv *env, jclass cls, jint sampleRate, jint channels) {
    (void)env, (void)cls;
    return (jlong)(intptr_t)asmr_proc_new(sampleRate, channels);
}

JNIEXPORT jlong JNICALL JNI_FN(procNewMic)(JNIEnv *env, jclass cls, jint sampleRate) {
    (void)env, (void)cls;
    return (jlong)(intptr_t)asmr_proc_new_mic(sampleRate);
}

JNIEXPORT void JNICALL JNI_FN(procFree)(JNIEnv *env, jclass cls, jlong p) {
    (void)env, (void)cls;
    asmr_proc_free((AsmrProcessor *)(intptr_t)p);
}

// 原地处理交错立体声 float；返回 -1 表示出过错（之后 Rust 那边一律直通）
JNIEXPORT jint JNICALL JNI_FN(procProcess)(JNIEnv *env, jclass cls, jlong p, jfloatArray data, jint frames) {
    (void)cls;
    float *d = (*env)->GetPrimitiveArrayCritical(env, data, NULL);
    if (d == NULL) return -1;
    int r = asmr_proc_process((AsmrProcessor *)(intptr_t)p, d, frames);
    (*env)->ReleasePrimitiveArrayCritical(env, data, d, 0);
    return r;
}

JNIEXPORT jfloat JNICALL JNI_FN(procLatencyMs)(JNIEnv *env, jclass cls, jlong p) {
    (void)env, (void)cls;
    return asmr_proc_latency_ms((const AsmrProcessor *)(intptr_t)p);
}

JNIEXPORT void JNICALL JNI_FN(setDry)(JNIEnv *env, jclass cls, jboolean dry) {
    (void)env, (void)cls;
    asmr_set_dry(dry ? 1 : 0);
}

JNIEXPORT jint JNICALL JNI_FN(setStyle)(JNIEnv *env, jclass cls, jint style) {
    (void)env, (void)cls;
    return asmr_set_style(style);
}

static jint with_utf(JNIEnv *env, jstring s, int (*fn)(const char *)) {
    const char *c = (*env)->GetStringUTFChars(env, s, NULL);
    if (c == NULL) return -1;
    int r = fn(c);
    (*env)->ReleaseStringUTFChars(env, s, c);
    return r;
}

JNIEXPORT jint JNICALL JNI_FN(action)(JNIEnv *env, jclass cls, jstring name) {
    (void)cls;
    return with_utf(env, name, asmr_action);
}

JNIEXPORT jint JNICALL JNI_FN(loadConfig)(JNIEnv *env, jclass cls, jstring text) {
    (void)cls;
    return with_utf(env, text, asmr_load_config);
}

JNIEXPORT jstring JNICALL JNI_FN(lastError)(JNIEnv *env, jclass cls) {
    (void)cls;
    char buf[1024];
    if (asmr_last_error(buf, sizeof buf) <= 0) return NULL;
    return (*env)->NewStringUTF(env, buf);
}

// ---- 参数（App 推过来的 RON、读回 JSON 看背景音音量）

static jstring take_string(JNIEnv *env, int (*get)(char *, size_t)) {
    int n = get(NULL, 0);
    if (n < 0) return NULL; // 出错：Kotlin 拿到 null，原因用 lastError() 取
    char *buf = malloc((size_t)n + 1);
    if (!buf) return (*env)->NewStringUTF(env, "");
    get(buf, (size_t)n + 1);
    jstring s = (*env)->NewStringUTF(env, buf);
    free(buf);
    return s;
}

JNIEXPORT jstring JNICALL JNI_FN(getParamsJson)(JNIEnv *env, jclass cls) {
    (void)cls;
    return take_string(env, asmr_get_params_json);
}

JNIEXPORT jint JNICALL JNI_FN(setParamsRon)(JNIEnv *env, jclass cls, jstring ron) {
    (void)cls;
    return with_utf(env, ron, asmr_set_params_ron);
}

// ---- 服务进程：处理器状态、背景雨声

/// 处理器此刻的状态（11 个数，含义见 asmr_core.h 的 asmr_tele_read）。调用方保证处理器还没释放。
JNIEXPORT jfloatArray JNICALL JNI_FN(procTele)(JNIEnv *env, jclass cls, jlong p) {
    (void)cls;
    float out[11] = {0};
    const AsmrTele *t = asmr_proc_tele((const AsmrProcessor *)(intptr_t)p);
    if (t) asmr_tele_read(t, out);
    jfloatArray a = (*env)->NewFloatArray(env, 11);
    if (a) (*env)->SetFloatArrayRegion(env, a, 0, 11, out);
    return a;
}

// ---- 输出节拍（rust/src/pace.rs）

JNIEXPORT jlong JNICALL JNI_FN(paceNew)(JNIEnv *env, jclass cls) {
    (void)env, (void)cls;
    return (jlong)(intptr_t)asmr_pace_new();
}

JNIEXPORT jlong JNICALL JNI_FN(paceNewWith)(JNIEnv *env, jclass cls, jfloat extraMs, jfloat dropMs) {
    (void)env, (void)cls;
    return (jlong)(intptr_t)asmr_pace_new_with(extraMs, dropMs);
}

JNIEXPORT void JNICALL JNI_FN(paceFree)(JNIEnv *env, jclass cls, jlong p) {
    (void)env, (void)cls;
    asmr_pace_free((AsmrPacer *)(intptr_t)p);
}

JNIEXPORT jint JNICALL JNI_FN(paceBegin)(JNIEnv *env, jclass cls, jlong p, jint first) {
    (void)env, (void)cls;
    return asmr_pace_begin((AsmrPacer *)(intptr_t)p, first);
}

JNIEXPORT void JNICALL JNI_FN(paceResync)(JNIEnv *env, jclass cls, jlong p, jint frames) {
    (void)env, (void)cls;
    asmr_pace_resync((AsmrPacer *)(intptr_t)p, frames);
}

JNIEXPORT jint JNICALL JNI_FN(paceStartFill)(JNIEnv *env, jclass cls, jlong p) {
    (void)env, (void)cls;
    return asmr_pace_start_fill((const AsmrPacer *)(intptr_t)p);
}

// data 里的 frames 帧 → out（要写进输出流的帧），返回帧数；0 = 这一块丢掉
JNIEXPORT jint JNICALL JNI_FN(pacePush)(JNIEnv *env, jclass cls, jlong p, jfloatArray data, jint frames, jint fill, jint underruns,
                                        jfloatArray out) {
    (void)cls;
    jsize in_len = (*env)->GetArrayLength(env, data), out_len = (*env)->GetArrayLength(env, out);
    if (frames <= 0 || frames * 2 > in_len) return 0;
    float *o = (*env)->GetPrimitiveArrayCritical(env, out, NULL);
    if (o == NULL) return 0;
    float *d = (*env)->GetPrimitiveArrayCritical(env, data, NULL);
    int m = 0;
    if (d != NULL) {
        m = asmr_pace_push((AsmrPacer *)(intptr_t)p, d, frames, fill, underruns, o, out_len / 2);
        (*env)->ReleasePrimitiveArrayCritical(env, data, d, JNI_ABORT);
    }
    (*env)->ReleasePrimitiveArrayCritical(env, out, o, 0);
    return m;
}

JNIEXPORT jfloatArray JNICALL JNI_FN(paceStats)(JNIEnv *env, jclass cls, jlong p) {
    (void)cls;
    float out[4] = {0};
    asmr_pace_stats((const AsmrPacer *)(intptr_t)p, out);
    jfloatArray a = (*env)->NewFloatArray(env, 4);
    if (a) (*env)->SetFloatArrayRegion(env, a, 0, 4, out);
    return a;
}

JNIEXPORT jlong JNICALL JNI_FN(rainNew)(JNIEnv *env, jclass cls) {
    (void)env, (void)cls;
    return (jlong)(intptr_t)asmr_rain_new();
}

JNIEXPORT void JNICALL JNI_FN(rainFree)(JNIEnv *env, jclass cls, jlong p) {
    (void)env, (void)cls;
    asmr_rain_free((void *)(intptr_t)p);
}

/// 生成 frames 帧 48 kHz 立体声：返回 1 = 还有声音，0 = 没声音了，-1 = 出错（写入静音）。
JNIEXPORT jint JNICALL JNI_FN(rainRender)(JNIEnv *env, jclass cls, jlong p, jfloatArray data, jint frames) {
    (void)cls;
    float *d = (*env)->GetPrimitiveArrayCritical(env, data, NULL);
    if (d == NULL) return -1;
    int r = asmr_rain_render((void *)(intptr_t)p, d, frames);
    (*env)->ReleasePrimitiveArrayCritical(env, data, d, 0);
    return r;
}

JNIEXPORT void JNICALL JNI_FN(rainSetOn)(JNIEnv *env, jclass cls, jlong p, jboolean on) {
    (void)env, (void)cls;
    asmr_rain_set_on((void *)(intptr_t)p, on ? 1 : 0);
}
