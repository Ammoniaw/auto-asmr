//! 音频引擎和桌面界面跨 Windows 会话共享位置和电平读数。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null_mut, NonNull};
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering};

use super::{controller, read_config_value, wide};
use crate::dsp::engine::Telemetry;

const NAME: &str = "Global\\auto-asmr-render-pose-v1";
const RENDER_ACCESS: &str =
    "D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GR;;;BU)(A;;GR;;;AC)(A;;GR;;;S-1-15-2-2)";
const MAX_AGE_MS: u64 = 600;
const PAGE_READWRITE: u32 = 0x04;
const MAP_WRITE: u32 = 0x02;
const MAP_READ: u32 = 0x04;

#[derive(Clone, Copy)]
pub struct RenderPose {
    pub az: f32,
    pub el: f32,
    pub r: f32,
    /// 两个立体声声源各自的方位、高度和距离。
    pub sources: Option<[[f32; 3]; 2]>,
}

#[repr(C)]
struct SharedFrame<const N: usize> {
    sequence: AtomicU64,
    stamp: AtomicU64,
    flags: AtomicU32,
    values: [AtomicU32; N],
}

impl<const N: usize> Default for SharedFrame<N> {
    fn default() -> Self {
        Self {
            sequence: AtomicU64::new(0),
            stamp: AtomicU64::new(0),
            flags: AtomicU32::new(0),
            values: [const { AtomicU32::new(0) }; N],
        }
    }
}

impl<const N: usize> SharedFrame<N> {
    fn publish(&self, flags: u32, values: [u32; N], now: u64) {
        let seq = self.sequence.load(Ordering::Relaxed);
        if seq % 2 != 0
            || self
                .sequence
                .compare_exchange(
                    seq,
                    seq.wrapping_add(1),
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                )
                .is_err()
        {
            return;
        }
        for (slot, value) in self.values.iter().zip(values) {
            slot.store(value, Ordering::Relaxed);
        }
        self.flags.store(flags, Ordering::Relaxed);
        self.stamp.store(now, Ordering::Relaxed);
        self.sequence.store(seq.wrapping_add(2), Ordering::Release);
    }

    fn read(&self, previous: &mut u64, now: u64) -> Option<(u32, [u32; N])> {
        let start = self.sequence.load(Ordering::Acquire);
        if start == *previous || start % 2 != 0 {
            return None;
        }
        let stamp = self.stamp.load(Ordering::Relaxed);
        let flags = self.flags.load(Ordering::Relaxed);
        let values = self
            .values
            .each_ref()
            .map(|value| value.load(Ordering::Relaxed));
        fence(Ordering::Acquire);
        if self.sequence.load(Ordering::Relaxed) != start || now.abs_diff(stamp) > MAX_AGE_MS {
            return None;
        }
        *previous = start;
        Some((flags, values))
    }
}

#[repr(C)]
struct SecurityAttributes {
    size: u32,
    descriptor: *mut c_void,
    inherit: i32,
}

#[link(name = "advapi32")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        revision: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileMappingW(
        file: isize,
        attributes: *const SecurityAttributes,
        protection: u32,
        size_high: u32,
        size_low: u32,
        name: *const u16,
    ) -> isize;
    fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> isize;
    fn MapViewOfFile(
        mapping: isize,
        access: u32,
        offset_high: u32,
        offset_low: u32,
        bytes: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(address: *const c_void) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn LocalFree(ptr: *mut c_void) -> *mut c_void;
    fn GetTickCount64() -> u64;
}

struct Mapping<const N: usize> {
    handle: isize,
    view: NonNull<SharedFrame<N>>,
}

impl<const N: usize> Mapping<N> {
    fn from_handle(handle: isize, access: u32) -> Option<Self> {
        if handle == 0 {
            return None;
        }
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, size_of::<SharedFrame<N>>()) };
        let Some(view) = NonNull::new(view.cast()) else {
            unsafe { CloseHandle(handle) };
            return None;
        };
        // Keep the handle open so that the mapping remains discoverable by name.
        Some(Self { handle, view })
    }

    fn state(&self) -> &SharedFrame<N> {
        // The paging-file mapping is page aligned, zero initialized, and shared only through atomics.
        unsafe { self.view.as_ref() }
    }

    fn create(name: &str, access: &str) -> Option<Self> {
        let name = wide(name);
        let sddl = wide(access);
        let mut descriptor = null_mut();
        let handle = unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return None;
            }
            let attrs = SecurityAttributes {
                size: size_of::<SecurityAttributes>() as u32,
                descriptor,
                inherit: 0,
            };
            let handle = CreateFileMappingW(
                -1,
                &attrs,
                PAGE_READWRITE,
                0,
                size_of::<SharedFrame<N>>() as u32,
                name.as_ptr(),
            );
            LocalFree(descriptor);
            handle
        };
        Self::from_handle(handle, MAP_WRITE)
    }

    fn read(name: &str) -> Option<(u32, [u32; N])> {
        let name = wide(name);
        let handle = unsafe { OpenFileMappingW(MAP_READ, 0, name.as_ptr()) };
        let mapping = Self::from_handle(handle, MAP_READ)?;
        mapping.state().read(&mut 0, unsafe { GetTickCount64() })
    }
}

impl<const N: usize> Drop for Mapping<N> {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.view.as_ptr().cast());
            CloseHandle(self.handle);
        }
    }
}

pub struct RenderPoseWriter(Mapping<9>);

impl RenderPoseWriter {
    pub fn open() -> Option<Self> {
        Self::open_named(NAME)
    }

    fn open_named(name: &str) -> Option<Self> {
        Mapping::create(name, RENDER_ACCESS).map(Self)
    }

    pub fn publish(&mut self, pose: RenderPose) {
        self.publish_at(pose, unsafe { GetTickCount64() });
    }

    fn publish_at(&mut self, pose: RenderPose, now: u64) {
        let [left, right] = pose.sources.unwrap_or_default();
        let [az, el, r] = [pose.az, pose.el, pose.r];
        let values = [
            az, el, r, left[0], left[1], left[2], right[0], right[1], right[2],
        ];
        self.0.state().publish(
            u32::from(pose.sources.is_some()),
            values.map(f32::to_bits),
            now,
        );
    }
}

pub fn read_render_pose() -> Option<RenderPose> {
    read_pose_named(NAME)
}

fn read_pose_named(name: &str) -> Option<RenderPose> {
    let (stereo, values) = Mapping::<9>::read(name)?;
    let coordinates = values.map(f32::from_bits);
    if !coordinates.iter().all(|value| value.is_finite()) {
        return None;
    }
    let [az, el, r, la, le, lr, ra, re, rr] = coordinates;
    Some(RenderPose {
        az,
        el,
        r,
        sources: (stereo != 0).then_some([[la, le, lr], [ra, re, rr]]),
    })
}

const TELEMETRY_VALUES: usize = 24;
const TELEMETRY_DRY: u32 = 1;
const TELEMETRY_PAIR: u32 = 2;

#[derive(Clone, Copy)]
pub struct ApoTelemetry {
    pub telemetry: Telemetry,
    pub voices: Option<[[f32; 4]; 2]>,
    pub latency_ms: f32,
    pub dry: bool,
}

impl ApoTelemetry {
    fn publish(self, frame: &SharedFrame<TELEMETRY_VALUES>, now: u64) {
        let Telemetry {
            az,
            el,
            r,
            closeness,
            act,
            in_db,
            out_db,
            gr_db,
            level_gain_db,
            depth_cm,
            n_moves,
            n_sways,
            n_tops,
            n_updowns,
            n_strokes,
        } = self.telemetry;
        let [[a, b, c, d], [e, f, g, h]] = self.voices.unwrap_or_default();
        let samples = [
            az,
            el,
            r,
            closeness,
            act,
            in_db,
            out_db,
            gr_db,
            level_gain_db,
            depth_cm,
            self.latency_ms,
            a,
            b,
            c,
            d,
            e,
            f,
            g,
            h,
        ];
        let mut values = [0; TELEMETRY_VALUES];
        values[..19].copy_from_slice(&samples.map(f32::to_bits));
        values[19..].copy_from_slice(&[n_moves, n_sways, n_tops, n_updowns, n_strokes]);
        let flags =
            u32::from(self.dry) * TELEMETRY_DRY | u32::from(self.voices.is_some()) * TELEMETRY_PAIR;
        frame.publish(flags, values, now);
    }

    fn decode((flags, values): (u32, [u32; TELEMETRY_VALUES])) -> Option<Self> {
        let samples: [f32; 19] = std::array::from_fn(|i| f32::from_bits(values[i]));
        if !samples.iter().all(|value| value.is_finite()) {
            return None;
        }
        let [az, el, r, closeness, act, in_db, out_db, gr_db, level_gain_db, depth_cm, latency_ms, a, b, c, d, e, f, g, h] =
            samples;
        Some(Self {
            telemetry: Telemetry {
                az,
                el,
                r,
                closeness,
                act,
                in_db,
                out_db,
                gr_db,
                level_gain_db,
                depth_cm,
                n_moves: values[19],
                n_sways: values[20],
                n_tops: values[21],
                n_updowns: values[22],
                n_strokes: values[23],
            },
            voices: (flags & TELEMETRY_PAIR != 0).then_some([[a, b, c, d], [e, f, g, h]]),
            latency_ms,
            dry: flags & TELEMETRY_DRY != 0,
        })
    }
}

pub type CaptureTelemetry = ApoTelemetry;

/// 回调在进程内只写原子量，工作线程再把新读数复制到跨会话共享内存。
#[derive(Default)]
pub struct ApoTelemetryExchange(SharedFrame<TELEMETRY_VALUES>);

impl ApoTelemetryExchange {
    pub fn store(&self, telemetry: ApoTelemetry) {
        telemetry.publish(&self.0, 0);
    }

    pub fn load(&self, previous: &mut u64) -> Option<ApoTelemetry> {
        self.0.read(previous, 0).and_then(ApoTelemetry::decode)
    }
}

#[derive(Default)]
struct TelemetryWriter {
    controller: Option<(u32, u64)>,
    mapping: Option<Mapping<TELEMETRY_VALUES>>,
}

impl TelemetryWriter {
    fn publish(
        &mut self,
        controller: Option<(u32, u64)>,
        registry_path: &str,
        mapping_name: fn(u32, u64) -> String,
        telemetry: ApoTelemetry,
    ) {
        if self.controller != controller {
            self.mapping = None;
            self.controller = controller;
        }
        let Some((pid, created)) = controller else {
            return;
        };
        if self.mapping.is_none() {
            let Some(sid) = read_config_value(registry_path, "ControllerSid") else {
                return;
            };
            if !sid.starts_with("S-1-")
                || !sid[4..].bytes().all(|c| c.is_ascii_digit() || c == b'-')
            {
                return;
            }
            // 只允许负责当前效果的用户读取电平。
            let access = format!("D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GR;;;{sid})");
            self.mapping = Mapping::create(&mapping_name(pid, created), &access);
        }
        if let Some(mapping) = &self.mapping {
            telemetry.publish(mapping.state(), unsafe { GetTickCount64() });
        }
    }
}

#[derive(Default)]
pub struct CaptureTelemetryWriter(TelemetryWriter);

impl CaptureTelemetryWriter {
    pub fn publish(&mut self, telemetry: CaptureTelemetry) {
        self.0.publish(
            controller::active_capture_controller(),
            "SOFTWARE\\auto-asmr\\APO\\Capture",
            capture_name,
            telemetry,
        );
    }
}

fn capture_name(pid: u32, created: u64) -> String {
    format!("Global\\auto-asmr-capture-telemetry-v1-{pid}-{created}")
}

#[derive(Clone, Copy)]
pub struct RenderTelemetry {
    pub telemetry: Telemetry,
    pub sources: Option<[[f32; 3]; 2]>,
    pub latency_ms: f32,
}

impl From<ApoTelemetry> for RenderTelemetry {
    fn from(snapshot: ApoTelemetry) -> Self {
        Self {
            telemetry: snapshot.telemetry,
            sources: snapshot
                .voices
                .map(|pair| pair.map(|[az, el, r, _]| [az, el, r])),
            latency_ms: snapshot.latency_ms,
        }
    }
}

#[derive(Default)]
pub struct RenderTelemetryWriter {
    telemetry: TelemetryWriter,
    pose: Option<RenderPoseWriter>,
}

impl RenderTelemetryWriter {
    pub fn publish(&mut self, snapshot: ApoTelemetry) {
        self.telemetry.publish(
            controller::active_render_controller(),
            "SOFTWARE\\auto-asmr\\APO\\Render",
            render_telemetry_name,
            snapshot,
        );

        // 旧版界面还从 v1 读取位置。
        let preview = RenderTelemetry::from(snapshot);
        let Telemetry { az, el, r, .. } = preview.telemetry;
        if r > 0.0 {
            if self.pose.is_none() {
                self.pose = RenderPoseWriter::open();
            }
            if let Some(writer) = &mut self.pose {
                writer.publish(RenderPose {
                    az,
                    el,
                    r,
                    sources: preview.sources,
                });
            }
        }
    }
}

fn render_telemetry_name(pid: u32, created: u64) -> String {
    format!("Global\\auto-asmr-render-telemetry-v2-{pid}-{created}")
}

pub fn read_render_telemetry() -> Option<RenderTelemetry> {
    let (pid, created) = controller::current_controller().ok()?;
    Mapping::read(&render_telemetry_name(pid, created))
        .and_then(ApoTelemetry::decode)
        .map(RenderTelemetry::from)
}

pub fn read_capture_telemetry() -> Option<CaptureTelemetry> {
    let (pid, created) = controller::current_controller().ok()?;
    Mapping::read(&capture_name(pid, created)).and_then(CaptureTelemetry::decode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pose_mapping_publishes_mono_stereo_and_expires_old_positions() {
        let name = format!("Local\\auto-asmr-render-pose-test-{}", std::process::id());
        let mut writer = RenderPoseWriter::open_named(&name).expect("create pose mapping");
        assert!(read_pose_named(&name).is_none());

        let mut pose = RenderPose {
            az: 270.0,
            el: 30.0,
            r: 0.2,
            sources: None,
        };
        writer.publish(pose);
        let read = read_pose_named(&name).expect("read mono pose");
        assert_eq!([read.az, read.el, read.r], [270.0, 30.0, 0.2]);
        assert!(read.sources.is_none());

        pose.sources = Some([[230.0, 30.0, 0.2], [310.0, 30.0, 0.2]]);
        writer.publish(pose);
        assert_eq!(
            read_pose_named(&name).expect("read stereo pose").sources,
            pose.sources
        );
        writer.publish_at(pose, 1);
        assert!(writer.0.state().read(&mut 0, MAX_AGE_MS + 2).is_none());
    }
}
