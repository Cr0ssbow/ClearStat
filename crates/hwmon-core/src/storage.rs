use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_QUERY_PROPERTY,
};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::core::{HSTRING, w};

#[derive(Debug, Clone, Default)]
pub struct NvmeHealthData {
    pub temperature_c: f64,
    pub available_spare_pct: u8,
    pub health_pct: u8,
    pub tbw_tb: f64,
    pub power_on_hours: u64,
}

#[derive(Debug, Clone, Default)]
pub struct StorageDriveReading {
    pub index: u32,
    pub device_path: String,
    pub model: String,
    pub bus_type: &'static str,
    pub capacity_gb: f64,
    pub temp_c: Option<f64>,
    pub health_pct: Option<f64>,
    pub tbw_tb: Option<f64>,
    pub power_on_hours: Option<f64>,
    pub read_mb_s: f64,
    pub write_mb_s: f64,
    pub activity_pct: f64,
}

#[derive(Debug, Clone)]
struct StaticDriveEntry {
    index: u32,
    device_path: String,
    model: String,
    bus_type: &'static str,
    is_nvme: bool,
    capacity_gb: f64,
}

#[repr(C)]
struct StoragePropertyQuery {
    property_id: u32,
    query_type: u32,
    additional_parameters: [u8; 1],
}

#[repr(C)]
struct StorageProtocolSpecificData {
    protocol_type: u32,
    data_type: u32,
    protocol_data_request_value: u32,
    protocol_data_request_sub_value: u32,
    protocol_data_offset: u32,
    protocol_data_length: u32,
    fixed_protocol_return_data: u32,
    protocol_data_request_sub_value2: u32,
    protocol_data_request_sub_value3: u32,
    reserved: u32,
}

#[repr(C)]
struct StorageAdapterProtocolQuery {
    property_id: u32,
    query_type: u32,
    protocol_specific: StorageProtocolSpecificData,
}

struct PdhDiskQuery {
    query: PDH_HQUERY,
    read_counter: PDH_HCOUNTER,
    write_counter: PDH_HCOUNTER,
    active_counter: PDH_HCOUNTER,
    buf: Vec<u8>,
}

impl PdhDiskQuery {
    fn new() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(None, 0, &mut query) } != 0 {
            return None;
        }
        let mut read_counter = PDH_HCOUNTER::default();
        let mut write_counter = PDH_HCOUNTER::default();
        let mut active_counter = PDH_HCOUNTER::default();

        let s1 = unsafe {
            PdhAddEnglishCounterW(
                query,
                w!("\\PhysicalDisk(*)\\Disk Read Bytes/sec"),
                0,
                &mut read_counter,
            )
        };
        let s2 = unsafe {
            PdhAddEnglishCounterW(
                query,
                w!("\\PhysicalDisk(*)\\Disk Write Bytes/sec"),
                0,
                &mut write_counter,
            )
        };
        let s3 = unsafe {
            PdhAddEnglishCounterW(
                query,
                w!("\\PhysicalDisk(*)\\% Disk Time"),
                0,
                &mut active_counter,
            )
        };

        if s1 != 0 || s2 != 0 || s3 != 0 {
            unsafe {
                let _ = PdhCloseQuery(query);
            }
            return None;
        }

        unsafe {
            let _ = PdhCollectQueryData(query);
        }
        Some(Self {
            query,
            read_counter,
            write_counter,
            active_counter,
            buf: Vec::new(),
        })
    }

    fn collect(&mut self) -> HashMap<u32, (f64, f64, f64)> {
        let mut out: HashMap<u32, (f64, f64, f64)> = HashMap::new();
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return out;
        }
        self.collect_counter(self.read_counter, &mut out, 0, 1.0 / (1024.0 * 1024.0));
        self.collect_counter(self.write_counter, &mut out, 1, 1.0 / (1024.0 * 1024.0));
        self.collect_counter(self.active_counter, &mut out, 2, 1.0);
        out
    }

    fn collect_counter(
        &mut self,
        counter: PDH_HCOUNTER,
        out: &mut HashMap<u32, (f64, f64, f64)>,
        slot: usize,
        scale: f64,
    ) {
        let mut buf_size = 0u32;
        let mut item_count = 0u32;
        let _ = unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut buf_size, &mut item_count, None)
        };
        if buf_size == 0 {
            return;
        }
        if self.buf.len() < buf_size as usize {
            self.buf.resize(buf_size as usize, 0);
        }
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                Some(self.buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W),
            )
        };
        if status != 0 {
            return;
        }

        let items = unsafe {
            std::slice::from_raw_parts(
                self.buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W,
                item_count as usize,
            )
        };
        for item in items {
            let name = unsafe { item.szName.to_string() }.unwrap_or_default();
            if name == "_Total" {
                continue;
            }
            if let Some(idx) = name.split_whitespace().next().and_then(|s| s.parse::<u32>().ok()) {
                let val = unsafe { item.FmtValue.Anonymous.doubleValue } * scale;
                if val.is_finite() && val >= 0.0 {
                    let entry = out.entry(idx).or_insert((0.0, 0.0, 0.0));
                    match slot {
                        0 => entry.0 = val,
                        1 => entry.1 = val,
                        _ => entry.2 = val.min(100.0),
                    }
                }
            }
        }
    }
}

impl Drop for PdhDiskQuery {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

pub struct StorageSampler {
    drives: Vec<StaticDriveEntry>,
    pdh_disk: Option<PdhDiskQuery>,
    cached_smart: HashMap<u32, (Option<f64>, Option<f64>, Option<f64>, Option<f64>)>,
    last_smart_poll: Option<std::time::Instant>,
}

impl StorageSampler {
    pub fn new() -> Self {
        let drives = enumerate_physical_drives();
        let pdh_disk = PdhDiskQuery::new();
        Self {
            drives,
            pdh_disk,
            cached_smart: HashMap::new(),
            last_smart_poll: None,
        }
    }

    pub fn set_pdh_active(&mut self, active: bool) {
        if !active {
            self.pdh_disk = None;
        } else if self.pdh_disk.is_none() {
            self.pdh_disk = PdhDiskQuery::new();
        }
    }

    pub fn sample(&mut self) -> Vec<StorageDriveReading> {
        let perf = self
            .pdh_disk
            .as_mut()
            .map(|q| q.collect())
            .unwrap_or_default();

        let refresh_smart = self
            .last_smart_poll
            .map(|t| t.elapsed().as_secs() >= 5)
            .unwrap_or(true);
        if refresh_smart {
            self.last_smart_poll = Some(std::time::Instant::now());
        }

        let mut out = Vec::with_capacity(self.drives.len());
        for d in &self.drives {
            let mut reading = StorageDriveReading {
                index: d.index,
                device_path: d.device_path.clone(),
                model: d.model.clone(),
                bus_type: d.bus_type,
                capacity_gb: d.capacity_gb,
                ..Default::default()
            };

            if let Some((r, w, act)) = perf.get(&d.index) {
                reading.read_mb_s = *r;
                reading.write_mb_s = *w;
                reading.activity_pct = *act;
            }

            if refresh_smart {
                if let Some(handle) = open_drive_ro(&d.device_path) {
                    if d.is_nvme {
                        if let Some(nvme) = query_nvme_health(handle) {
                            reading.temp_c = Some(nvme.temperature_c);
                            reading.health_pct = Some(nvme.health_pct as f64);
                            reading.tbw_tb = Some(nvme.tbw_tb);
                            reading.power_on_hours = Some(nvme.power_on_hours as f64);
                        }
                    }
                    if reading.temp_c.is_none() {
                        reading.temp_c = query_storage_temperature(handle);
                    }
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                }
                self.cached_smart.insert(
                    d.index,
                    (reading.temp_c, reading.health_pct, reading.tbw_tb, reading.power_on_hours),
                );
            } else if let Some(&(t, h, tbw, poh)) = self.cached_smart.get(&d.index) {
                reading.temp_c = t;
                reading.health_pct = h;
                reading.tbw_tb = tbw;
                reading.power_on_hours = poh;
            }

            out.push(reading);
        }
        out
    }
}

fn open_drive_ro(path: &str) -> Option<HANDLE> {
    let wpath = HSTRING::from(path);
    let handle = unsafe {
        CreateFileW(
            &wpath,
            0, // metadata-only access works without Admin for StorageDeviceProperty & Temperature
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok()?;
    if handle == INVALID_HANDLE_VALUE {
        None
    } else {
        Some(handle)
    }
}

fn enumerate_physical_drives() -> Vec<StaticDriveEntry> {
    let mut drives = Vec::new();
    for idx in 0..16u32 {
        let path = format!("\\\\.\\PhysicalDrive{idx}");
        let Some(handle) = open_drive_ro(&path) else {
            continue;
        };

        let (model, bus_type, is_nvme) = query_storage_descriptor(handle)
            .unwrap_or_else(|| (format!("PhysicalDrive{idx}"), "Disk", false));
        let capacity_gb = query_disk_length_gb(handle).unwrap_or(0.0);

        unsafe {
            let _ = CloseHandle(handle);
        }

        drives.push(StaticDriveEntry {
            index: idx,
            device_path: path,
            model,
            bus_type,
            is_nvme,
            capacity_gb,
        });
    }
    drives
}

fn query_disk_length_gb(handle: HANDLE) -> Option<f64> {
    // DISK_GEOMETRY_EX: DISK_GEOMETRY (24 bytes) + DiskSize (i64 at offset 24) + Data...
    let mut buf = [0u8; 64];
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
            None,
            0,
            Some(buf.as_mut_ptr() as *mut c_void),
            buf.len() as u32,
            Some(&mut returned),
            None,
        )
    };
    if ok.is_ok() && returned >= 32 {
        let disk_size = i64::from_le_bytes(buf[24..32].try_into().ok()?);
        if disk_size > 0 {
            return Some(disk_size as f64 / (1024.0 * 1024.0 * 1024.0));
        }
    }
    None
}

fn query_storage_descriptor(handle: HANDLE) -> Option<(String, &'static str, bool)> {
    let query = StoragePropertyQuery {
        property_id: 0, // StorageDeviceProperty
        query_type: 0,  // PropertyStandardQuery
        additional_parameters: [0],
    };
    let mut buf = [0u8; 1024];
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const _ as *const c_void),
            size_of::<StoragePropertyQuery>() as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            buf.len() as u32,
            Some(&mut returned),
            None,
        )
    };
    if ok.is_err() || returned < 36 {
        return None;
    }
    let raw = &buf[..returned as usize];
    let vendor_off = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]) as usize;
    let product_off = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]) as usize;
    let bus_code = u32::from_le_bytes([raw[28], raw[29], raw[30], raw[31]]);

    let vendor = read_c_str(raw, vendor_off);
    let product = read_c_str(raw, product_off);
    let model = format!("{vendor} {product}").trim().to_string();

    let bus_type = match bus_code {
        17 => "NVMe",
        11 => "SATA",
        7 => "USB",
        10 => "SAS",
        8 => "RAID",
        _ => "Disk",
    };
    let is_nvme = bus_code == 17;
    Some((
        if model.is_empty() {
            "Storage Drive".to_string()
        } else {
            model
        },
        bus_type,
        is_nvme,
    ))
}

fn read_c_str(buf: &[u8], offset: usize) -> String {
    if offset == 0 || offset >= buf.len() {
        return String::new();
    }
    let slice = &buf[offset..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_string()
}

fn query_storage_temperature(handle: HANDLE) -> Option<f64> {
    let query = StoragePropertyQuery {
        property_id: 13, // StorageDeviceTemperatureProperty
        query_type: 0,
        additional_parameters: [0],
    };
    let mut buf = [0u8; 512];
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const _ as *const c_void),
            size_of::<StoragePropertyQuery>() as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            buf.len() as u32,
            Some(&mut returned),
            None,
        )
    };
    if ok.is_err() || returned < 28 {
        return None;
    }
    parse_storage_temperature(&buf[..returned as usize])
}

/// Parses `STORAGE_TEMPERATURE_DATA_DESCRIPTOR` buffer.
pub fn parse_storage_temperature(raw: &[u8]) -> Option<f64> {
    if raw.len() < 28 {
        return None;
    }
    let info_count = u16::from_le_bytes([raw[12], raw[13]]);
    if info_count == 0 {
        return None;
    }
    let temp = i16::from_le_bytes([raw[26], raw[27]]);
    if temp == i16::MIN || temp < -40 || temp > 150 {
        return None;
    }
    Some(temp as f64)
}

fn query_nvme_health(handle: HANDLE) -> Option<NvmeHealthData> {
    // 49 = StorageAdapterProtocolSpecificProperty, 3 = ProtocolTypeNvme, 2 = NVMeDataTypeLogPage
    let proto_offset = size_of::<StorageProtocolSpecificData>() as u32;
    const LOG_SIZE: usize = 512;
    let total_size = size_of::<StorageAdapterProtocolQuery>() + LOG_SIZE;
    let mut buf = vec![0u8; total_size];

    let query = StorageAdapterProtocolQuery {
        property_id: 49,
        query_type: 0,
        protocol_specific: StorageProtocolSpecificData {
            protocol_type: 3,
            data_type: 2,
            protocol_data_request_value: 2, // SMART / Health Information Log Page (0x02)
            protocol_data_request_sub_value: 0,
            protocol_data_offset: proto_offset,
            protocol_data_length: LOG_SIZE as u32,
            fixed_protocol_return_data: 0,
            protocol_data_request_sub_value2: 0,
            protocol_data_request_sub_value3: 0,
            reserved: 0,
        },
    };

    unsafe {
        std::ptr::copy_nonoverlapping(
            &query as *const StorageAdapterProtocolQuery as *const u8,
            buf.as_mut_ptr(),
            size_of::<StorageAdapterProtocolQuery>(),
        );
    }

    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(buf.as_ptr() as *const c_void),
            total_size as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            total_size as u32,
            Some(&mut returned),
            None,
        )
    };
    if ok.is_err() || (returned as usize) < 8 + proto_offset as usize + 144 {
        return None;
    }

    // Response starts with STORAGE_PROTOCOL_DATA_DESCRIPTOR (Version u32, Size u32, ProtocolSpecificData)
    let resp_proto_off = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]) as usize;
    let log_start = 8 + resp_proto_off;
    if log_start + 144 > returned as usize {
        return None;
    }
    parse_nvme_health_log(&buf[log_start..returned as usize])
}

/// Parses standard 512-byte NVMe SMART / Health Information Log (Log Page 0x02).
pub fn parse_nvme_health_log(log: &[u8]) -> Option<NvmeHealthData> {
    if log.len() < 144 {
        return None;
    }
    let temp_kelvin = u16::from_le_bytes([log[1], log[2]]);
    if temp_kelvin < 200 || temp_kelvin > 450 {
        return None;
    }
    let temperature_c = temp_kelvin as f64 - 273.15;
    let available_spare_pct = log[3].min(100);
    let pct_used = log[5];
    let health_pct = 100u8.saturating_sub(pct_used);

    let data_units_written = u128::from_le_bytes(log[48..64].try_into().ok()?);
    // 1 Data Unit = 1000 * 512 bytes = 512,000 bytes
    let tbw_tb = (data_units_written as f64 * 512_000.0) / 1_000_000_000_000.0;
    let power_on_hours = u128::from_le_bytes(log[128..144].try_into().ok()?) as u64;

    Some(NvmeHealthData {
        temperature_c,
        available_spare_pct,
        health_pct,
        tbw_tb,
        power_on_hours,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvme_health_log_fields() {
        let mut log = [0u8; 512];
        // 315 K => 41.85 °C
        log[1..3].copy_from_slice(&315u16.to_le_bytes());
        log[3] = 100; // spare 100%
        log[5] = 4; // 4% used => 96% health
        // 100_000_000 data units => 51.2 TBW
        log[48..64].copy_from_slice(&100_000_000u128.to_le_bytes());
        log[128..144].copy_from_slice(&1420u128.to_le_bytes());

        let parsed = parse_nvme_health_log(&log).unwrap();
        assert!((parsed.temperature_c - 41.85).abs() < 0.01);
        assert_eq!(parsed.available_spare_pct, 100);
        assert_eq!(parsed.health_pct, 96);
        assert!((parsed.tbw_tb - 51.2).abs() < 0.01);
        assert_eq!(parsed.power_on_hours, 1420);
    }

    #[test]
    fn parses_storage_temperature_descriptor() {
        let mut raw = [0u8; 32];
        raw[12..14].copy_from_slice(&1u16.to_le_bytes()); // info count = 1
        raw[26..28].copy_from_slice(&38i16.to_le_bytes()); // 38 C
        assert_eq!(parse_storage_temperature(&raw), Some(38.0));

        raw[26..28].copy_from_slice(&i16::MIN.to_le_bytes());
        assert_eq!(parse_storage_temperature(&raw), None);
    }
}
