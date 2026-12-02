use crate::model::{CacheSizes, CpuStaticInfo};
use std::arch::x86_64::{__cpuid, __cpuid_count};
use std::mem::size_of;
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::System::SystemInformation::{
    CacheData, CacheInstruction, CacheUnified, GetLogicalProcessorInformationEx,
    LOGICAL_PROCESSOR_RELATIONSHIP, RelationCache, RelationProcessorCore,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};

/// Reads CPU vendor, brand string, ISA flags, core/thread counts, and L1/L2/L3 cache sizes once.
pub fn query_cpu_static_info() -> CpuStaticInfo {
    let (vendor, features) = read_cpuid_vendor_and_features();
    let brand = read_cpuid_brand();
    let (physical_cores, logical_processors, caches) = read_topology_and_caches();

    CpuStaticInfo {
        vendor,
        brand,
        physical_cores,
        logical_processors,
        base_mhz: 0,
        caches,
        features,
    }
}

pub fn read_cpuid_vendor_and_features() -> (String, Vec<&'static str>) {
    let leaf0 = __cpuid(0);
    let max_leaf = leaf0.eax;
    let mut vendor_bytes = [0u8; 12];
    vendor_bytes[0..4].copy_from_slice(&leaf0.ebx.to_le_bytes());
    vendor_bytes[4..8].copy_from_slice(&leaf0.edx.to_le_bytes());
    vendor_bytes[8..12].copy_from_slice(&leaf0.ecx.to_le_bytes());
    let vendor = String::from_utf8_lossy(&vendor_bytes).trim().to_string();

    let mut features = Vec::with_capacity(16);
    if max_leaf >= 1 {
        let leaf1 = __cpuid(1);
        if (leaf1.edx & (1 << 25)) != 0 {
            features.push("SSE");
        }
        if (leaf1.edx & (1 << 26)) != 0 {
            features.push("SSE2");
        }
        if (leaf1.ecx & (1 << 0)) != 0 {
            features.push("SSE3");
        }
        if (leaf1.ecx & (1 << 9)) != 0 {
            features.push("SSSE3");
        }
        if (leaf1.ecx & (1 << 19)) != 0 {
            features.push("SSE4.1");
        }
        if (leaf1.ecx & (1 << 20)) != 0 {
            features.push("SSE4.2");
        }
        if (leaf1.ecx & (1 << 12)) != 0 {
            features.push("FMA");
        }
        if (leaf1.ecx & (1 << 25)) != 0 {
            features.push("AES");
        }
        if (leaf1.ecx & (1 << 28)) != 0 {
            features.push("AVX");
        }
    }

    if max_leaf >= 7 {
        let leaf7 = __cpuid_count(7, 0);
        if (leaf7.ebx & (1 << 3)) != 0 {
            features.push("BMI1");
        }
        if (leaf7.ebx & (1 << 5)) != 0 {
            features.push("AVX2");
        }
        if (leaf7.ebx & (1 << 8)) != 0 {
            features.push("BMI2");
        }
        if (leaf7.ebx & (1 << 16)) != 0 {
            features.push("AVX-512F");
        }
        if (leaf7.ebx & (1 << 29)) != 0 {
            features.push("SHA");
        }
    }

    let ext0 = __cpuid(0x8000_0000);
    if ext0.eax >= 0x8000_0001 {
        let ext1 = __cpuid(0x8000_0001);
        if (ext1.edx & (1 << 29)) != 0 {
            features.push("x86-64");
        }
    }

    (vendor, features)
}

pub fn read_cpuid_brand() -> String {
    let ext0 = __cpuid(0x8000_0000);
    if ext0.eax < 0x8000_0004 {
        return "Unknown x86_64 Processor".to_string();
    }

    let mut raw = [0u8; 48];
    for (idx, leaf) in [0x8000_0002u32, 0x8000_0003, 0x8000_0004]
        .iter()
        .enumerate()
    {
        let res = __cpuid(*leaf);
        let base = idx * 16;
        raw[base..base + 4].copy_from_slice(&res.eax.to_le_bytes());
        raw[base + 4..base + 8].copy_from_slice(&res.ebx.to_le_bytes());
        raw[base + 8..base + 12].copy_from_slice(&res.ecx.to_le_bytes());
        raw[base + 12..base + 16].copy_from_slice(&res.edx.to_le_bytes());
    }

    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn read_topology_and_caches() -> (u32, u32, CacheSizes) {
    let cores = query_relationship_buf(RelationProcessorCore);
    let caches_buf = query_relationship_buf(RelationCache);

    let mut physical_cores = 0u32;
    let mut logical_processors = 0u32;

    iterate_proc_info(&cores, |info| {
        if info.Relationship == RelationProcessorCore {
            physical_cores += 1;
            let proc_rel = unsafe { &info.Anonymous.Processor };
            let count = proc_rel.GroupCount as usize;
            for i in 0..count {
                let gm = unsafe { *proc_rel.GroupMask.as_ptr().add(i) };
                logical_processors += gm.Mask.count_ones();
            }
        }
    });

    let mut caches = CacheSizes::default();
    // Deduplicate shared caches using total group mask + level + type.
    let mut seen_l2 = Vec::<(u16, usize)>::new();
    let mut seen_l3 = Vec::<(u16, usize)>::new();

    iterate_proc_info(&caches_buf, |info| {
        if info.Relationship == RelationCache {
            let c = unsafe { &info.Anonymous.Cache };
            let kb = c.CacheSize / 1024;
            let key = unsafe { (c.Anonymous.GroupMask.Group, c.Anonymous.GroupMask.Mask) };
            match c.Level {
                1 => {
                    if c.Type == CacheData {
                        caches.l1_data_kb += kb;
                    } else if c.Type == CacheInstruction {
                        caches.l1_inst_kb += kb;
                    } else if c.Type == CacheUnified {
                        caches.l1_data_kb += kb;
                    }
                }
                2 => {
                    if !seen_l2.contains(&key) {
                        seen_l2.push(key);
                        caches.l2_kb += kb;
                    }
                }
                3 => {
                    if !seen_l3.contains(&key) {
                        seen_l3.push(key);
                        caches.l3_kb += kb;
                    }
                }
                _ => {}
            }
        }
    });

    if logical_processors == 0 {
        logical_processors = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1);
    }
    if physical_cores == 0 {
        physical_cores = logical_processors;
    }

    (physical_cores, logical_processors, caches)
}

fn query_relationship_buf(rel: LOGICAL_PROCESSOR_RELATIONSHIP) -> Vec<u8> {
    let mut len: u32 = 0;
    let res = unsafe { GetLogicalProcessorInformationEx(rel, None, &mut len) };
    if res.is_ok() || len == 0 {
        return Vec::new();
    }
    let err = windows::core::Error::from_thread();
    if err.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult() {
        return Vec::new();
    }
    let mut buf = vec![0u8; len as usize];
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            rel,
            Some(buf.as_mut_ptr() as *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX),
            &mut len,
        )
    };
    if ok.is_ok() {
        buf.truncate(len as usize);
        buf
    } else {
        Vec::new()
    }
}

fn iterate_proc_info<F: FnMut(&SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX)>(buf: &[u8], mut f: F) {
    let mut offset = 0usize;
    while offset + size_of::<u32>() * 2 <= buf.len() {
        let info = unsafe { &*(buf.as_ptr().add(offset) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX) };
        let stride = info.Size as usize;
        if stride == 0 || offset + stride > buf.len() {
            break;
        }
        f(info);
        offset += stride;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpuid_returns_valid_vendor_and_brand() {
        let info = query_cpu_static_info();
        assert!(!info.vendor.is_empty());
        assert!(!info.brand.is_empty());
        assert!(info.physical_cores >= 1);
        assert!(info.logical_processors >= info.physical_cores);
        assert!(info.features.contains(&"SSE2"));
        assert!(info.features.contains(&"x86-64"));
    }
}

