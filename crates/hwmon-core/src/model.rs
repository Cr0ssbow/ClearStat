use std::collections::VecDeque;

/// Maximum samples retained per sensor for sparklines and charts.
/// Fixed capacity guarantees zero unbounded memory growth over time.
pub const MAX_HISTORY_SAMPLES: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollInterval {
    Ms500 = 500,
    Ms1000 = 1000,
    Ms2000 = 2000,
}

impl PollInterval {
    pub fn as_ms(self) -> u64 {
        self as u64
    }

    pub fn from_ms(ms: u64) -> Self {
        match ms {
            0..=750 => Self::Ms500,
            751..=1500 => Self::Ms1000,
            _ => Self::Ms2000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubsystemFlags {
    pub cpu: bool,
    pub memory: bool,
    pub gpu: bool,
    pub storage: bool,
    pub network: bool,
    pub battery: bool,
}

impl Default for SubsystemFlags {
    fn default() -> Self {
        Self {
            cpu: true,
            memory: true,
            gpu: true,
            storage: true,
            network: true,
            battery: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorUnit {
    Celsius,
    Percent,
    Mhz,
    Watts,
    Rpm,
    Megabytes,
    Gigabytes,
    MegabytesPerSec,
    KilobytesPerSec,
    Volts,
    Hours,
    Count,
    None,
}

impl SensorUnit {
    pub fn label(self, is_english: bool) -> &'static str {
        match self {
            Self::Celsius => "°C",
            Self::Percent => "%",
            Self::Mhz => if is_english { "MHz" } else { "МГц" },
            Self::Watts => if is_english { "W" } else { "Вт" },
            Self::Rpm => if is_english { "RPM" } else { "об/мин" },
            Self::Megabytes => if is_english { "MB" } else { "МБ" },
            Self::Gigabytes => if is_english { "GB" } else { "ГБ" },
            Self::MegabytesPerSec => if is_english { "MB/s" } else { "МБ/с" },
            Self::KilobytesPerSec => if is_english { "KB/s" } else { "КБ/с" },
            Self::Volts => if is_english { "V" } else { "В" },
            Self::Hours => if is_english { "h" } else { "ч" },
            Self::Count => "",
            Self::None => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorKind {
    Temperature,
    Load,
    Clock,
    Power,
    Fan,
    Memory,
    Throughput,
    Voltage,
    Health,
    Duration,
    Info,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SensorValue {
    pub current: f64,
    pub min: f64,
    pub max: f64,
    pub unit: SensorUnit,
    pub precision: u8,
}

impl SensorValue {
    pub fn new(initial: f64, unit: SensorUnit, precision: u8) -> Self {
        Self {
            current: initial,
            min: initial,
            max: initial,
            unit,
            precision,
        }
    }

    pub fn update(&mut self, value: f64) {
        if !value.is_finite() {
            return;
        }
        self.current = value;
        if value < self.min {
            self.min = value;
        }
        if value > self.max {
            self.max = value;
        }
    }

    pub fn reset_min_max(&mut self) {
        self.min = self.current;
        self.max = self.current;
    }

    pub fn format_num(&self, v: f64, is_english: bool) -> String {
        let unit = self.unit.label(is_english);
        let p = self.precision as usize;
        if unit.is_empty() {
            format!("{v:.p$}")
        } else {
            format!("{v:.p$} {unit}")
        }
    }

    pub fn format_current(&self, is_english: bool) -> String {
        self.format_num(self.current, is_english)
    }

    pub fn format_min(&self, is_english: bool) -> String {
        self.format_num(self.min, is_english)
    }

    pub fn format_max(&self, is_english: bool) -> String {
        self.format_num(self.max, is_english)
    }
}

#[derive(Debug, Clone)]
pub struct SensorNode {
    pub id: String,
    pub name_ru: String,
    pub name_en: String,
    pub kind: SensorKind,
    pub value: Option<SensorValue>,
    pub text_value: Option<String>,
    pub history: VecDeque<f32>,
}

impl SensorNode {
    pub fn numeric(
        id: impl Into<String>,
        name_ru: impl Into<String>,
        name_en: impl Into<String>,
        kind: SensorKind,
        initial: f64,
        unit: SensorUnit,
        precision: u8,
    ) -> Self {
        let mut history = VecDeque::with_capacity(MAX_HISTORY_SAMPLES);
        history.push_back(initial as f32);
        Self {
            id: id.into(),
            name_ru: name_ru.into(),
            name_en: name_en.into(),
            kind,
            value: Some(SensorValue::new(initial, unit, precision)),
            text_value: None,
            history,
        }
    }

    pub fn text(
        id: impl Into<String>,
        name_ru: impl Into<String>,
        name_en: impl Into<String>,
        text_value: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name_ru: name_ru.into(),
            name_en: name_en.into(),
            kind: SensorKind::Info,
            value: None,
            text_value: Some(text_value.into()),
            history: VecDeque::new(),
        }
    }

    pub fn name(&self, is_english: bool) -> &str {
        if is_english {
            &self.name_en
        } else {
            &self.name_ru
        }
    }

    pub fn update_numeric(&mut self, val: f64, unit: SensorUnit, precision: u8) {
        if !val.is_finite() {
            return;
        }
        match &mut self.value {
            Some(sv) => {
                sv.unit = unit;
                sv.precision = precision;
                sv.update(val);
            }
            None => {
                self.value = Some(SensorValue::new(val, unit, precision));
            }
        }
        if self.history.capacity() < MAX_HISTORY_SAMPLES {
            self.history.reserve(MAX_HISTORY_SAMPLES - self.history.len());
        }
        if self.history.len() == MAX_HISTORY_SAMPLES {
            self.history.pop_front();
        }
        self.history.push_back(val as f32);
    }

    pub fn set_text(&mut self, value: impl Into<String>) {
        self.text_value = Some(value.into());
    }
}

#[derive(Debug, Clone)]
pub struct SensorGroup {
    pub id: String,
    pub name_ru: String,
    pub name_en: String,
    pub icon_key: &'static str,
    pub children: Vec<SensorGroup>,
    pub sensors: Vec<SensorNode>,
}

impl SensorGroup {
    pub fn new(
        id: impl Into<String>,
        name_ru: impl Into<String>,
        name_en: impl Into<String>,
        icon_key: &'static str,
    ) -> Self {
        Self {
            id: id.into(),
            name_ru: name_ru.into(),
            name_en: name_en.into(),
            icon_key,
            children: Vec::new(),
            sensors: Vec::new(),
        }
    }

    pub fn name(&self, is_english: bool) -> &str {
        if is_english {
            &self.name_en
        } else {
            &self.name_ru
        }
    }

    pub fn upsert_numeric(
        &mut self,
        id: &str,
        name_ru: &str,
        name_en: &str,
        kind: SensorKind,
        val: f64,
        unit: SensorUnit,
        precision: u8,
    ) {
        if let Some(node) = self.sensors.iter_mut().find(|s| s.id == id) {
            node.update_numeric(val, unit, precision);
        } else {
            self.sensors
                .push(SensorNode::numeric(id, name_ru, name_en, kind, val, unit, precision));
        }
    }

    pub fn upsert_text(&mut self, id: &str, name_ru: &str, name_en: &str, text: impl Into<String>) {
        let text = text.into();
        if let Some(node) = self.sensors.iter_mut().find(|s| s.id == id) {
            node.set_text(text);
        } else {
            self.sensors.push(SensorNode::text(id, name_ru, name_en, text));
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CacheSizes {
    pub l1_data_kb: u32,
    pub l1_inst_kb: u32,
    pub l2_kb: u32,
    pub l3_kb: u32,
}

#[derive(Debug, Clone, Default)]
pub struct CpuStaticInfo {
    pub vendor: String,
    pub brand: String,
    pub physical_cores: u32,
    pub logical_processors: u32,
    pub base_mhz: u32,
    pub caches: CacheSizes,
    pub features: Vec<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BiosInfo {
    pub vendor: String,
    pub version: String,
    pub release_date: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BaseboardInfo {
    pub manufacturer: String,
    pub product: String,
    pub version: String,
    pub system_manufacturer: String,
    pub system_product: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryModuleInfo {
    pub device_locator: String,
    pub bank_locator: String,
    pub size_mb: u64,
    pub speed_mts: u32,
    pub configured_speed_mts: u32,
    pub manufacturer: String,
    pub part_number: String,
    pub memory_type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SmbiosInfo {
    pub major_version: u8,
    pub minor_version: u8,
    pub bios: BiosInfo,
    pub baseboard: BaseboardInfo,
    pub memory_modules: Vec<MemoryModuleInfo>,
}

#[derive(Debug, Clone, Default)]
pub struct OsStaticInfo {
    pub os_name: String,
    pub computer_name: String,
}

#[derive(Debug, Clone, Default)]
pub struct SystemStaticInfo {
    pub cpu: CpuStaticInfo,
    pub smbios: SmbiosInfo,
    pub os: OsStaticInfo,
}

#[derive(Debug, Clone, Default)]
pub struct SensorTree {
    pub roots: Vec<SensorGroup>,
    pub static_info: SystemStaticInfo,
    pub sample_count: u64,
}

impl SensorTree {
    pub fn find_sensor(&self, id: &str) -> Option<&SensorNode> {
        fn search_group<'a>(g: &'a SensorGroup, id: &str) -> Option<&'a SensorNode> {
            if let Some(s) = g.sensors.iter().find(|s| s.id == id) {
                return Some(s);
            }
            for child in &g.children {
                if let Some(found) = search_group(child, id) {
                    return Some(found);
                }
            }
            None
        }
        self.roots.iter().find_map(|r| search_group(r, id))
    }

    pub fn collect_all_numeric(&self) -> Vec<&SensorNode> {
        fn collect<'a>(g: &'a SensorGroup, out: &mut Vec<&'a SensorNode>) {
            for s in &g.sensors {
                if s.value.is_some() {
                    out.push(s);
                }
            }
            for c in &g.children {
                collect(c, out);
            }
        }
        let mut out = Vec::new();
        for r in &self.roots {
            collect(r, &mut out);
        }
        out
    }

    pub fn reset_all_min_max(&mut self) {
        fn reset_group(g: &mut SensorGroup) {
            for s in &mut g.sensors {
                if let Some(v) = &mut s.value {
                    v.reset_min_max();
                }
            }
            for c in &mut g.children {
                reset_group(c);
            }
        }
        for r in &mut self.roots {
            reset_group(r);
        }
    }
}

