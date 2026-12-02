use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList,
    SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::{
    BATTERY_INFORMATION, BATTERY_QUERY_INFORMATION, BATTERY_STATUS, BATTERY_WAIT_STATUS,
    BatteryInformation, IOCTL_BATTERY_QUERY_INFORMATION, IOCTL_BATTERY_QUERY_STATUS,
    IOCTL_BATTERY_QUERY_TAG,
};
use windows::core::{GUID, PCWSTR};

// GUID_DEVINTERFACE_BATTERY = {72631E54-78A4-11D0-BCF7-00AA00B7B32A}
const GUID_DEVINTERFACE_BATTERY: GUID = GUID::from_u128(0x72631e54_78a4_11d0_bcf7_00aa00b7b32a);

#[derive(Debug, Clone, Default)]
pub struct BatteryReading {
    pub index: u32,
    pub charge_pct: f64,
    pub wear_pct: Option<f64>,
    pub power_w: f64,
    pub voltage_v: Option<f64>,
    pub state_label_ru: &'static str,
    pub state_label_en: &'static str,
}

pub fn sample_batteries() -> Vec<BatteryReading> {
    let Ok(hdev) = (unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVINTERFACE_BATTERY),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut index = 0u32;

    loop {
        let mut did = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        if unsafe {
            SetupDiEnumDeviceInterfaces(
                hdev,
                None,
                &GUID_DEVINTERFACE_BATTERY,
                index,
                &mut did,
            )
        }
        .is_err()
        {
            break;
        }

        let mut req_size = 0u32;
        let _ = unsafe {
            SetupDiGetDeviceInterfaceDetailW(hdev, &did, None, 0, Some(&mut req_size), None)
        };
        if req_size > 4 {
            let mut detail_buf = vec![0u8; req_size as usize];
            let detail_ptr = detail_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            unsafe {
                (*detail_ptr).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            }
            if unsafe {
                SetupDiGetDeviceInterfaceDetailW(
                    hdev,
                    &did,
                    Some(detail_ptr),
                    req_size,
                    None,
                    None,
                )
            }
            .is_ok()
            {
                let path_ptr = unsafe { (*detail_ptr).DevicePath.as_ptr() };
                if let Some(reading) = query_battery_device(index, PCWSTR(path_ptr)) {
                    out.push(reading);
                }
            }
        }

        index += 1;
    }

    unsafe {
        let _ = SetupDiDestroyDeviceInfoList(hdev);
    }
    out
}

fn query_battery_device(index: u32, device_path: PCWSTR) -> Option<BatteryReading> {
    let handle: HANDLE = unsafe {
        CreateFileW(
            device_path,
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok()?;
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }

    let result = query_battery_handle(index, handle);
    unsafe {
        let _ = CloseHandle(handle);
    }
    result
}

fn query_battery_handle(index: u32, handle: HANDLE) -> Option<BatteryReading> {
    let mut wait: u32 = 0;
    let mut tag: u32 = 0;
    let mut returned: u32 = 0;
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_TAG,
            Some(&wait as *const u32 as *const c_void),
            size_of::<u32>() as u32,
            Some(&mut tag as *mut u32 as *mut c_void),
            size_of::<u32>() as u32,
            Some(&mut returned),
            None,
        )
    }
    .ok()?;
    if tag == 0 {
        return None;
    }

    let bqi = BATTERY_QUERY_INFORMATION {
        BatteryTag: tag,
        InformationLevel: BatteryInformation,
        AtRate: 0,
    };
    let mut bi = BATTERY_INFORMATION::default();
    let has_info = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_INFORMATION,
            Some(&bqi as *const _ as *const c_void),
            size_of::<BATTERY_QUERY_INFORMATION>() as u32,
            Some(&mut bi as *mut _ as *mut c_void),
            size_of::<BATTERY_INFORMATION>() as u32,
            Some(&mut returned),
            None,
        )
    }
    .is_ok();

    let bws = BATTERY_WAIT_STATUS {
        BatteryTag: tag,
        Timeout: 0,
        PowerState: 0,
        LowCapacity: 0,
        HighCapacity: 0,
    };
    let mut bs = BATTERY_STATUS::default();
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_STATUS,
            Some(&bws as *const _ as *const c_void),
            size_of::<BATTERY_WAIT_STATUS>() as u32,
            Some(&mut bs as *mut _ as *mut c_void),
            size_of::<BATTERY_STATUS>() as u32,
            Some(&mut returned),
            None,
        )
    }
    .ok()?;

    let full_cap = if has_info && bi.FullChargedCapacity > 0 {
        bi.FullChargedCapacity as f64
    } else {
        0.0
    };
    let charge_pct = if full_cap > 0.0 && bs.Capacity != u32::MAX {
        (bs.Capacity as f64 / full_cap * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let wear_pct = if has_info && bi.DesignedCapacity > 0 && bi.FullChargedCapacity > 0 {
        let ratio = 1.0 - (bi.FullChargedCapacity as f64 / bi.DesignedCapacity as f64);
        Some((ratio * 100.0).clamp(0.0, 100.0))
    } else {
        None
    };

    let rate_mw = bs.Rate;
    let power_w = if rate_mw == i32::MIN || rate_mw == 0x7FFF_FFFF {
        0.0
    } else {
        (rate_mw as f64).abs() / 1000.0
    };
    let voltage_v = if bs.Voltage > 0 && bs.Voltage != u32::MAX {
        Some(bs.Voltage as f64 / 1000.0)
    } else {
        None
    };

    // PowerState flags: 1=AC_ON_LINE, 2=DISCHARGING, 4=CHARGING
    let (state_label_ru, state_label_en) = if (bs.PowerState & 0x04) != 0 {
        ("Зарядка", "Charging")
    } else if (bs.PowerState & 0x02) != 0 {
        ("Разрядка", "Discharging")
    } else if (bs.PowerState & 0x01) != 0 {
        ("От сети", "AC Online")
    } else {
        ("Неизвестно", "Unknown")
    };

    let _ = &mut wait;
    Some(BatteryReading {
        index,
        charge_pct,
        wear_pct,
        power_w,
        voltage_v,
        state_label_ru,
        state_label_en,
    })
}

