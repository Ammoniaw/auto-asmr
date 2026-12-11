//! Windows APO 的实时配置和监视读数。安装时授予桌面用户写入配置的权限。

use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};

mod controller;
mod pose;
pub use controller::{
    capture_controller_owned, controller_is_running, current_controller, set_controller_enabled,
};
pub use pose::{
    read_capture_telemetry, read_render_pose, read_render_telemetry, ApoTelemetry,
    ApoTelemetryExchange, CaptureTelemetry, CaptureTelemetryWriter, RenderPose, RenderPoseWriter,
    RenderTelemetry, RenderTelemetryWriter,
};

const LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
const SET_VALUE_64: u32 = 0x0002 | 0x0100;
const GET_STRING_64: u32 = 0x0000_0002 | 0x0001_0000;
const REG_SZ: u32 = 1;
const MAX_BYTES: usize = 256 * 1024;
const KEY: &str = "SOFTWARE\\auto-asmr\\APO\\RenderLive";
const VALUE: &str = "Config";

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        key: isize,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        value_type: *mut u32,
        data: *mut c_void,
        bytes: *mut u32,
    ) -> i32;
    fn RegOpenKeyExW(
        key: isize,
        subkey: *const u16,
        options: u32,
        access: u32,
        result: *mut isize,
    ) -> i32;
    fn RegSetValueExW(
        key: isize,
        value: *const u16,
        reserved: u32,
        value_type: u32,
        data: *const u8,
        bytes: u32,
    ) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn publish_render_config(text: &str) -> Result<(), String> {
    publish_config_value(KEY, VALUE, text)
}

pub fn publish_capture_config(text: &str) -> Result<(), String> {
    publish_config_value("SOFTWARE\\auto-asmr\\APO\\CaptureLive", VALUE, text)
}

fn publish_config_value(path: &str, name: &str, text: &str) -> Result<(), String> {
    let mut key = 0;
    let config = wide(text);
    let bytes = config.len() * 2;
    if bytes > MAX_BYTES || text.contains('\0') {
        return Err(
            "Windows APO configuration exceeds the limit or contains a NUL character".into(),
        );
    }
    let path = wide(path);
    let value = wide(name);
    let error = unsafe { RegOpenKeyExW(LOCAL_MACHINE, path.as_ptr(), 0, SET_VALUE_64, &mut key) };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error).to_string());
    }
    let error = unsafe {
        let result = RegSetValueExW(
            key,
            value.as_ptr(),
            0,
            REG_SZ,
            config.as_ptr().cast(),
            bytes as u32,
        );
        RegCloseKey(key);
        result
    };
    if error == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(error).to_string())
    }
}

pub fn read_render_config() -> Option<String> {
    read_config_value(KEY, VALUE)
}

pub fn read_capture_config() -> Option<String> {
    read_config_value("SOFTWARE\\auto-asmr\\APO\\CaptureLive", VALUE)
}

fn read_config_value(path: &str, name: &str) -> Option<String> {
    let path = wide(path);
    let value = wide(name);
    let mut bytes = 0;
    let error = unsafe {
        RegGetValueW(
            LOCAL_MACHINE,
            path.as_ptr(),
            value.as_ptr(),
            GET_STRING_64,
            null_mut(),
            null::<c_void>().cast_mut(),
            &mut bytes,
        )
    };
    if error != 0 || bytes == 0 || bytes as usize > MAX_BYTES || bytes % 2 != 0 {
        return None;
    }
    let mut config = vec![0_u16; bytes as usize / 2];
    let error = unsafe {
        RegGetValueW(
            LOCAL_MACHINE,
            path.as_ptr(),
            value.as_ptr(),
            GET_STRING_64,
            null_mut(),
            config.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if error != 0 || bytes % 2 != 0 {
        return None;
    }
    let text = config.get(..bytes as usize / 2)?.strip_suffix(&[0])?;
    String::from_utf16(text).ok()
}
