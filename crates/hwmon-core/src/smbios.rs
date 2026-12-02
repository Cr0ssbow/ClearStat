use crate::model::{BaseboardInfo, BiosInfo, MemoryModuleInfo, SmbiosInfo};
use windows::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

/// Queries SMBIOS raw table via `GetSystemFirmwareTable('RSMB', 0)` once at startup.
pub fn query_smbios() -> SmbiosInfo {
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    if size <= 8 {
        return SmbiosInfo::default();
    }
    let mut buf = vec![0u8; size as usize];
    let written = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut buf)) };
    if written <= 8 {
        return SmbiosInfo::default();
    }
    buf.truncate(written as usize);
    parse_smbios_raw(&buf)
}

/// Parses a Windows `RawSMBIOSData` buffer (`8-byte header + SMBIOSTableData`).
pub fn parse_smbios_raw(buf: &[u8]) -> SmbiosInfo {
    if buf.len() < 8 {
        return SmbiosInfo::default();
    }

    let major_version = buf[1];
    let minor_version = buf[2];
    let table_len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    let end = (8 + table_len).min(buf.len());
    let table = &buf[8..end];

    let mut info = SmbiosInfo {
        major_version,
        minor_version,
        ..Default::default()
    };

    let mut offset = 0usize;
    while offset + 4 <= table.len() {
        let struct_type = table[offset];
        let struct_len = table[offset + 1] as usize;
        if struct_len < 4 || offset + struct_len > table.len() {
            break;
        }

        let formatted = &table[offset..offset + struct_len];
        let mut strings_start = offset + struct_len;
        let strings = parse_string_table(table, &mut strings_start);
        offset = strings_start;

        match struct_type {
            0 => parse_type0_bios(formatted, &strings, &mut info.bios),
            1 => parse_type1_system(formatted, &strings, &mut info.baseboard),
            2 => parse_type2_baseboard(formatted, &strings, &mut info.baseboard),
            17 => {
                if let Some(dimm) = parse_type17_memory(formatted, &strings) {
                    info.memory_modules.push(dimm);
                }
            }
            127 => break, // End-of-table
            _ => {}
        }
    }

    info
}

fn parse_string_table<'a>(table: &'a [u8], pos: &mut usize) -> Vec<&'a str> {
    let mut strings = Vec::new();
    let mut cursor = *pos;

    if cursor + 1 < table.len() && table[cursor] == 0 && table[cursor + 1] == 0 {
        *pos = cursor + 2;
        return strings;
    }

    while cursor < table.len() {
        if table[cursor] == 0 {
            cursor += 1;
            break;
        }
        let start = cursor;
        while cursor < table.len() && table[cursor] != 0 {
            cursor += 1;
        }
        let s = std::str::from_utf8(&table[start..cursor])
            .unwrap_or("")
            .trim();
        strings.push(s);
        if cursor < table.len() {
            cursor += 1; // skip NUL terminator
        }
        if cursor < table.len() && table[cursor] == 0 {
            cursor += 1; // double NUL ends string section
            break;
        }
    }

    *pos = cursor;
    strings
}

fn get_str(formatted: &[u8], offset: usize, strings: &[&str]) -> String {
    if offset >= formatted.len() {
        return String::new();
    }
    let idx = formatted[offset] as usize;
    if idx == 0 || idx > strings.len() {
        return String::new();
    }
    let s = strings[idx - 1].trim();
    if is_placeholder(s) {
        String::new()
    } else {
        s.to_string()
    }
}

fn is_placeholder(s: &str) -> bool {
    s.is_empty()
        || s.eq_ignore_ascii_case("to be filled by o.e.m.")
        || s.eq_ignore_ascii_case("default string")
        || s.eq_ignore_ascii_case("not specified")
        || s.eq_ignore_ascii_case("unknown")
}

fn u16_at(buf: &[u8], off: usize) -> u16 {
    if off + 2 <= buf.len() {
        u16::from_le_bytes([buf[off], buf[off + 1]])
    } else {
        0
    }
}

fn u32_at(buf: &[u8], off: usize) -> u32 {
    if off + 4 <= buf.len() {
        u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    } else {
        0
    }
}

fn parse_type0_bios(formatted: &[u8], strings: &[&str], bios: &mut BiosInfo) {
    bios.vendor = get_str(formatted, 0x04, strings);
    bios.version = get_str(formatted, 0x05, strings);
    bios.release_date = get_str(formatted, 0x08, strings);
}

fn parse_type1_system(formatted: &[u8], strings: &[&str], board: &mut BaseboardInfo) {
    board.system_manufacturer = get_str(formatted, 0x04, strings);
    board.system_product = get_str(formatted, 0x05, strings);
}

fn parse_type2_baseboard(formatted: &[u8], strings: &[&str], board: &mut BaseboardInfo) {
    board.manufacturer = get_str(formatted, 0x04, strings);
    board.product = get_str(formatted, 0x05, strings);
    board.version = get_str(formatted, 0x06, strings);
}

fn parse_type17_memory(formatted: &[u8], strings: &[&str]) -> Option<MemoryModuleInfo> {
    if formatted.len() < 0x15 {
        return None;
    }

    let raw_size = u16_at(formatted, 0x0C);
    let size_mb = if raw_size == 0 || raw_size == 0xFFFF {
        0
    } else if raw_size == 0x7FFF {
        // Extended Size (SMBIOS 2.7+), bit 31 reserved, bits 30..0 in MB
        (u32_at(formatted, 0x1C) & 0x7FFF_FFFF) as u64
    } else if (raw_size & 0x8000) != 0 {
        // Bit 15 set => size is in KB
        ((raw_size & 0x7FFF) as u64) / 1024
    } else {
        raw_size as u64
    };

    let device_locator = get_str(formatted, 0x10, strings);
    let bank_locator = get_str(formatted, 0x11, strings);
    let mem_type_byte = if formatted.len() > 0x12 {
        formatted[0x12]
    } else {
        0
    };
    let speed_mts = u16_at(formatted, 0x15) as u32;
    let manufacturer = get_str(formatted, 0x17, strings);
    let part_number = get_str(formatted, 0x1A, strings);
    let mut configured_speed_mts = u16_at(formatted, 0x20) as u32;

    // SMBIOS 3.4+ Extended Speed / Configured Speed when >= 65535
    let speed_mts = if speed_mts == 0xFFFF && formatted.len() >= 0x58 {
        u32_at(formatted, 0x54)
    } else {
        speed_mts
    };
    if configured_speed_mts == 0xFFFF && formatted.len() >= 0x5C {
        configured_speed_mts = u32_at(formatted, 0x58);
    }

    // Skip completely empty slots with no locator & no size
    if size_mb == 0 && device_locator.is_empty() {
        return None;
    }

    Some(MemoryModuleInfo {
        device_locator,
        bank_locator,
        size_mb,
        speed_mts,
        configured_speed_mts,
        manufacturer,
        part_number,
        memory_type: decode_memory_type(mem_type_byte).to_string(),
    })
}

fn decode_memory_type(code: u8) -> &'static str {
    match code {
        0x12 => "DDR",
        0x13 => "DDR2",
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "DRAM",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_smbios_packet(structures: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + structures.len());
        out.push(0); // Used20CallingMethod
        out.push(3); // Major 3
        out.push(5); // Minor 5
        out.push(0); // DmiRevision
        out.extend_from_slice(&(structures.len() as u32).to_le_bytes());
        out.extend_from_slice(structures);
        out
    }

    #[test]
    fn parses_bios_baseboard_and_ddr5_dimm() {
        let mut s = Vec::new();
        // Type 0: BIOS (len 0x12)
        let mut t0 = vec![0u8; 0x12];
        t0[0] = 0;
        t0[1] = 0x12;
        t0[0x04] = 1; // vendor
        t0[0x05] = 2; // version
        t0[0x08] = 3; // date
        s.extend_from_slice(&t0);
        s.extend_from_slice(b"American Megatrends Inc.\0F20\001/15/2025\0\0");

        // Type 2: Baseboard (len 0x08)
        let mut t2 = vec![0u8; 0x08];
        t2[0] = 2;
        t2[1] = 0x08;
        t2[0x04] = 1;
        t2[0x05] = 2;
        t2[0x06] = 3;
        s.extend_from_slice(&t2);
        s.extend_from_slice(b"ASUSTeK COMPUTER INC.\0ROG STRIX Z790-E\0Rev 1.xx\0\0");

        // Type 17: 32768 MB DDR5 @ 6000 MT/s (len 0x28)
        let mut t17 = vec![0u8; 0x28];
        t17[0] = 17;
        t17[1] = 0x28;
        t17[0x0C..0x0E].copy_from_slice(&0x7FFFu16.to_le_bytes()); // extended size
        t17[0x10] = 1; // device locator
        t17[0x11] = 2; // bank locator
        t17[0x12] = 0x22; // DDR5
        t17[0x15..0x17].copy_from_slice(&4800u16.to_le_bytes());
        t17[0x17] = 3; // manufacturer
        t17[0x1A] = 4; // part number
        t17[0x1C..0x20].copy_from_slice(&32768u32.to_le_bytes());
        t17[0x20..0x22].copy_from_slice(&6000u16.to_le_bytes());
        s.extend_from_slice(&t17);
        s.extend_from_slice(b"DIMM_B2\0BANK 1\0G.Skill\0F5-6000J3038F16G\0\0");

        // Type 127: End of table
        s.extend_from_slice(&[127, 4, 0, 0, 0, 0]);

        let raw = build_smbios_packet(&s);
        let parsed = parse_smbios_raw(&raw);

        assert_eq!(parsed.major_version, 3);
        assert_eq!(parsed.minor_version, 5);
        assert_eq!(parsed.bios.vendor, "American Megatrends Inc.");
        assert_eq!(parsed.bios.version, "F20");
        assert_eq!(parsed.baseboard.manufacturer, "ASUSTeK COMPUTER INC.");
        assert_eq!(parsed.baseboard.product, "ROG STRIX Z790-E");
        assert_eq!(parsed.memory_modules.len(), 1);
        let dimm = &parsed.memory_modules[0];
        assert_eq!(dimm.size_mb, 32768);
        assert_eq!(dimm.memory_type, "DDR5");
        assert_eq!(dimm.speed_mts, 4800);
        assert_eq!(dimm.configured_speed_mts, 6000);
        assert_eq!(dimm.manufacturer, "G.Skill");
        assert_eq!(dimm.device_locator, "DIMM_B2");
    }

    #[test]
    fn handles_truncated_or_empty_smbios_gracefully() {
        assert_eq!(parse_smbios_raw(&[]), SmbiosInfo::default());
        assert_eq!(parse_smbios_raw(&[0, 3, 0, 0, 200, 0, 0, 0, 17, 2]), SmbiosInfo {
            major_version: 3,
            minor_version: 0,
            ..Default::default()
        });
    }
}

