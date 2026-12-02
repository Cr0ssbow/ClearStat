use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

#[derive(Debug, Clone, Default)]
pub struct NetworkAdapterReading {
    pub luid: u64,
    pub name: String,
    pub link_mbps: f64,
    pub rx_kb_s: f64,
    pub tx_kb_s: f64,
}

pub struct NetworkSampler {
    prev_bytes: HashMap<u64, (u64, u64)>,
    last_time: Option<Instant>,
}

impl NetworkSampler {
    pub fn new() -> Self {
        let mut s = Self {
            prev_bytes: HashMap::new(),
            last_time: None,
        };
        let _ = s.sample();
        s
    }

    pub fn sample(&mut self) -> Vec<NetworkAdapterReading> {
        let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if unsafe { GetIfTable2(&mut table_ptr) }.is_err() || table_ptr.is_null() {
            return Vec::new();
        }

        let now = Instant::now();
        let dt = self
            .last_time
            .map(|t| (now - t).as_secs_f64())
            .unwrap_or(0.0);
        self.last_time = Some(now);

        let mut readings = Vec::new();
        unsafe {
            let table = &*table_ptr;
            let count = table.NumEntries as usize;
            let rows = std::slice::from_raw_parts(table.Table.as_ptr(), count);

            for row in rows {
                // Skip loopback (24) and disconnected interfaces
                if row.Type == 24 || row.OperStatus != IfOperStatusUp {
                    continue;
                }
                // Filter virtual/filter miniports that aren't real hardware interfaces
                let flags = row.InterfaceAndOperStatusFlags;
                if (flags._bitfield & 0x01) == 0 {
                    // HardwareInterface bit 0 == 0 -> software/virtual filter
                    continue;
                }

                let luid = row.InterfaceLuid.Value;
                let alias_end = row
                    .Alias
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(row.Alias.len());
                let name = String::from_utf16_lossy(&row.Alias[..alias_end])
                    .trim()
                    .to_string();
                let desc_end = row
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(row.Description.len());
                let desc = String::from_utf16_lossy(&row.Description[..desc_end])
                    .trim()
                    .to_string();
                let display = if !name.is_empty() && !desc.is_empty() {
                    format!("{name} ({desc})")
                } else if !desc.is_empty() {
                    desc
                } else {
                    name
                };

                let rx_total = row.InOctets;
                let tx_total = row.OutOctets;
                let (rx_kb_s, tx_kb_s) = if dt > 0.05 {
                    if let Some(&(prev_rx, prev_tx)) = self.prev_bytes.get(&luid) {
                        let d_rx = rx_total.saturating_sub(prev_rx) as f64;
                        let d_tx = tx_total.saturating_sub(prev_tx) as f64;
                        (d_rx / 1024.0 / dt, d_tx / 1024.0 / dt)
                    } else {
                        (0.0, 0.0)
                    }
                } else {
                    (0.0, 0.0)
                };
                self.prev_bytes.insert(luid, (rx_total, tx_total));

                let link_mbps = if row.TransmitLinkSpeed > 0 && row.TransmitLinkSpeed < u64::MAX {
                    row.TransmitLinkSpeed as f64 / 1_000_000.0
                } else {
                    0.0
                };

                readings.push(NetworkAdapterReading {
                    luid,
                    name: display,
                    link_mbps,
                    rx_kb_s,
                    tx_kb_s,
                });
            }

            FreeMibTable(table_ptr as *const _);
        }

        readings
    }
}

