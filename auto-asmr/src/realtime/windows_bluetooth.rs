//! Windows 经典蓝牙声卡在 PnP 树中的 A2DP（立体声）和 HFP（通话）端点。

use cpal::traits::DeviceTrait;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Profile {
    Stereo,
    HandsFree,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct BluetoothEndpoint {
    pub(super) address: String,
    pub(super) profile: Profile,
}

const CR_SUCCESS: u32 = 0;
const MAX_DEVICE_ID_LEN: usize = 200;

#[link(name = "cfgmgr32")]
unsafe extern "system" {
    fn CM_Locate_DevNodeW(node: *mut u32, instance_id: *mut u16, flags: u32) -> u32;
    fn CM_Get_Parent(parent: *mut u32, node: u32, flags: u32) -> u32;
    fn CM_Get_Device_IDW(node: u32, buffer: *mut u16, length: u32, flags: u32) -> u32;
}

fn parent_id(node: &mut u32) -> Option<String> {
    let mut parent = 0;
    let mut instance_id = [0; MAX_DEVICE_ID_LEN];
    // 两个函数对当前 devnode 只读。输出指针指向栈上的变量，长度以 UTF-16 码元为单位。
    unsafe {
        if CM_Get_Parent(&mut parent, *node, 0) != CR_SUCCESS
            || CM_Get_Device_IDW(parent, instance_id.as_mut_ptr(), instance_id.len() as u32, 0) != CR_SUCCESS
        {
            return None;
        }
    }
    *node = parent;
    let end = instance_id.iter().position(|&c| c == 0)?;
    String::from_utf16(&instance_id[..end]).ok()
}

pub(super) fn endpoint(device: &cpal::Device) -> Option<BluetoothEndpoint> {
    let id = device.id().ok()?;
    if id.host() != cpal::HostId::Wasapi {
        return None;
    }
    let mut instance_id: Vec<u16> = r"SWD\MMDEVAPI\".encode_utf16().chain(id.id().encode_utf16()).chain([0]).collect();
    let mut node = 0;
    // devnode id 是上面构造的 NUL 结尾 UTF-16 字符串。标志 0 只查找当前存在的设备。
    if unsafe { CM_Locate_DevNodeW(&mut node, instance_id.as_mut_ptr(), 0) } != CR_SUCCESS {
        return None;
    }
    let parent = parent_id(&mut node)?.to_ascii_uppercase();
    // 通话端点先挂在 BTHHFENUM 音频节点下，其父节点才是连接到耳机的蓝牙服务。
    let service = if parent.starts_with(r"BTHHFENUM\") {
        parent_id(&mut node)?.to_ascii_uppercase()
    } else {
        parent
    };
    parse_service(&service)
}

fn parse_service(instance_id: &str) -> Option<BluetoothEndpoint> {
    let (service, instance) = instance_id.strip_prefix(r"BTHENUM\")?.split_once('\\')?;
    let (uuid, _) = service.strip_prefix('{')?.split_once('}')?;
    let profile = match uuid {
        "0000110B-0000-1000-8000-00805F9B34FB" => Profile::Stereo,
        "0000111E-0000-1000-8000-00805F9B34FB" | "00001108-0000-1000-8000-00805F9B34FB" => Profile::HandsFree,
        _ => return None,
    };
    // 服务实例的末尾包含远端设备的蓝牙地址，两种模式使用同一个地址。
    let (_, remote) = instance.rsplit_once('&')?;
    let (address, _) = remote.split_once('_')?;
    if address.len() != 12 || !address.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(BluetoothEndpoint { address: address.to_owned(), profile })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_headset_profiles_share_the_bluetooth_address() {
        let stereo = parse_service(r"BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}_VID&000105D6_PID&000A\7&12FDD447&0&001122334455_C00000000").unwrap();
        let hands_free = parse_service(r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_VID&000105D6_PID&000A\7&12FDD447&0&001122334455_C00000000").unwrap();
        assert_eq!(stereo.profile, Profile::Stereo);
        assert_eq!(hands_free.profile, Profile::HandsFree);
        assert_eq!(stereo.address, "001122334455");
        assert_eq!(stereo.address, hands_free.address);
        assert!(parse_service(r"BTHENUM\{0000110E-0000-1000-8000-00805F9B34FB}\7&12FDD447&0&001122334455_C00000000").is_none());
        assert!(parse_service(r"BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}\7&12FDD447&0&INVALID_C00000000").is_none());
    }
}
