use crate::model::OsStaticInfo;
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Power::{CallNtPowerInformation, ProcessorInformation};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{
    GetSystemInfo, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::{PCSTR, w};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemProcessorPerformanceInformation {
    idle_time: i64,
    kernel_time: i64,
    user_time: i64,
    dpc_time: i64,
    interrupt_time: i64,
    interrupt_count: u32,
    _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorPowerInformation {
    number: u32,
    max_mhz: u32,
    current_mhz: u32,
    mhz_limit: u32,
    max_idle_state: u32,
    current_idle_state: u32,
}

#[repr(C)]
struct RtlOsVersionInfoExW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
    w_service_pack_major: u16,
    w_service_pack_minor: u16,
    w_suite_mask: u16,
    w_product_type: u8,
    w_reserved: u8,
}

type FnNtQuerySystemInformation = unsafe extern "system" fn(
    system_information_class: u32,
    system_information: *mut c_void,
    system_information_length: u32,
    return_length: *mut u32,
) -> i32;

type FnRtlGetVersion = unsafe extern "system" fn(*mut RtlOsVersionInfoExW) -> i32;

#[derive(Debug, Clone, Default)]
pub struct CpuDynamicSample {
    pub total_load_pct: f64,
    pub per_thread_load_pct: Vec<f64>,
    pub per_core_mhz: Vec<u32>,
    pub max_mhz: u32,
    pub avg_mhz: f64,
}

#[derive(Debug, Clone, Default)]
pub struct MemoryDynamicSample {
    pub load_pct: f64,
    pub total_mb: f64,
    pub used_mb: f64,
    pub available_mb: f64,
    pub commit_total_mb: f64,
    pub commit_limit_mb: f64,
    pub system_cache_mb: f64,
    pub kernel_paged_mb: f64,
    pub kernel_nonpaged_mb: f64,
    pub process_count: u32,
    pub thread_count: u32,
    pub handle_count: u32,
}

pub struct CpuRamSampler {
    prev_total_idle: u64,
    prev_total_kernel: u64,
    prev_total_user: u64,
    prev_per_cpu: Vec<(i64, i64, i64)>,
    logical_count: usize,
    nt_query_sys_info: Option<FnNtQuerySystemInformation>,
    // Pre-allocated scratch buffers to avoid per-tick heap churn.
    per_cpu_buf: Vec<SystemProcessorPerformanceInformation>,
    power_buf: Vec<ProcessorPowerInformation>,
}

impl CpuRamSampler {
    pub fn new(logical_count: usize) -> Self {
        let count = logical_count.max(1);
        let nt_query_sys_info = resolve_nt_query_system_information();
        let mut sampler = Self {
            prev_total_idle: 0,
            prev_total_kernel: 0,
            prev_total_user: 0,
            prev_per_cpu: Vec::new(),
            logical_count: count,
            nt_query_sys_info,
            per_cpu_buf: vec![SystemProcessorPerformanceInformation::default(); count],
            power_buf: vec![ProcessorPowerInformation::default(); count],
        };
        // Prime baseline counters so first visible poll has realistic deltas.
        let _ = sampler.sample_cpu();
        sampler
    }

    pub fn sample_cpu(&mut self) -> CpuDynamicSample {
        let total_load_pct = self.sample_total_load();
        let per_thread_load_pct = self.sample_per_thread_load();
        let (per_core_mhz, max_mhz, avg_mhz) = self.sample_power_frequencies();

        CpuDynamicSample {
            total_load_pct,
            per_thread_load_pct,
            per_core_mhz,
            max_mhz,
            avg_mhz,
        }
    }

    fn sample_total_load(&mut self) -> f64 {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return 0.0;
        }
        let idle_u = ft_to_u64(idle);
        let kernel_u = ft_to_u64(kernel);
        let user_u = ft_to_u64(user);

        if self.prev_total_kernel == 0 && self.prev_total_user == 0 {
            self.prev_total_idle = idle_u;
            self.prev_total_kernel = kernel_u;
            self.prev_total_user = user_u;
            return 0.0;
        }

        let d_idle = idle_u.saturating_sub(self.prev_total_idle);
        let d_kernel = kernel_u.saturating_sub(self.prev_total_kernel);
        let d_user = user_u.saturating_sub(self.prev_total_user);
        self.prev_total_idle = idle_u;
        self.prev_total_kernel = kernel_u;
        self.prev_total_user = user_u;

        let total = d_kernel.saturating_add(d_user);
        if total == 0 {
            return 0.0;
        }
        let busy = total.saturating_sub(d_idle);
        ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
    }

    fn sample_per_thread_load(&mut self) -> Vec<f64> {
        let Some(func) = self.nt_query_sys_info else {
            return Vec::new();
        };

        if self.per_cpu_buf.len() < self.logical_count {
            self.per_cpu_buf
                .resize(self.logical_count, SystemProcessorPerformanceInformation::default());
        }

        let mut ret_len: u32 = 0;
        let buf_bytes = (self.per_cpu_buf.len() * size_of::<SystemProcessorPerformanceInformation>()) as u32;
        // SystemProcessorPerformanceInformation = 8
        let status = unsafe {
            func(
                8,
                self.per_cpu_buf.as_mut_ptr() as *mut c_void,
                buf_bytes,
                &mut ret_len,
            )
        };
        if status < 0 {
            return Vec::new();
        }

        let count = (ret_len as usize / size_of::<SystemProcessorPerformanceInformation>())
            .min(self.per_cpu_buf.len());
        let mut loads = Vec::with_capacity(count);

        if self.prev_per_cpu.len() != count {
            self.prev_per_cpu.clear();
            for i in 0..count {
                let s = self.per_cpu_buf[i];
                self.prev_per_cpu.push((s.idle_time, s.kernel_time, s.user_time));
                loads.push(0.0);
            }
            return loads;
        }

        for i in 0..count {
            let s = self.per_cpu_buf[i];
            let (pi, pk, pu) = self.prev_per_cpu[i];
            let d_idle = s.idle_time.saturating_sub(pi).max(0) as f64;
            let d_kernel = s.kernel_time.saturating_sub(pk).max(0) as f64;
            let d_user = s.user_time.saturating_sub(pu).max(0) as f64;
            self.prev_per_cpu[i] = (s.idle_time, s.kernel_time, s.user_time);

            let total = d_kernel + d_user;
            let pct = if total > 0.0 {
                ((total - d_idle) / total * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            loads.push(pct);
        }

        loads
    }

    fn sample_power_frequencies(&mut self) -> (Vec<u32>, u32, f64) {
        if self.power_buf.len() < self.logical_count {
            self.power_buf
                .resize(self.logical_count, ProcessorPowerInformation::default());
        }
        let bytes = (self.power_buf.len() * size_of::<ProcessorPowerInformation>()) as u32;
        let status = unsafe {
            CallNtPowerInformation(
                ProcessorInformation,
                None,
                0,
                Some(self.power_buf.as_mut_ptr() as *mut c_void),
                bytes,
            )
        };
        if status.0 < 0 {
            return (Vec::new(), 0, 0.0);
        }

        let mut freqs = Vec::with_capacity(self.logical_count);
        let mut max_mhz = 0u32;
        let mut sum = 0u64;
        for info in &self.power_buf {
            freqs.push(info.current_mhz);
            max_mhz = max_mhz.max(info.max_mhz);
            sum += info.current_mhz as u64;
        }
        let avg = if freqs.is_empty() {
            0.0
        } else {
            sum as f64 / freqs.len() as f64
        };
        (freqs, max_mhz, avg)
    }

    pub fn sample_memory(&self) -> MemoryDynamicSample {
        let mut mem = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let mut sample = MemoryDynamicSample::default();
        if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
            const MB: f64 = 1024.0 * 1024.0;
            sample.load_pct = mem.dwMemoryLoad as f64;
            sample.total_mb = mem.ullTotalPhys as f64 / MB;
            sample.available_mb = mem.ullAvailPhys as f64 / MB;
            sample.used_mb = (sample.total_mb - sample.available_mb).max(0.0);
        }

        let mut perf = PERFORMANCE_INFORMATION {
            cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };
        if unsafe { GetPerformanceInfo(&mut perf, perf.cb) }.is_ok() {
            let page_mb = perf.PageSize as f64 / (1024.0 * 1024.0);
            sample.commit_total_mb = perf.CommitTotal as f64 * page_mb;
            sample.commit_limit_mb = perf.CommitLimit as f64 * page_mb;
            sample.system_cache_mb = perf.SystemCache as f64 * page_mb;
            sample.kernel_paged_mb = perf.KernelPaged as f64 * page_mb;
            sample.kernel_nonpaged_mb = perf.KernelNonpaged as f64 * page_mb;
            sample.process_count = perf.ProcessCount;
            sample.thread_count = perf.ThreadCount;
            sample.handle_count = perf.HandleCount;
        }

        sample
    }
}

pub fn query_os_static_info() -> OsStaticInfo {
    let computer_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".to_string());
    let os_name = query_windows_version_string();
    OsStaticInfo {
        os_name,
        computer_name,
    }
}

pub fn uptime_hours() -> f64 {
    let ms = unsafe { GetTickCount64() };
    ms as f64 / 3_600_000.0
}

pub fn logical_processor_count() -> usize {
    let mut sys = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut sys) };
    (sys.dwNumberOfProcessors as usize).max(1)
}

fn query_windows_version_string() -> String {
    let h_ntdll = unsafe { GetModuleHandleW(w!("ntdll.dll")) };
    if let Ok(module) = h_ntdll {
        let proc = unsafe { GetProcAddress(module, PCSTR(c"RtlGetVersion".as_ptr() as *const u8)) };
        if let Some(p) = proc {
            let rtl_get_version: FnRtlGetVersion = unsafe { std::mem::transmute(p) };
            let mut ver = RtlOsVersionInfoExW {
                dw_os_version_info_size: size_of::<RtlOsVersionInfoExW>() as u32,
                dw_major_version: 0,
                dw_minor_version: 0,
                dw_build_number: 0,
                dw_platform_id: 0,
                sz_csd_version: [0; 128],
                w_service_pack_major: 0,
                w_service_pack_minor: 0,
                w_suite_mask: 0,
                w_product_type: 0,
                w_reserved: 0,
            };
            if unsafe { rtl_get_version(&mut ver) } == 0 {
                let win_label = if ver.dw_major_version >= 10 && ver.dw_build_number >= 22000 {
                    "Windows 11"
                } else if ver.dw_major_version >= 10 {
                    "Windows 10"
                } else {
                    "Windows"
                };
                return format!(
                    "{win_label} ({}.{}.{})",
                    ver.dw_major_version, ver.dw_minor_version, ver.dw_build_number
                );
            }
        }
    }
    "Windows x64".to_string()
}

fn resolve_nt_query_system_information() -> Option<FnNtQuerySystemInformation> {
    let h_ntdll = unsafe { GetModuleHandleW(w!("ntdll.dll")) }.ok()?;
    let proc = unsafe {
        GetProcAddress(
            h_ntdll,
            PCSTR(c"NtQuerySystemInformation".as_ptr() as *const u8),
        )
    }?;
    Some(unsafe { std::mem::transmute(proc) })
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

