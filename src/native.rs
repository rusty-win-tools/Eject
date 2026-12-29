use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{File, OpenOptions},
    io,
    mem::offset_of,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, Properties::*},
    Foundation::DEVPROPKEY,
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Ioctl::*},
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn text(buffer: &[u16]) -> String {
    let n = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..n])
}

fn open_metadata(path: &str) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
}

fn ioctl(
    file: &File,
    code: u32,
    input: Option<&STORAGE_PROPERTY_QUERY>,
    output: &mut [u8],
) -> Result<usize> {
    let (data, len) = match input {
        Some(q) => (
            (q as *const STORAGE_PROPERTY_QUERY).cast(),
            size_of_val(q) as u32,
        ),
        None => (null(), 0),
    };
    let mut returned = 0;
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            code,
            data,
            len,
            output.as_mut_ptr().cast(),
            output.len() as u32,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error()).context("Windows storage query failed");
    }
    Ok(returned as usize)
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[derive(Clone, Copy)]
pub struct Probe {
    pub bus: i32,
    pub removable_medium: bool,
    pub hotplug: bool,
}

pub fn probe(interface: &str, expected: u32) -> Result<Probe> {
    ensure!(
        interface.starts_with(r"\\?\")
            && interface
                .to_ascii_lowercase()
                .ends_with("#{53f56307-b6bf-11d0-94f2-00a0c91efb8b}"),
        "Not a Windows disk interface"
    );
    let file = open_metadata(interface).context("Disk interface unavailable")?;
    let mut number = [0; size_of::<STORAGE_DEVICE_NUMBER>()];
    let n = ioctl(&file, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, &mut number)?;
    ensure!(
        n >= number.len()
            && word(&number, offset_of!(STORAGE_DEVICE_NUMBER, DeviceType)) == FILE_DEVICE_DISK
            && word(&number, offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber)) == expected,
        "Disk number changed or is ambiguous"
    );
    let q = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut descriptor = [0; 4096];
    let n = ioctl(
        &file,
        IOCTL_STORAGE_QUERY_PROPERTY,
        Some(&q),
        &mut descriptor,
    )?;
    ensure!(
        n >= offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType) + 4,
        "Incomplete disk descriptor"
    );
    let mut hotplug = [0; size_of::<STORAGE_HOTPLUG_INFO>()];
    let hot = ioctl(&file, IOCTL_STORAGE_GET_HOTPLUG_INFO, None, &mut hotplug).is_ok_and(|n| {
        n >= hotplug.len() && hotplug[offset_of!(STORAGE_HOTPLUG_INFO, DeviceHotplug)] != 0
    });
    Ok(Probe {
        bus: word(&descriptor, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType)) as i32,
        removable_medium: descriptor[offset_of!(STORAGE_DEVICE_DESCRIPTOR, RemovableMedia)] != 0,
        hotplug: hot,
    })
}

pub fn check_extent(volume: &str, expected: u32) -> Result<()> {
    ensure!(
        volume.starts_with(r"\\?\Volume{") && volume.ends_with("}\\"),
        "Invalid volume path"
    );
    let file = open_metadata(volume.trim_end_matches('\\')).context("Volume unavailable")?;
    let mut extent = [0; size_of::<VOLUME_DISK_EXTENTS>()];
    let n = ioctl(
        &file,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
        None,
        &mut extent,
    )?;
    ensure!(
        n >= extent.len()
            && word(&extent, 0) == 1
            && word(&extent, offset_of!(VOLUME_DISK_EXTENTS, Extents)) == expected,
        "Volume does not map to a single extent on the selected disk"
    );
    Ok(())
}

#[derive(Clone)]
pub struct FileSystem {
    pub label: String,
    pub format: String,
    pub total: u64,
    pub free: u64,
}

pub fn filesystem(volume: &str) -> Result<FileSystem> {
    let path = wide(volume);
    let mut label = [0; 261];
    let mut format = [0; 64];
    let mut total = 0;
    let mut free = 0;
    let ok = unsafe {
        GetVolumeInformationW(
            path.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            null_mut(),
            null_mut(),
            null_mut(),
            format.as_mut_ptr(),
            format.len() as u32,
        ) != 0
            && GetDiskFreeSpaceExW(path.as_ptr(), null_mut(), &mut total, &mut free) != 0
    };
    if !ok {
        return Err(io::Error::last_os_error()).context("Filesystem information unavailable");
    }
    Ok(FileSystem {
        label: text(&label),
        format: text(&format),
        total,
        free,
    })
}

fn cm(result: CONFIGRET, operation: &str) -> Result<()> {
    ensure!(
        result == CR_SUCCESS,
        "{operation} (Configuration Manager 0x{result:X})"
    );
    Ok(())
}

pub fn disk_node(interface: &str) -> Result<u32> {
    let mut id = [0u16; MAX_DEVICE_ID_LEN as usize];
    let mut len = size_of_val(&id) as u32;
    let mut kind = 0;
    cm(
        unsafe {
            CM_Get_Device_Interface_PropertyW(
                wide(interface).as_ptr(),
                &DEVPKEY_Device_InstanceId,
                &mut kind,
                id.as_mut_ptr().cast(),
                &mut len,
                0,
            )
        },
        "Cannot map disk interface to its Plug and Play instance",
    )?;
    ensure!(
        kind == DEVPROP_TYPE_STRING && id[0] != 0 && id.contains(&0),
        "Invalid disk instance ID"
    );
    let mut node = 0;
    cm(
        unsafe { CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) },
        "Device is no longer present",
    )?;
    Ok(node)
}

fn instance(node: u32) -> Result<String> {
    let mut id = [0u16; MAX_DEVICE_ID_LEN as usize];
    cm(
        unsafe { CM_Get_Device_IDW(node, id.as_mut_ptr(), id.len() as u32, 0) },
        "Cannot read device ID",
    )?;
    Ok(text(&id))
}

fn property(node: u32, key: &DEVPROPKEY, buffer: &mut [u8]) -> Result<(u32, usize)> {
    let mut kind = 0;
    let mut size = buffer.len() as u32;
    cm(
        unsafe {
            CM_Get_DevNode_PropertyW(node, key, &mut kind, buffer.as_mut_ptr(), &mut size, 0)
        },
        "Device property unavailable",
    )?;
    Ok((kind, size as usize))
}

fn number(node: u32, key: &DEVPROPKEY) -> Result<u32> {
    let mut data = [0; 4];
    let (kind, size) = property(node, key, &mut data)?;
    ensure!(
        matches!(kind, DEVPROP_TYPE_UINT32 | DEVPROP_TYPE_INT32) && size == 4,
        "Invalid device property"
    );
    Ok(u32::from_le_bytes(data))
}

fn arrival(node: u32) -> Result<u64> {
    let mut data = [0; 8];
    let (kind, size) = property(node, &DEVPKEY_Device_LastArrivalDate, &mut data)?;
    let time = u64::from_le_bytes(data);
    ensure!(
        kind == DEVPROP_TYPE_FILETIME && size == 8 && time != 0,
        "Cannot verify device arrival"
    );
    Ok(time)
}

fn service(node: u32) -> Result<String> {
    let mut data = [0; 512];
    let (kind, size) = property(node, &DEVPKEY_Device_Service, &mut data)?;
    ensure!(
        kind == DEVPROP_TYPE_STRING && size.is_multiple_of(2),
        "Invalid device service"
    );
    let value: Vec<u16> = data[..size]
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    Ok(text(&value))
}

fn dedicated_usb_storage(id: &str, service: &str) -> bool {
    let id = id.to_ascii_uppercase();
    id.starts_with(r"USB\VID_")
        && !id.contains("&MI_")
        && (service.eq_ignore_ascii_case("USBSTOR") || service.eq_ignore_ascii_case("UASPStor"))
}

fn usb_parent(disk: u32) -> Result<u32> {
    // Never walk up to a hub, composite device or controller. Request removal
    // only for a dedicated storage function with this disk as its only child.
    let mut parent = 0;
    cm(
        unsafe { CM_Get_Parent(&mut parent, disk, 0) },
        "Cannot identify USB parent",
    )?;
    ensure!(
        dedicated_usb_storage(&instance(parent)?, &service(parent)?),
        "A dedicated USB storage parent could not be verified"
    );
    let mut first = 0;
    let mut sibling = 0;
    cm(
        unsafe { CM_Get_Child(&mut first, parent, 0) },
        "Cannot verify USB children",
    )?;
    ensure!(
        first == disk && unsafe { CM_Get_Sibling(&mut sibling, disk, 0) } == CR_NO_SUCH_DEVNODE,
        "Shared or multi-disk USB device. Use Windows Safely Remove Hardware"
    );
    Ok(parent)
}

fn removable(capabilities: u32, policy: u32) -> bool {
    capabilities & CM_DEVCAP_REMOVABLE != 0
        && capabilities & (CM_DEVCAP_DOCKDEVICE | CM_DEVCAP_NONDYNAMIC | CM_DEVCAP_HARDWAREDISABLED)
            == 0
        && matches!(
            policy,
            CM_REMOVAL_POLICY_EXPECT_ORDERLY_REMOVAL | CM_REMOVAL_POLICY_EXPECT_SURPRISE_REMOVAL
        )
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mapping {
    pub disk_id: String,
    pub target_id: String,
    pub disk_arrival: u64,
    pub target_arrival: u64,
}

#[allow(non_upper_case_globals)]
fn resolve(interface: &str, probe: Probe) -> Result<(Mapping, u32)> {
    let disk = disk_node(interface)?;
    let disk_id = instance(disk)?;
    let upper = disk_id.to_ascii_uppercase();
    let target = match probe.bus {
        BusTypeUsb => usb_parent(disk)?,
        BusTypeSd | BusTypeMmc if probe.removable_medium && upper.starts_with("SD\\") => disk,
        BusType1394 if upper.starts_with("SBP2\\") => disk,
        _ => bail!("Cannot distinguish this device from internal storage. Monitoring only"),
    };
    let mut status = 0;
    let mut problem = 0;
    cm(
        unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, target, 0) },
        "Cannot verify device status",
    )?;
    ensure!(
        problem == 0
            && status & DN_STARTED != 0
            && removable(
                number(target, &DEVPKEY_Device_Capabilities)?,
                number(target, &DEVPKEY_Device_RemovalPolicy)?
            ),
        "Windows does not identify this target as removable"
    );
    let mapping = Mapping {
        disk_id,
        target_id: instance(target)?,
        disk_arrival: arrival(disk)?,
        target_arrival: arrival(target)?,
    };
    Ok((mapping, target))
}

pub fn mapping(interface: &str, probe: Probe) -> Result<Mapping> {
    Ok(resolve(interface, probe)?.0)
}

pub fn request(interface: &str, number: u32, bus: i32, expected: &Mapping) -> Result<()> {
    let probe = probe(interface, number)?;
    ensure!(
        probe.bus == bus,
        "The disk connection changed. Refresh and review the device"
    );
    let (current, node) = resolve(interface, probe)?;
    ensure!(
        current == *expected,
        "The device was replaced or reconnected. Confirm it again"
    );
    send_request(node)
}

#[cfg(not(test))]
fn send_request(node: u32) -> Result<()> {
    use windows_sys::Win32::Foundation::MAX_PATH;
    let mut veto = PNP_VetoTypeUnknown;
    let mut name = [0u16; MAX_PATH as usize];
    let result = unsafe {
        CM_Request_Device_EjectW(node, &mut veto, name.as_mut_ptr(), name.len() as u32, 0)
    };
    if result != CR_SUCCESS {
        bail!("{}", veto_message(result, veto, &text(&name)));
    }
    Ok(())
}

#[cfg(test)]
fn send_request(_: u32) -> Result<()> {
    bail!("Real device removal is not compiled into tests")
}

#[allow(non_upper_case_globals)]
fn veto_message(code: CONFIGRET, veto: PNP_VETO_TYPE, source: &str) -> String {
    let reason = match (code, veto) {
        (CR_ACCESS_DENIED, _) | (_, PNP_VetoInsufficientRights) => {
            "Windows denied permission. Try Safely Remove Hardware at the local console."
        }
        (CR_NO_SUCH_DEVNODE | CR_DEVICE_NOT_THERE, _) | (_, PNP_VetoAlreadyRemoved) => {
            "The device is no longer present. Refresh to check its status."
        }
        (CR_NOT_DISABLEABLE, _) | (_, PNP_VetoNonDisableable) => {
            "Windows cannot disable this device. Keep it connected."
        }
        (_, PNP_VetoPendingClose) => "A file is still closing. Wait a moment and retry.",
        (_, PNP_VetoWindowsApp) => {
            "An app blocked removal. Save your work and close the app normally."
        }
        (_, PNP_VetoWindowsService) => "A Windows service is using the drive. Let it finish.",
        (_, PNP_VetoOutstandingOpen) => {
            "Open handles remain. Close documents, Explorer windows and terminals using this drive."
        }
        (_, PNP_VetoDevice) => "The device declined removal. Wait for it to finish working.",
        (_, PNP_VetoDriver) => "A driver blocked removal. Wait and try again.",
        (_, PNP_VetoInsufficientPower) => "Windows reported insufficient power for removal.",
        (_, PNP_VetoIllegalDeviceRequest | PNP_VetoLegacyDevice | PNP_VetoLegacyDriver) => {
            "This device or driver does not support this removal request."
        }
        _ => "Windows did not approve removal. Keep the drive connected and retry later.",
    };
    let detail = if source.is_empty() {
        String::new()
    } else {
        format!("  Reported by Windows: {source}.")
    };
    format!("{reason}{detail}  (CM 0x{code:X}, veto {veto})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hubs_composites_docks_and_internal_policies_fail_closed() {
        assert!(dedicated_usb_storage(
            r"USB\VID_1234&PID_5678\sample",
            "UASPStor"
        ));
        assert!(!dedicated_usb_storage(r"USB\ROOT_HUB30\sample", "USBHUB3"));
        assert!(!dedicated_usb_storage(
            r"USB\VID_1234&PID_5678&MI_00\sample",
            "USBSTOR"
        ));
        assert!(!dedicated_usb_storage(
            r"USB\VID_1234&PID_5678\sample",
            "USBHUB"
        ));
        assert!(removable(
            CM_DEVCAP_REMOVABLE,
            CM_REMOVAL_POLICY_EXPECT_ORDERLY_REMOVAL
        ));
        assert!(!removable(
            CM_DEVCAP_REMOVABLE,
            CM_REMOVAL_POLICY_EXPECT_NO_REMOVAL
        ));
        assert!(!removable(
            CM_DEVCAP_REMOVABLE | CM_DEVCAP_DOCKDEVICE,
            CM_REMOVAL_POLICY_EXPECT_SURPRISE_REMOVAL
        ));
    }

    #[test]
    fn veto_messages_include_human_guidance_and_windows_reason() {
        let veto = veto_message(CR_REMOVE_VETOED, PNP_VetoWindowsApp, "editor.exe");
        assert!(veto.contains("editor.exe") && veto.contains("Save"));
        let handles = veto_message(CR_REMOVE_VETOED, PNP_VetoOutstandingOpen, "");
        assert!(handles.contains("Open handles") && handles.contains("Explorer"));
        assert!(veto_message(CR_ACCESS_DENIED, PNP_VetoTypeUnknown, "").contains("permission"));
    }
}
