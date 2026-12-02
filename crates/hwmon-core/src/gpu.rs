use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{FreeLibrary, HMODULE, LUID};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::core::{PCSTR, w};

#[derive(Debug, Clone, Default)]
pub struct GpuReading {
    pub id: String,
    pub name: String,
    pub vendor: &'static str,
    pub luid: (i32, u32),
    pub vram_total_mb: f64,
    pub vram_used_mb: f64,
    pub shared_used_mb: f64,
    pub load_pct: Option<f64>,
    pub temp_c: Option<f64>,
    pub hotspot_c: Option<f64>,
    pub core_clock_mhz: Option<f64>,
    pub mem_clock_mhz: Option<f64>,
    pub power_w: Option<f64>,
    pub fan_rpm: Option<f64>,
    pub fan_pct: Option<f64>,
}

struct DxgiAdapterInfo {
    name: String,
    vendor_id: u32,
    luid: LUID,
    vram_total_mb: f64,
}

// ---------------- NVAPI dynamic bindings ----------------
type NvApiQueryInterfaceFn = unsafe extern "C" fn(id: u32) -> *const c_void;
type NvApiInitializeFn = unsafe extern "C" fn() -> i32;
type NvApiUnloadFn = unsafe extern "C" fn() -> i32;
type NvApiEnumPhysicalGpusFn = unsafe extern "C" fn(handles: *mut *mut c_void, count: *mut u32) -> i32;
type NvApiGpuGetFullNameFn = unsafe extern "C" fn(handle: *mut c_void, name: *mut u8) -> i32;
type NvApiGpuGetThermalSettingsFn = unsafe extern "C" fn(handle: *mut c_void, index: u32, out: *mut NvThermalSettings) -> i32;
type NvApiGpuGetDynamicPstatesFn = unsafe extern "C" fn(handle: *mut c_void, out: *mut NvDynamicPstates) -> i32;
type NvApiGpuGetAllClockFreqsFn = unsafe extern "C" fn(handle: *mut c_void, out: *mut NvAllClockFreqs) -> i32;
type NvApiGpuGetTachReadingFn = unsafe extern "C" fn(handle: *mut c_void, rpm: *mut u32) -> i32;
type NvApiGpuClientPowerTopologyGetStatusFn = unsafe extern "C" fn(handle: *mut c_void, out: *mut NvPowerTopologyStatus) -> i32;

const NV_MAX_THERMAL_SENSORS: usize = 3;
const NV_MAX_PSTATES_DOMAINS: usize = 8;
const NV_MAX_CLOCK_FREQS: usize = 32;

#[repr(C)]
#[derive(Clone, Copy)]
struct NvThermalSensor {
    controller: i32,
    default_min_temp: i32,
    default_max_temp: i32,
    current_temp: i32,
    target: i32,
}

#[repr(C)]
struct NvThermalSettings {
    version: u32,
    count: u32,
    sensor: [NvThermalSensor; NV_MAX_THERMAL_SENSORS],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NvPstateUtilDomain {
    present: u32,
    percentage: u32,
}

#[repr(C)]
struct NvDynamicPstates {
    version: u32,
    flags: u32,
    utilization: [NvPstateUtilDomain; NV_MAX_PSTATES_DOMAINS],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NvClockDomain {
    present: u32,
    frequency_khz: u32,
}

#[repr(C)]
struct NvAllClockFreqs {
    version: u32,
    clock_type: u32,
    domain: [NvClockDomain; NV_MAX_CLOCK_FREQS],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NvPowerChannel {
    channel: u32,
    _rsvd: u32,
    power_mw: u32,
    _rsvd2: u32,
}

#[repr(C)]
struct NvPowerTopologyStatus {
    version: u32,
    count: u32,
    entries: [NvPowerChannel; 4],
}

// ---------------- NVML dynamic bindings (official NVIDIA Management Library) ----------------
type NvmlInitFn = unsafe extern "C" fn() -> i32;
type NvmlShutdownFn = unsafe extern "C" fn() -> i32;
type NvmlDeviceGetHandleByIndexFn = unsafe extern "C" fn(index: u32, device: *mut *mut c_void) -> i32;
type NvmlDeviceGetPowerUsageFn = unsafe extern "C" fn(device: *mut c_void, power_mw: *mut u32) -> i32;
type NvmlDeviceGetFanSpeedFn = unsafe extern "C" fn(device: *mut c_void, speed_pct: *mut u32) -> i32;
type NvmlDeviceGetFanSpeedRpmFn = unsafe extern "C" fn(device: *mut c_void, fan_idx: u32, rpm: *mut u32) -> i32;

struct NvmlBackend {
    module: HMODULE,
    shutdown: Option<NvmlShutdownFn>,
    get_handle: NvmlDeviceGetHandleByIndexFn,
    get_power: Option<NvmlDeviceGetPowerUsageFn>,
    get_fan_pct: Option<NvmlDeviceGetFanSpeedFn>,
    get_fan_rpm: Option<NvmlDeviceGetFanSpeedRpmFn>,
}

impl NvmlBackend {
    fn try_load() -> Option<Self> {
        let module = unsafe { LoadLibraryW(w!("nvml.dll")) }.ok()?;
        let init_ptr = unsafe { GetProcAddress(module, PCSTR(c"nvmlInit_v2".as_ptr() as *const u8)) };
        let Some(init_ptr) = init_ptr else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        };
        let init_fn: NvmlInitFn = unsafe { std::mem::transmute(init_ptr) };
        if unsafe { init_fn() } != 0 {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        }
        let get_handle_ptr = unsafe {
            GetProcAddress(
                module,
                PCSTR(c"nvmlDeviceGetHandleByIndex_v2".as_ptr() as *const u8),
            )
        };
        let Some(get_handle_ptr) = get_handle_ptr else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        };

        let shutdown = unsafe {
            GetProcAddress(module, PCSTR(c"nvmlShutdown".as_ptr() as *const u8))
                .map(|p| std::mem::transmute::<_, NvmlShutdownFn>(p))
        };
        let get_power = unsafe {
            GetProcAddress(module, PCSTR(c"nvmlDeviceGetPowerUsage".as_ptr() as *const u8))
                .map(|p| std::mem::transmute::<_, NvmlDeviceGetPowerUsageFn>(p))
        };
        let get_fan_pct = unsafe {
            GetProcAddress(module, PCSTR(c"nvmlDeviceGetFanSpeed".as_ptr() as *const u8))
                .map(|p| std::mem::transmute::<_, NvmlDeviceGetFanSpeedFn>(p))
        };
        let get_fan_rpm = unsafe {
            GetProcAddress(module, PCSTR(c"nvmlDeviceGetFanSpeedRPM".as_ptr() as *const u8))
                .map(|p| std::mem::transmute::<_, NvmlDeviceGetFanSpeedRpmFn>(p))
        };

        Some(Self {
            module,
            shutdown,
            get_handle: unsafe { std::mem::transmute(get_handle_ptr) },
            get_power,
            get_fan_pct,
            get_fan_rpm,
        })
    }

    fn poll_gpu(&self, gpu_idx: u32, reading: &mut GpuReading) {
        let mut dev: *mut c_void = std::ptr::null_mut();
        if unsafe { (self.get_handle)(gpu_idx, &mut dev) } != 0 || dev.is_null() {
            return;
        }
        if reading.power_w.is_none() {
            if let Some(f) = self.get_power {
                let mut mw = 0u32;
                if unsafe { f(dev, &mut mw) } == 0 && mw > 0 && mw < 1_500_000 {
                    reading.power_w = Some(mw as f64 / 1000.0);
                }
            }
        }
        if reading.fan_pct.is_none() {
            if let Some(f) = self.get_fan_pct {
                let mut pct = 0u32;
                if unsafe { f(dev, &mut pct) } == 0 && pct <= 100 {
                    reading.fan_pct = Some(pct as f64);
                }
            }
        }
        if reading.fan_rpm.is_none() {
            if let Some(f) = self.get_fan_rpm {
                let mut rpm = 0u32;
                if unsafe { f(dev, 0, &mut rpm) } == 0 && rpm < 15_000 {
                    reading.fan_rpm = Some(rpm as f64);
                }
            }
        }
    }
}

impl Drop for NvmlBackend {
    fn drop(&mut self) {
        if let Some(sd) = self.shutdown {
            unsafe {
                let _ = sd();
            }
        }
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

const fn nv_make_ver<T>(ver: u32) -> u32 {
    (size_of::<T>() as u32) | (ver << 16)
}

struct NvApiBackend {
    module: HMODULE,
    unload: Option<NvApiUnloadFn>,
    gpus: Vec<(*mut c_void, String)>,
    get_thermal: Option<NvApiGpuGetThermalSettingsFn>,
    get_pstates: Option<NvApiGpuGetDynamicPstatesFn>,
    get_clocks: Option<NvApiGpuGetAllClockFreqsFn>,
    get_tach: Option<NvApiGpuGetTachReadingFn>,
    get_power: Option<NvApiGpuClientPowerTopologyGetStatusFn>,
}

impl NvApiBackend {
    fn try_load() -> Option<Self> {
        let module = unsafe { LoadLibraryW(w!("nvapi64.dll")) }.ok()?;
        let qi_ptr = unsafe {
            GetProcAddress(
                module,
                PCSTR(c"nvapi_QueryInterface".as_ptr() as *const u8),
            )
        };
        let Some(qi_ptr) = qi_ptr else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        };
        let qi: NvApiQueryInterfaceFn = unsafe { std::mem::transmute(qi_ptr) };

        let init_ptr = unsafe { qi(0x0150_E828) };
        if init_ptr.is_null() {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        }
        let init_fn: NvApiInitializeFn = unsafe { std::mem::transmute(init_ptr) };
        if unsafe { init_fn() } != 0 {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        }

        let unload = unsafe {
            let p = qi(0xD22B_DD7E);
            if p.is_null() {
                None
            } else {
                Some(std::mem::transmute::<_, NvApiUnloadFn>(p))
            }
        };

        let enum_ptr = unsafe { qi(0xE5AC_921F) };
        let name_ptr = unsafe { qi(0xCEEE_8E9F) };
        let mut gpus = Vec::new();
        if !enum_ptr.is_null() {
            let enum_fn: NvApiEnumPhysicalGpusFn = unsafe { std::mem::transmute(enum_ptr) };
            let mut handles = [std::ptr::null_mut(); 64];
            let mut count = 0u32;
            if unsafe { enum_fn(handles.as_mut_ptr(), &mut count) } == 0 {
                for &h in &handles[..(count as usize).min(64)] {
                    if h.is_null() {
                        continue;
                    }
                    let mut name_buf = [0u8; 64];
                    if !name_ptr.is_null() {
                        let name_fn: NvApiGpuGetFullNameFn = unsafe { std::mem::transmute(name_ptr) };
                        unsafe {
                            let _ = name_fn(h, name_buf.as_mut_ptr());
                        }
                    }
                    let end = name_buf.iter().position(|&b| b == 0).unwrap_or(name_buf.len());
                    let name = String::from_utf8_lossy(&name_buf[..end]).trim().to_string();
                    gpus.push((h, name));
                }
            }
        }

        let resolve = |id: u32| -> *const c_void { unsafe { qi(id) } };
        let get_thermal = {
            let p = resolve(0xE364_0A56);
            if p.is_null() { None } else { Some(unsafe { std::mem::transmute(p) }) }
        };
        let get_pstates = {
            let p = resolve(0x60DE_D2ED);
            if p.is_null() {
                let p2 = resolve(0x189A_1FDF);
                if p2.is_null() { None } else { Some(unsafe { std::mem::transmute(p2) }) }
            } else {
                Some(unsafe { std::mem::transmute(p) })
            }
        };
        let get_clocks = {
            let p = resolve(0xDCB6_16C3);
            if p.is_null() { None } else { Some(unsafe { std::mem::transmute(p) }) }
        };
        let get_tach = {
            let p = resolve(0x5F60_8315);
            if p.is_null() { None } else { Some(unsafe { std::mem::transmute(p) }) }
        };
        let get_power = {
            let p = resolve(0xEDCF_624E);
            if p.is_null() { None } else { Some(unsafe { std::mem::transmute(p) }) }
        };

        Some(Self {
            module,
            unload,
            gpus,
            get_thermal,
            get_pstates,
            get_clocks,
            get_tach,
            get_power,
        })
    }

    fn poll_gpu(&self, gpu_idx: usize, reading: &mut GpuReading) {
        let Some(&(handle, _)) = self.gpus.get(gpu_idx) else {
            return;
        };

        if let Some(f) = self.get_thermal {
            let mut ts = NvThermalSettings {
                version: nv_make_ver::<NvThermalSettings>(2),
                count: 0,
                sensor: [NvThermalSensor {
                    controller: 0,
                    default_min_temp: 0,
                    default_max_temp: 0,
                    current_temp: 0,
                    target: 0,
                }; NV_MAX_THERMAL_SENSORS],
            };
            if unsafe { f(handle, 15, &mut ts) } == 0 && ts.count > 0 {
                let count = (ts.count as usize).min(NV_MAX_THERMAL_SENSORS);
                for s in &ts.sensor[..count] {
                    if s.current_temp > -40 && s.current_temp < 160 {
                        if reading.temp_c.is_none() || s.target == 1 {
                            reading.temp_c = Some(s.current_temp as f64);
                        }
                    }
                }
            }
        }

        if let Some(f) = self.get_pstates {
            let mut ps = NvDynamicPstates {
                version: nv_make_ver::<NvDynamicPstates>(1),
                flags: 0,
                utilization: [NvPstateUtilDomain {
                    present: 0,
                    percentage: 0,
                }; NV_MAX_PSTATES_DOMAINS],
            };
            if unsafe { f(handle, &mut ps) } == 0 && (ps.utilization[0].present & 1) != 0 {
                reading.load_pct = Some(ps.utilization[0].percentage as f64);
            }
        }

        if let Some(f) = self.get_clocks {
            let mut cf = NvAllClockFreqs {
                version: nv_make_ver::<NvAllClockFreqs>(2),
                clock_type: 0, // current
                domain: [NvClockDomain {
                    present: 0,
                    frequency_khz: 0,
                }; NV_MAX_CLOCK_FREQS],
            };
            if unsafe { f(handle, &mut cf) } == 0 {
                // Domain 0 = Graphics, Domain 4 = Memory
                if (cf.domain[0].present & 1) != 0 && cf.domain[0].frequency_khz > 0 {
                    reading.core_clock_mhz = Some(cf.domain[0].frequency_khz as f64 / 1000.0);
                }
                if (cf.domain[4].present & 1) != 0 && cf.domain[4].frequency_khz > 0 {
                    reading.mem_clock_mhz = Some(cf.domain[4].frequency_khz as f64 / 1000.0);
                }
            }
        }

        if let Some(f) = self.get_tach {
            let mut rpm = 0u32;
            if unsafe { f(handle, &mut rpm) } == 0 {
                reading.fan_rpm = Some(rpm as f64);
            }
        }

        if let Some(f) = self.get_power {
            let mut pwr = NvPowerTopologyStatus {
                version: nv_make_ver::<NvPowerTopologyStatus>(1),
                count: 0,
                entries: [NvPowerChannel {
                    channel: 0,
                    _rsvd: 0,
                    power_mw: 0,
                    _rsvd2: 0,
                }; 4],
            };
            if unsafe { f(handle, &mut pwr) } == 0 && pwr.count > 0 {
                let count = (pwr.count as usize).min(4);
                // Prefer board/total channel (channel == 1) if present, else channel 0
                let mut best_mw = 0u32;
                for e in &pwr.entries[..count] {
                    if e.channel == 1 && e.power_mw > 0 {
                        best_mw = e.power_mw;
                        break;
                    }
                    best_mw = best_mw.max(e.power_mw);
                }
                if best_mw > 0 && best_mw < 1_500_000 {
                    reading.power_w = Some(best_mw as f64 / 1000.0);
                }
            }
        }
    }
}

impl Drop for NvApiBackend {
    fn drop(&mut self) {
        if let Some(unload) = self.unload {
            unsafe {
                let _ = unload();
            }
        }
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

// ---------------- AMD ADL dynamic bindings ----------------
type AdlAllocFn = unsafe extern "C" fn(size: i32) -> *mut c_void;
type AdlMainControlCreateFn = unsafe extern "C" fn(callback: AdlAllocFn, enum_connected: i32, context: *mut *mut c_void) -> i32;
type AdlMainControlDestroyFn = unsafe extern "C" fn(context: *mut c_void) -> i32;
type AdlAdapterNumberOfAdaptersGetFn = unsafe extern "C" fn(context: *mut c_void, num: *mut i32) -> i32;
type AdlOverdriveNTemperatureGetFn = unsafe extern "C" fn(context: *mut c_void, adapter_idx: i32, temp_type: i32, temp_mc: *mut i32) -> i32;

unsafe extern "C" fn adl_malloc(size: i32) -> *mut c_void {
    if size <= 0 {
        return std::ptr::null_mut();
    }
    let layout = std::alloc::Layout::from_size_align(size as usize, 8).unwrap();
    unsafe { std::alloc::alloc_zeroed(layout) as *mut c_void }
}

struct AmdAdlBackend {
    module: HMODULE,
    context: *mut c_void,
    destroy: Option<AdlMainControlDestroyFn>,
    temp_get: Option<AdlOverdriveNTemperatureGetFn>,
    adapter_count: i32,
}

impl AmdAdlBackend {
    fn try_load() -> Option<Self> {
        let module = unsafe { LoadLibraryW(w!("atiadlxx.dll")) }.ok()?;
        let create_ptr = unsafe {
            GetProcAddress(
                module,
                PCSTR(c"ADL2_Main_Control_Create".as_ptr() as *const u8),
            )
        };
        let Some(create_ptr) = create_ptr else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        };
        let create_fn: AdlMainControlCreateFn = unsafe { std::mem::transmute(create_ptr) };
        let mut context: *mut c_void = std::ptr::null_mut();
        if unsafe { create_fn(adl_malloc, 1, &mut context) } != 0 || context.is_null() {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        }

        let destroy = unsafe {
            GetProcAddress(module, PCSTR(c"ADL2_Main_Control_Destroy".as_ptr() as *const u8))
                .map(|p| std::mem::transmute::<_, AdlMainControlDestroyFn>(p))
        };
        let num_get = unsafe {
            GetProcAddress(
                module,
                PCSTR(c"ADL2_Adapter_NumberOfAdapters_Get".as_ptr() as *const u8),
            )
            .map(|p| std::mem::transmute::<_, AdlAdapterNumberOfAdaptersGetFn>(p))
        };
        let temp_get = unsafe {
            GetProcAddress(
                module,
                PCSTR(c"ADL2_OverdriveN_Temperature_Get".as_ptr() as *const u8),
            )
            .map(|p| std::mem::transmute::<_, AdlOverdriveNTemperatureGetFn>(p))
        };

        let mut adapter_count = 0i32;
        if let Some(f) = num_get {
            unsafe {
                let _ = f(context, &mut adapter_count);
            }
        }

        Some(Self {
            module,
            context,
            destroy,
            temp_get,
            adapter_count,
        })
    }

    fn poll_first_temp(&self) -> (Option<f64>, Option<f64>) {
        let Some(f) = self.temp_get else {
            return (None, None);
        };
        for idx in 0..self.adapter_count.min(8) {
            let mut edge_mc = 0i32;
            // 1 = Edge temperature in millidegrees C, 2 = Hotspot (on supported drivers)
            if unsafe { f(self.context, idx, 1, &mut edge_mc) } == 0 && edge_mc > 0 {
                let edge_c = edge_mc as f64 / 1000.0;
                let mut hot_mc = 0i32;
                let hot_c = if unsafe { f(self.context, idx, 2, &mut hot_mc) } == 0 && hot_mc > 0 {
                    Some(hot_mc as f64 / 1000.0)
                } else {
                    None
                };
                return (Some(edge_c), hot_c);
            }
        }
        (None, None)
    }
}

impl Drop for AmdAdlBackend {
    fn drop(&mut self) {
        if let Some(destroy) = self.destroy {
            unsafe {
                let _ = destroy(self.context);
            }
        }
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

// ---------------- PDH GPU Engine Load + Adapter Memory ----------------
struct PdhGpuLoadQuery {
    query: PDH_HQUERY,
    load_counter: PDH_HCOUNTER,
    vram_counter: Option<PDH_HCOUNTER>,
    shared_counter: Option<PDH_HCOUNTER>,
    buf: Vec<u8>,
}

impl PdhGpuLoadQuery {
    fn new(include_engine_load: bool) -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(None, 0, &mut query) } != 0 {
            return None;
        }
        let mut load_counter = PDH_HCOUNTER::default();
        let has_load = if include_engine_load {
            (unsafe {
                PdhAddEnglishCounterW(
                    query,
                    w!("\\GPU Engine(*)\\Utilization Percentage"),
                    0,
                    &mut load_counter,
                )
            }) == 0
        } else {
            false
        };

        let mut vram_c = PDH_HCOUNTER::default();
        let vram_counter = if unsafe {
            PdhAddEnglishCounterW(
                query,
                w!("\\GPU Adapter Memory(*)\\Dedicated Usage"),
                0,
                &mut vram_c,
            )
        } == 0
        {
            Some(vram_c)
        } else {
            None
        };

        let mut shared_c = PDH_HCOUNTER::default();
        let shared_counter = if unsafe {
            PdhAddEnglishCounterW(
                query,
                w!("\\GPU Adapter Memory(*)\\Shared Usage"),
                0,
                &mut shared_c,
            )
        } == 0
        {
            Some(shared_c)
        } else {
            None
        };

        if !has_load && vram_counter.is_none() && shared_counter.is_none() {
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
            load_counter: if has_load { load_counter } else { PDH_HCOUNTER::default() },
            vram_counter,
            shared_counter,
            buf: Vec::new(),
        })
    }

    fn collect(&mut self) -> (HashMap<(i32, u32), f64>, HashMap<(i32, u32), f64>, HashMap<(i32, u32), f64>) {
        let mut loads = HashMap::new();
        let mut vram = HashMap::new();
        let mut shared = HashMap::new();
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return (loads, vram, shared);
        }
        if !self.load_counter.0.is_null() {
            self.collect_counter_map(self.load_counter, &mut loads, true, 1.0);
        }
        if let Some(vc) = self.vram_counter {
            self.collect_counter_map(vc, &mut vram, false, 1.0 / (1024.0 * 1024.0));
        }
        if let Some(sc) = self.shared_counter {
            self.collect_counter_map(sc, &mut shared, false, 1.0 / (1024.0 * 1024.0));
        }
        (loads, vram, shared)
    }

    fn collect_counter_map(
        &mut self,
        counter: PDH_HCOUNTER,
        map: &mut HashMap<(i32, u32), f64>,
        clamp_100: bool,
        scale: f64,
    ) {
        let mut buf_size = 0u32;
        let mut item_count = 0u32;
        let _ = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                None,
            )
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
            if let Some(luid) = parse_luid_from_pdh_instance(&name) {
                let val = unsafe { item.FmtValue.Anonymous.doubleValue } * scale;
                if val.is_finite() && val >= 0.0 {
                    let entry = map.entry(luid).or_insert(0.0);
                    *entry = if clamp_100 {
                        (*entry + val).min(100.0)
                    } else {
                        *entry + val
                    };
                }
            }
        }
    }
}

impl Drop for PdhGpuLoadQuery {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

pub fn parse_luid_from_pdh_instance(instance: &str) -> Option<(i32, u32)> {
    // Format examples:
    //   "pid_1234_luid_0x00000000_0x00012A34_phys_0_eng_0_engtype_3D"
    //   "luid_0x00000000_0x00012A34_phys_0"
    let marker = "luid_0x";
    let start = instance.find(marker)? + marker.len();
    let rest = &instance[start..];
    let sep = rest.find("_0x")?;
    let high_hex = &rest[..sep];
    let after = &rest[sep + 3..];
    let end = after.find('_').unwrap_or(after.len());
    let low_hex = &after[..end];

    let high = u32::from_str_radix(high_hex, 16).ok()? as i32;
    let low = u32::from_str_radix(low_hex, 16).ok()?;
    Some((high, low))
}

pub struct GpuSampler {
    adapters: Vec<DxgiAdapterInfo>,
    nvapi: Option<NvApiBackend>,
    nvml: Option<NvmlBackend>,
    adl: Option<AmdAdlBackend>,
    pdh_gpu: Option<PdhGpuLoadQuery>,
    need_pdh_engine_load: bool,
}

impl GpuSampler {
    pub fn new() -> Self {
        let adapters = enumerate_dxgi_adapters();
        let has_nvidia = adapters.iter().any(|a| a.vendor_id == 0x10DE);
        let has_amd = adapters.iter().any(|a| a.vendor_id == 0x1002);

        let nvapi = if has_nvidia {
            NvApiBackend::try_load()
        } else {
            None
        };
        let nvml = if has_nvidia {
            NvmlBackend::try_load()
        } else {
            None
        };
        let adl = if has_amd {
            AmdAdlBackend::try_load()
        } else {
            None
        };
        let all_nvidia_covered = nvapi.is_some() && adapters.iter().all(|a| a.vendor_id == 0x10DE);
        let need_pdh_engine_load = !all_nvidia_covered;
        let pdh_gpu = PdhGpuLoadQuery::new(need_pdh_engine_load);

        Self {
            adapters,
            nvapi,
            nvml,
            adl,
            pdh_gpu,
            need_pdh_engine_load,
        }
    }

    pub fn set_pdh_active(&mut self, active: bool) {
        if !active {
            self.pdh_gpu = None;
        } else if self.pdh_gpu.is_none() {
            self.pdh_gpu = PdhGpuLoadQuery::new(self.need_pdh_engine_load);
        }
    }

    pub fn sample(&mut self) -> Vec<GpuReading> {
        let (pdh_loads, pdh_vram, pdh_shared) = self
            .pdh_gpu
            .as_mut()
            .map(|q| q.collect())
            .unwrap_or_default();

        let mut nv_idx = 0usize;
        let mut results = Vec::with_capacity(self.adapters.len());

        for (idx, ad) in self.adapters.iter().enumerate() {
            let vendor = match ad.vendor_id {
                0x10DE => "NVIDIA",
                0x1002 => "AMD",
                0x8086 => "Intel",
                _ => "GPU",
            };

            let luid = (ad.luid.HighPart, ad.luid.LowPart);
            let vram_used_mb = pdh_vram.get(&luid).copied().unwrap_or(0.0);
            let shared_used_mb = pdh_shared.get(&luid).copied().unwrap_or(0.0);
            let mut reading = GpuReading {
                id: format!("gpu.{idx}"),
                name: ad.name.clone(),
                vendor,
                luid,
                vram_total_mb: ad.vram_total_mb,
                vram_used_mb,
                shared_used_mb,
                load_pct: pdh_loads.get(&luid).copied(),
                ..Default::default()
            };

            if ad.vendor_id == 0x10DE {
                if let Some(nv) = &self.nvapi {
                    nv.poll_gpu(nv_idx, &mut reading);
                }
                if let Some(nvml) = &self.nvml {
                    nvml.poll_gpu(nv_idx as u32, &mut reading);
                }
                nv_idx += 1;
            } else if ad.vendor_id == 0x1002 {
                if let Some(adl) = &self.adl {
                    let (t, hot) = adl.poll_first_temp();
                    if t.is_some() {
                        reading.temp_c = t;
                    }
                    if hot.is_some() {
                        reading.hotspot_c = hot;
                    }
                }
            }

            results.push(reading);
        }

        results
    }
}

fn enumerate_dxgi_adapters() -> Vec<DxgiAdapterInfo> {
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut index = 0u32;
    while let Ok(adapter1) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        let Ok(desc) = (unsafe { adapter1.GetDesc1() }) else {
            continue;
        };
        if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
            continue;
        }
        let raw_name = &desc.Description;
        let end = raw_name.iter().position(|&c| c == 0).unwrap_or(raw_name.len());
        let name = String::from_utf16_lossy(&raw_name[..end]).trim().to_string();

        out.push(DxgiAdapterInfo {
            name,
            vendor_id: desc.VendorId,
            luid: desc.AdapterLuid,
            vram_total_mb: desc.DedicatedVideoMemory as f64 / (1024.0 * 1024.0),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_luid_from_pdh_gpu_engine_instance() {
        let inst = "pid_4412_luid_0x00000000_0x00014B2C_phys_0_eng_0_engtype_3D";
        assert_eq!(parse_luid_from_pdh_instance(inst), Some((0, 0x0001_4B2C)));
        assert_eq!(parse_luid_from_pdh_instance("invalid_string"), None);
    }
}
