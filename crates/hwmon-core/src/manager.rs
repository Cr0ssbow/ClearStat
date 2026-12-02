use crate::battery::sample_batteries;
use crate::cpu_ram::{CpuRamSampler, logical_processor_count, query_os_static_info, uptime_hours};
use crate::cpuid::query_cpu_static_info;
use crate::gpu::GpuSampler;
use crate::model::{
    PollInterval, SensorGroup, SensorKind, SensorTree, SensorUnit, SubsystemFlags,
    SystemStaticInfo,
};
use crate::network::NetworkSampler;
use crate::peripherals::{PeripheralDevice, PeripheralMonitor, TransportPreference};
use crate::smbios::query_smbios;
use crate::storage::StorageSampler;

/// Central telemetry manager owning cached static hardware descriptors and dynamic samplers.
pub struct TelemetryManager {
    poll_interval: PollInterval,
    subsystems: SubsystemFlags,
    tree: SensorTree,
    cpu_ram: CpuRamSampler,
    gpu: GpuSampler,
    storage: StorageSampler,
    network: NetworkSampler,
    peripherals: PeripheralMonitor,
    background_tray_mode: bool,
}

impl TelemetryManager {
    pub fn new(poll_interval: PollInterval, subsystems: SubsystemFlags) -> Self {
        let mut cpu = query_cpu_static_info();
        let smbios = query_smbios();
        let os = query_os_static_info();
        let logical = (cpu.logical_processors as usize).max(logical_processor_count());
        let mut cpu_ram = CpuRamSampler::new(logical);
        let initial_cpu = cpu_ram.sample_cpu();
        if cpu.base_mhz == 0 {
            cpu.base_mhz = initial_cpu.max_mhz;
        }

        let static_info = SystemStaticInfo { cpu, smbios, os };
        let tree = SensorTree {
            roots: Vec::new(),
            static_info,
            sample_count: 0,
        };

        let mut manager = Self {
            poll_interval,
            subsystems,
            tree,
            cpu_ram,
            gpu: GpuSampler::new(),
            storage: StorageSampler::new(),
            network: NetworkSampler::new(),
            peripherals: PeripheralMonitor::new(),
            background_tray_mode: false,
        };
        manager.build_static_groups();
        manager
    }

    pub fn poll_interval(&self) -> PollInterval {
        self.poll_interval
    }

    pub fn set_poll_interval(&mut self, interval: PollInterval) {
        self.poll_interval = interval;
    }

    pub fn subsystems(&self) -> SubsystemFlags {
        self.subsystems
    }

    pub fn set_subsystems(&mut self, flags: SubsystemFlags) {
        self.subsystems = flags;
    }

    pub fn tree(&self) -> &SensorTree {
        &self.tree
    }

    pub fn tree_mut(&mut self) -> &mut SensorTree {
        &mut self.tree
    }

    pub fn set_background_tray_mode(&mut self, in_tray: bool) {
        self.background_tray_mode = in_tray;
        self.gpu.set_pdh_active(!in_tray);
        self.storage.set_pdh_active(!in_tray);
    }

    pub fn peripherals(&self) -> &[PeripheralDevice] {
        self.peripherals.devices()
    }

    pub fn set_peripheral_transports(
        &mut self,
        overrides: std::collections::HashMap<String, TransportPreference>,
    ) {
        self.peripherals.set_transport_overrides(overrides);
    }

    pub fn force_refresh_peripherals(&mut self) -> &[PeripheralDevice] {
        self.peripherals.force_refresh()
    }

    pub fn poll_now(&mut self) -> &SensorTree {
        self.tree.sample_count += 1;

        self.poll_system_group();
        if self.subsystems.cpu {
            self.poll_cpu_group();
        }
        if self.subsystems.memory {
            self.poll_memory_group();
        }
        if self.subsystems.gpu {
            self.poll_gpu_groups();
        }
        self.poll_peripherals_group();
        if !self.background_tray_mode {
            if self.subsystems.storage {
                self.poll_storage_groups();
            }
            if self.subsystems.network {
                self.poll_network_group();
            }
            if self.subsystems.battery {
                self.poll_battery_group();
            }
        }

        &self.tree
    }

    fn build_static_groups(&mut self) {
        let sys_name = if !self.tree.static_info.smbios.baseboard.product.is_empty() {
            format!(
                "{} {}",
                self.tree.static_info.smbios.baseboard.manufacturer,
                self.tree.static_info.smbios.baseboard.product
            )
            .trim()
            .to_string()
        } else {
            self.tree.static_info.os.computer_name.clone()
        };

        let mut system_group = SensorGroup::new(
            "system",
            format!("Система — {sys_name}"),
            format!("System — {sys_name}"),
            "system",
        );
        system_group.upsert_text(
            "sys.os",
            "Операционная система",
            "Operating System",
            self.tree.static_info.os.os_name.clone(),
        );
        if !self.tree.static_info.smbios.bios.version.is_empty() {
            system_group.upsert_text(
                "sys.bios",
                "BIOS",
                "BIOS",
                format!(
                    "{} ({})",
                    self.tree.static_info.smbios.bios.version,
                    self.tree.static_info.smbios.bios.release_date
                ),
            );
        }
        if !self.tree.static_info.smbios.baseboard.product.is_empty() {
            system_group.upsert_text(
                "sys.board",
                "Материнская плата",
                "Motherboard",
                format!(
                    "{} {}",
                    self.tree.static_info.smbios.baseboard.manufacturer,
                    self.tree.static_info.smbios.baseboard.product
                )
                .trim(),
            );
        }

        let cpu_title = self.tree.static_info.cpu.brand.clone();
        let mut cpu_group = SensorGroup::new("cpu", cpu_title.clone(), cpu_title, "cpu");
        cpu_group.upsert_text(
            "cpu.topology",
            "Ядра / Потоки",
            "Cores / Threads",
            format!(
                "{} / {}",
                self.tree.static_info.cpu.physical_cores,
                self.tree.static_info.cpu.logical_processors
            ),
        );
        let c = &self.tree.static_info.cpu.caches;
        cpu_group.upsert_text(
            "cpu.caches",
            "Кэш L1 / L2 / L3",
            "Cache L1 / L2 / L3",
            format!(
                "{} KB / {} KB / {:.1} MB",
                c.l1_data_kb + c.l1_inst_kb,
                c.l2_kb,
                c.l3_kb as f64 / 1024.0
            ),
        );
        cpu_group.upsert_text(
            "cpu.isa",
            "Инструкции",
            "Instructions",
            self.tree.static_info.cpu.features.join(", "),
        );

        let mut mem_group = SensorGroup::new(
            "memory",
            "Оперативная память (RAM)",
            "System Memory (RAM)",
            "memory",
        );
        for (i, dimm) in self.tree.static_info.smbios.memory_modules.iter().enumerate() {
            if dimm.size_mb == 0 {
                continue;
            }
            let speed = if dimm.configured_speed_mts > 0 {
                dimm.configured_speed_mts
            } else {
                dimm.speed_mts
            };
            let label = match (dimm.device_locator.is_empty(), dimm.bank_locator.is_empty()) {
                (false, false) => format!("{} ({})", dimm.device_locator, dimm.bank_locator),
                (false, true) => dimm.device_locator.clone(),
                _ => format!("DIMM #{i}"),
            };
            mem_group.upsert_text(
                &format!("mem.dimm.{i}"),
                &format!("Модуль {label}"),
                &format!("Module {label}"),
                format!(
                    "{:.0} GB {} @ {} MT/s ({} {})",
                    dimm.size_mb as f64 / 1024.0,
                    dimm.memory_type,
                    speed,
                    dimm.manufacturer,
                    dimm.part_number
                )
                .trim()
                .to_string(),
            );
        }

        self.tree.roots = vec![system_group, cpu_group, mem_group];
    }

    fn ensure_root_group(
        &mut self,
        id: &str,
        name_ru: &str,
        name_en: &str,
        icon_key: &'static str,
    ) -> &mut SensorGroup {
        if let Some(idx) = self.tree.roots.iter().position(|g| g.id == id) {
            return &mut self.tree.roots[idx];
        }
        self.tree
            .roots
            .push(SensorGroup::new(id, name_ru, name_en, icon_key));
        let last = self.tree.roots.len() - 1;
        &mut self.tree.roots[last]
    }

    fn poll_system_group(&mut self) {
        let up = uptime_hours();
        let g = self.ensure_root_group("system", "Система", "System", "system");
        g.upsert_numeric(
            "sys.uptime",
            "Время работы",
            "System Uptime",
            SensorKind::Duration,
            up,
            SensorUnit::Hours,
            2,
        );
    }

    fn poll_cpu_group(&mut self) {
        let sample = self.cpu_ram.sample_cpu();
        let g = self.ensure_root_group("cpu", "Процессор", "Processor", "cpu");
        g.upsert_numeric(
            "cpu.load.total",
            "Общая загрузка CPU",
            "CPU Total Utilization",
            SensorKind::Load,
            sample.total_load_pct,
            SensorUnit::Percent,
            1,
        );
        if sample.avg_mhz > 0.0 {
            g.upsert_numeric(
                "cpu.clock.avg",
                "Средняя частота CPU",
                "CPU Average Clock",
                SensorKind::Clock,
                sample.avg_mhz,
                SensorUnit::Mhz,
                0,
            );
        }

        let loads_idx = g
            .children
            .iter()
            .position(|c| c.id == "cpu.threads")
            .unwrap_or_else(|| {
                g.children.push(SensorGroup::new(
                    "cpu.threads",
                    "Загрузка по потокам",
                    "Per-Thread Load",
                    "cpu",
                ));
                g.children.len() - 1
            });
        let threads_group = &mut g.children[loads_idx];
        for (i, load) in sample.per_thread_load_pct.iter().enumerate() {
            threads_group.upsert_numeric(
                &format!("cpu.thread.{i}.load"),
                &format!("Поток #{i} Загрузка"),
                &format!("Thread #{i} Load"),
                SensorKind::Load,
                *load,
                SensorUnit::Percent,
                1,
            );
        }

        let clocks_idx = g
            .children
            .iter()
            .position(|c| c.id == "cpu.clocks")
            .unwrap_or_else(|| {
                g.children.push(SensorGroup::new(
                    "cpu.clocks",
                    "Частоты по ядрам",
                    "Per-Core Clocks",
                    "clock",
                ));
                g.children.len() - 1
            });
        let clocks_group = &mut g.children[clocks_idx];
        for (i, mhz) in sample.per_core_mhz.iter().enumerate() {
            clocks_group.upsert_numeric(
                &format!("cpu.core.{i}.mhz"),
                &format!("CPU #{i} Частота"),
                &format!("CPU #{i} Clock"),
                SensorKind::Clock,
                *mhz as f64,
                SensorUnit::Mhz,
                0,
            );
        }
    }

    fn poll_memory_group(&mut self) {
        let mem = self.cpu_ram.sample_memory();
        let g = self.ensure_root_group(
            "memory",
            "Оперативная память (RAM)",
            "System Memory (RAM)",
            "memory",
        );
        g.upsert_numeric(
            "mem.load",
            "Загрузка памяти",
            "Memory Load",
            SensorKind::Load,
            mem.load_pct,
            SensorUnit::Percent,
            1,
        );
        g.upsert_numeric(
            "mem.used",
            "Использовано RAM",
            "Physical Memory Used",
            SensorKind::Memory,
            mem.used_mb / 1024.0,
            SensorUnit::Gigabytes,
            2,
        );
        g.upsert_numeric(
            "mem.avail",
            "Доступно RAM",
            "Physical Memory Available",
            SensorKind::Memory,
            mem.available_mb / 1024.0,
            SensorUnit::Gigabytes,
            2,
        );
        g.upsert_numeric(
            "mem.commit",
            "Выделено (Commit)",
            "Virtual Commit Charge",
            SensorKind::Memory,
            mem.commit_total_mb / 1024.0,
            SensorUnit::Gigabytes,
            2,
        );
        g.upsert_numeric(
            "mem.cache",
            "Системный кэш",
            "System Cache",
            SensorKind::Memory,
            mem.system_cache_mb,
            SensorUnit::Megabytes,
            0,
        );
        g.upsert_numeric(
            "mem.kernel.paged",
            "Выгружаемый пул ядра",
            "Kernel Paged Pool",
            SensorKind::Memory,
            mem.kernel_paged_mb,
            SensorUnit::Megabytes,
            0,
        );
        g.upsert_numeric(
            "mem.processes",
            "Процессы",
            "Processes",
            SensorKind::Info,
            mem.process_count as f64,
            SensorUnit::Count,
            0,
        );
        g.upsert_numeric(
            "mem.threads",
            "Потоки ОС",
            "OS Threads",
            SensorKind::Info,
            mem.thread_count as f64,
            SensorUnit::Count,
            0,
        );
        g.upsert_numeric(
            "mem.handles",
            "Дескрипторы",
            "Handles",
            SensorKind::Info,
            mem.handle_count as f64,
            SensorUnit::Count,
            0,
        );
    }

    fn poll_gpu_groups(&mut self) {
        let gpus = self.gpu.sample();
        for gpu in gpus {
            let group_id = gpu.id.clone();
            let title = format!("GPU — {}", gpu.name);
            let g = self.ensure_root_group(&group_id, &title, &title, "gpu");
            g.upsert_text("gpu.vendor", "Производитель", "Vendor", gpu.vendor);
            if let Some(temp) = gpu.temp_c {
                g.upsert_numeric(
                    &format!("{group_id}.temp"),
                    "Температура GPU",
                    "GPU Temperature",
                    SensorKind::Temperature,
                    temp,
                    SensorUnit::Celsius,
                    1,
                );
            }
            if let Some(hot) = gpu.hotspot_c {
                g.upsert_numeric(
                    &format!("{group_id}.hotspot"),
                    "GPU Hot Spot",
                    "GPU Hot Spot",
                    SensorKind::Temperature,
                    hot,
                    SensorUnit::Celsius,
                    1,
                );
            }
            if let Some(load) = gpu.load_pct {
                g.upsert_numeric(
                    &format!("{group_id}.load"),
                    "Загрузка ядра GPU",
                    "GPU Core Load",
                    SensorKind::Load,
                    load,
                    SensorUnit::Percent,
                    1,
                );
            }
            if let Some(clk) = gpu.core_clock_mhz {
                g.upsert_numeric(
                    &format!("{group_id}.clock.core"),
                    "Частота ядра GPU",
                    "GPU Core Clock",
                    SensorKind::Clock,
                    clk,
                    SensorUnit::Mhz,
                    0,
                );
            }
            if let Some(mclk) = gpu.mem_clock_mhz {
                g.upsert_numeric(
                    &format!("{group_id}.clock.mem"),
                    "Частота памяти GPU",
                    "GPU Memory Clock",
                    SensorKind::Clock,
                    mclk,
                    SensorUnit::Mhz,
                    0,
                );
            }
            if let Some(pwr) = gpu.power_w {
                g.upsert_numeric(
                    &format!("{group_id}.power"),
                    "Потребление GPU",
                    "GPU Power Draw",
                    SensorKind::Power,
                    pwr,
                    SensorUnit::Watts,
                    1,
                );
            }
            if let Some(rpm) = gpu.fan_rpm {
                g.upsert_numeric(
                    &format!("{group_id}.fan.rpm"),
                    "Вентилятор GPU",
                    "GPU Fan Speed",
                    SensorKind::Fan,
                    rpm,
                    SensorUnit::Rpm,
                    0,
                );
            }
            if let Some(fpct) = gpu.fan_pct {
                g.upsert_numeric(
                    &format!("{group_id}.fan.pct"),
                    "Вентилятор GPU (%)",
                    "GPU Fan Duty",
                    SensorKind::Fan,
                    fpct,
                    SensorUnit::Percent,
                    0,
                );
            }
            if gpu.vram_total_mb > 0.0 {
                g.upsert_numeric(
                    &format!("{group_id}.vram.used"),
                    "Видеопамять (VRAM)",
                    "Dedicated VRAM Used",
                    SensorKind::Memory,
                    gpu.vram_used_mb,
                    SensorUnit::Megabytes,
                    0,
                );
                g.upsert_text(
                    &format!("{group_id}.vram.total"),
                    "Всего VRAM",
                    "Total Dedicated VRAM",
                    format!("{:.0} MB", gpu.vram_total_mb),
                );
            }
            if gpu.shared_used_mb > 0.0 {
                g.upsert_numeric(
                    &format!("{group_id}.vram.shared"),
                    "Общая память GPU",
                    "Shared GPU Memory",
                    SensorKind::Memory,
                    gpu.shared_used_mb,
                    SensorUnit::Megabytes,
                    0,
                );
            }
        }
    }

    fn poll_storage_groups(&mut self) {
        let drives = self.storage.sample();
        if drives.is_empty() {
            return;
        }
        let parent = self.ensure_root_group("storage", "Накопители", "Storage Drives", "storage");
        for d in drives {
            let cid = format!("drive.{}", d.index);
            let title = format!("{} [{} {:.0} GB]", d.model, d.bus_type, d.capacity_gb);
            let cidx = parent
                .children
                .iter()
                .position(|c| c.id == cid)
                .unwrap_or_else(|| {
                    parent
                        .children
                        .push(SensorGroup::new(&cid, &title, &title, "storage"));
                    parent.children.len() - 1
                });
            let cg = &mut parent.children[cidx];
            if let Some(temp) = d.temp_c {
                cg.upsert_numeric(
                    &format!("{cid}.temp"),
                    "Температура",
                    "Temperature",
                    SensorKind::Temperature,
                    temp,
                    SensorUnit::Celsius,
                    1,
                );
            }
            if let Some(health) = d.health_pct {
                cg.upsert_numeric(
                    &format!("{cid}.health"),
                    "Ресурс (Здоровье)",
                    "Drive Health",
                    SensorKind::Health,
                    health,
                    SensorUnit::Percent,
                    0,
                );
            }
            if let Some(tbw) = d.tbw_tb {
                cg.upsert_numeric(
                    &format!("{cid}.tbw"),
                    "Записано за всё время (TBW)",
                    "Total Bytes Written (TB)",
                    SensorKind::Memory,
                    tbw,
                    SensorUnit::None,
                    2,
                );
            }
            if let Some(poh) = d.power_on_hours {
                cg.upsert_numeric(
                    &format!("{cid}.poh"),
                    "Часы работы",
                    "Power-On Hours",
                    SensorKind::Duration,
                    poh,
                    SensorUnit::Hours,
                    0,
                );
            }
            cg.upsert_numeric(
                &format!("{cid}.read"),
                "Скорость чтения",
                "Read Speed",
                SensorKind::Throughput,
                d.read_mb_s,
                SensorUnit::MegabytesPerSec,
                2,
            );
            cg.upsert_numeric(
                &format!("{cid}.write"),
                "Скорость записи",
                "Write Speed",
                SensorKind::Throughput,
                d.write_mb_s,
                SensorUnit::MegabytesPerSec,
                2,
            );
            cg.upsert_numeric(
                &format!("{cid}.activity"),
                "Активность диска",
                "Drive Activity",
                SensorKind::Load,
                d.activity_pct,
                SensorUnit::Percent,
                1,
            );
        }
    }

    fn poll_network_group(&mut self) {
        let adapters = self.network.sample();
        if adapters.is_empty() {
            return;
        }
        let parent = self.ensure_root_group("network", "Сеть", "Network", "network");
        for (i, ad) in adapters.iter().enumerate() {
            let cid = format!("net.{i}");
            let cidx = parent
                .children
                .iter()
                .position(|c| c.id == cid)
                .unwrap_or_else(|| {
                    parent
                        .children
                        .push(SensorGroup::new(&cid, &ad.name, &ad.name, "network"));
                    parent.children.len() - 1
                });
            let cg = &mut parent.children[cidx];
            if ad.link_mbps > 0.0 {
                cg.upsert_text(
                    &format!("{cid}.link"),
                    "Скорость канала",
                    "Link Speed",
                    format!("{:.0} Mbps", ad.link_mbps),
                );
            }
            cg.upsert_numeric(
                &format!("{cid}.rx"),
                "Приём (Download)",
                "Download Rate",
                SensorKind::Throughput,
                ad.rx_kb_s,
                SensorUnit::KilobytesPerSec,
                1,
            );
            cg.upsert_numeric(
                &format!("{cid}.tx"),
                "Отдача (Upload)",
                "Upload Rate",
                SensorKind::Throughput,
                ad.tx_kb_s,
                SensorUnit::KilobytesPerSec,
                1,
            );
        }
    }

    fn poll_battery_group(&mut self) {
        let bats = sample_batteries();
        if bats.is_empty() {
            return;
        }
        let parent = self.ensure_root_group("battery", "Батарея", "Battery", "battery");
        for b in bats {
            let prefix = format!("bat.{}", b.index);
            parent.upsert_text(
                &format!("{prefix}.state"),
                "Состояние",
                "Power State",
                format!("{} / {}", b.state_label_ru, b.state_label_en),
            );
            parent.upsert_numeric(
                &format!("{prefix}.charge"),
                "Уровень заряда",
                "Charge Level",
                SensorKind::Load,
                b.charge_pct,
                SensorUnit::Percent,
                1,
            );
            if let Some(wear) = b.wear_pct {
                parent.upsert_numeric(
                    &format!("{prefix}.wear"),
                    "Износ батареи",
                    "Battery Wear",
                    SensorKind::Health,
                    wear,
                    SensorUnit::Percent,
                    1,
                );
            }
            parent.upsert_numeric(
                &format!("{prefix}.power"),
                "Мощность",
                "Charge / Discharge Rate",
                SensorKind::Power,
                b.power_w,
                SensorUnit::Watts,
                2,
            );
            if let Some(v) = b.voltage_v {
                parent.upsert_numeric(
                    &format!("{prefix}.voltage"),
                    "Напряжение",
                    "Voltage",
                    SensorKind::Voltage,
                    v,
                    SensorUnit::Volts,
                    2,
                );
            }
        }
    }

    fn poll_peripherals_group(&mut self) {
        let snapshot: Vec<(String, String, Option<u8>, bool, crate::peripherals::ConnectionTransport, bool)> = self
            .peripherals
            .poll()
            .iter()
            .filter(|d| d.supports_tray_battery)
            .map(|d| {
                (
                    d.tray_sensor_id.clone(),
                    d.name.clone(),
                    d.battery.as_ref().and_then(|b| b.percent),
                    d.battery.as_ref().is_some_and(|b| b.charging),
                    d.effective_transport,
                    d.battery.as_ref().is_some_and(|b| b.standby),
                )
            })
            .collect();

        if snapshot.is_empty() {
            return;
        }

        let parent = self.ensure_root_group(
            "peripherals",
            "Периферия",
            "Peripherals",
            "peripherals",
        );

        for (sensor_id, name, pct_opt, charging, transport, standby) in snapshot {
            let suffix_ru = if charging { " (зарядка)" } else if standby { " (сон)" } else { "" };
            let suffix_en = if charging { " (charging)" } else if standby { " (standby)" } else { "" };
            if let Some(pct) = pct_opt {
                parent.upsert_numeric(
                    &sensor_id,
                    &format!("{name}{suffix_ru}"),
                    &format!("{name}{suffix_en}"),
                    SensorKind::Load,
                    pct as f64,
                    SensorUnit::Percent,
                    0,
                );
            } else {
                let status_ru = if standby {
                    "Сон / ожидание".to_string()
                } else {
                    format!("Нет % ({})", transport.label(false))
                };
                let status_en = if standby {
                    "Standby".to_string()
                } else {
                    format!("No % ({})", transport.label(true))
                };
                parent.upsert_text(
                    &sensor_id,
                    &name,
                    &name,
                    format!("{status_ru} / {status_en}"),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SensorNode;

    #[test]
    fn telemetry_manager_polls_all_subsystems() {
        let mut mgr = TelemetryManager::new(PollInterval::Ms1000, SubsystemFlags::default());
        std::thread::sleep(std::time::Duration::from_millis(60));
        let tree = mgr.poll_now();

        assert!(tree.static_info.cpu.physical_cores >= 1);
        assert!(tree.find_sensor("cpu.load.total").is_some());
        assert!(tree.find_sensor("mem.load").is_some());
        assert!(tree.find_sensor("mem.used").is_some());
        assert!(tree.find_sensor("sys.uptime").is_some());

        if let Some(gpu_g) = tree.roots.iter().find(|r| r.id.starts_with("gpu.")) {
            for s in &gpu_g.sensors {
                if let Some(v) = &s.value {
                    println!("GPU sensor [{}]: {}", s.id, v.format_current(true));
                }
            }
        }
    }

    #[test]
    fn sensor_value_tracks_min_max_and_caps_history() {
        let mut node = SensorNode::numeric(
            "t",
            "Тест",
            "Test",
            SensorKind::Load,
            50.0,
            SensorUnit::Percent,
            1,
        );
        for i in 0..100 {
            node.update_numeric((i % 80) as f64, SensorUnit::Percent, 1);
        }
        let sv = node.value.as_ref().unwrap();
        assert_eq!(sv.min, 0.0);
        assert_eq!(sv.max, 79.0);
        assert_eq!(node.history.len(), crate::model::MAX_HISTORY_SAMPLES);
    }
}
