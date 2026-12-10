//! 音频引擎和桌面界面跨 Windows 会话共享位置读数。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null_mut, NonNull};
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering};

use super::wide;

const NAME: &str = "Global\\auto-asmr-render-pose-v1";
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
struct SharedPose {
    sequence: AtomicU64,
    stamp: AtomicU64,
    stereo: AtomicU32,
    coordinates: [AtomicU32; 9],
}

impl SharedPose {
    fn publish(&self, pose: RenderPose, now: u64) {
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
        let [left, right] = pose.sources.unwrap_or_default();
        for (slot, value) in self.coordinates.iter().zip(
            [pose.az, pose.el, pose.r]
                .into_iter()
                .chain(left)
                .chain(right),
        ) {
            slot.store(value.to_bits(), Ordering::Relaxed);
        }
        self.stereo
            .store(u32::from(pose.sources.is_some()), Ordering::Relaxed);
        self.stamp.store(now, Ordering::Relaxed);
        self.sequence.store(seq.wrapping_add(2), Ordering::Release);
    }

    fn read(&self, now: u64) -> Option<RenderPose> {
        let start = self.sequence.load(Ordering::Acquire);
        if start == 0 || start % 2 != 0 {
            return None;
        }
        let stamp = self.stamp.load(Ordering::Relaxed);
        let stereo = self.stereo.load(Ordering::Relaxed) != 0;
        let coords = self
            .coordinates
            .each_ref()
            .map(|value| f32::from_bits(value.load(Ordering::Relaxed)));
        fence(Ordering::Acquire);
        if self.sequence.load(Ordering::Relaxed) != start
            || now.abs_diff(stamp) > MAX_AGE_MS
            || !coords.iter().all(|value| value.is_finite())
        {
            return None;
        }
        let [az, el, r, la, le, lr, ra, re, rr] = coords;
        Some(RenderPose {
            az,
            el,
            r,
            sources: stereo.then_some([[la, le, lr], [ra, re, rr]]),
        })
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

struct Mapping {
    handle: isize,
    view: NonNull<SharedPose>,
}

impl Mapping {
    fn from_handle(handle: isize, access: u32) -> Option<Self> {
        if handle == 0 {
            return None;
        }
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, size_of::<SharedPose>()) };
        let Some(view) = NonNull::new(view.cast()) else {
            unsafe { CloseHandle(handle) };
            return None;
        };
        // Keep the handle open so that the mapping remains discoverable by name.
        Some(Self { handle, view })
    }

    fn state(&self) -> &SharedPose {
        // The paging-file mapping is page aligned, zero initialized, and shared only through atomics.
        unsafe { self.view.as_ref() }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.view.as_ptr().cast());
            CloseHandle(self.handle);
        }
    }
}

pub struct RenderPoseWriter(Mapping);

impl RenderPoseWriter {
    pub fn open() -> Option<Self> {
        Self::open_named(NAME)
    }

    fn open_named(name: &str) -> Option<Self> {
        let name = wide(name);
        // audiodg runs in session 0. Users and packaged desktop apps only need read access.
        let sddl = wide(
            "D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GR;;;BU)(A;;GR;;;AC)(A;;GR;;;S-1-15-2-2)",
        );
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
                size_of::<SharedPose>() as u32,
                name.as_ptr(),
            );
            LocalFree(descriptor);
            handle
        };
        Mapping::from_handle(handle, MAP_WRITE).map(Self)
    }

    pub fn publish(&mut self, pose: RenderPose) {
        self.0.state().publish(pose, unsafe { GetTickCount64() });
    }
}

pub fn read_render_pose() -> Option<RenderPose> {
    read_pose_named(NAME)
}

fn read_pose_named(name: &str) -> Option<RenderPose> {
    let name = wide(name);
    let handle = unsafe { OpenFileMappingW(MAP_READ, 0, name.as_ptr()) };
    let mapping = Mapping::from_handle(handle, MAP_READ)?;
    mapping.state().read(unsafe { GetTickCount64() })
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
        writer.0.state().publish(pose, 1);
        assert!(writer.0.state().read(MAX_AGE_MS + 2).is_none());
    }
}
