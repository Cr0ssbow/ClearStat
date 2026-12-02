use crate::catalog::{DEFAULT_THEME_ID, find_by_id};
use crate::custom_theme::CustomThemeConfig;
use crate::i18n::LanguagePreference;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeripheralTransportOverride {
    Auto,
    Cable,
    Bluetooth,
    Radio24Ghz,
}

impl Default for PeripheralTransportOverride {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiMode {
    Minimal,
    LiquidGlass,
}

impl Default for UiMode {
    fn default() -> Self {
        Self::LiquidGlass
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraySensorPin {
    pub sensor_id: String,
    pub label: String,
    pub color_hex: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubsystemSettings {
    pub cpu: bool,
    pub memory: bool,
    pub gpu: bool,
    pub storage: bool,
    pub network: bool,
    pub battery: bool,
}

impl Default for SubsystemSettings {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverviewConfig {
    // Header
    pub show_header_os: bool,
    pub show_header_uptime: bool,
    pub show_header_theme_badge: bool,
    // CPU Card
    pub show_cpu_card: bool,
    pub show_cpu_brand: bool,
    pub show_cpu_load: bool,
    pub show_cpu_clock: bool,
    pub show_cpu_topology: bool,
    pub show_cpu_caches: bool,
    pub show_cpu_thread_bars: bool,
    // GPU Card
    pub show_gpu_card: bool,
    pub show_gpu_name: bool,
    pub show_gpu_temp: bool,
    pub show_gpu_load: bool,
    pub show_gpu_vram: bool,
    pub show_gpu_clocks: bool,
    pub show_gpu_fan_power: bool,
    // Memory Card
    pub show_ram_card: bool,
    pub show_ram_load: bool,
    pub show_ram_used_avail: bool,
    pub show_ram_commit_cache: bool,
    pub show_ram_dimms: bool,
    // Storage Card
    pub show_storage_card: bool,
    pub show_storage_temp: bool,
    pub show_storage_health: bool,
    pub show_storage_tbw_hours: bool,
    pub show_storage_rw_speed: bool,
    // Network & System Card
    pub show_network_card: bool,
    pub show_net_link_speed: bool,
    pub show_net_rx_tx: bool,
    pub show_board_bios: bool,
    pub show_battery: bool,
    // Any arbitrary sensor IDs pinned to Overview
    pub custom_sensors: Vec<String>,
}

impl Default for OverviewConfig {
    fn default() -> Self {
        Self {
            show_header_os: true,
            show_header_uptime: true,
            show_header_theme_badge: true,
            show_cpu_card: true,
            show_cpu_brand: true,
            show_cpu_load: true,
            show_cpu_clock: true,
            show_cpu_topology: true,
            show_cpu_caches: false,
            show_cpu_thread_bars: true,
            show_gpu_card: true,
            show_gpu_name: true,
            show_gpu_temp: true,
            show_gpu_load: true,
            show_gpu_vram: true,
            show_gpu_clocks: true,
            show_gpu_fan_power: false,
            show_ram_card: true,
            show_ram_load: true,
            show_ram_used_avail: true,
            show_ram_commit_cache: false,
            show_ram_dimms: true,
            show_storage_card: true,
            show_storage_temp: true,
            show_storage_health: true,
            show_storage_tbw_hours: false,
            show_storage_rw_speed: true,
            show_network_card: true,
            show_net_link_speed: false,
            show_net_rx_tx: true,
            show_board_bios: false,
            show_battery: true,
            custom_sensors: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub ui_mode: UiMode,
    pub theme_id: String,
    pub is_light_theme: bool,
    pub weather_animation_enabled: bool,
    pub language: LanguagePreference,
    pub poll_interval_ms: u64,
    pub minimize_to_tray: bool,
    pub tray_sensors: Vec<TraySensorPin>,
    pub window_rect: Option<WindowRect>,
    pub subsystems: SubsystemSettings,
    pub overview: OverviewConfig,
    pub peripheral_transports: BTreeMap<String, PeripheralTransportOverride>,
    pub custom_themes: Vec<CustomThemeConfig>,
    pub background_image_path: Option<String>,
    pub background_image_opacity: u8,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            ui_mode: UiMode::LiquidGlass,
            theme_id: DEFAULT_THEME_ID.to_string(),
            is_light_theme: false,
            weather_animation_enabled: true,
            language: LanguagePreference::Auto,
            poll_interval_ms: 1000,
            minimize_to_tray: false,
            tray_sensors: vec![
                TraySensorPin {
                    sensor_id: "cpu.load.total".to_string(),
                    label: "CPU".to_string(),
                    color_hex: "#38BDF8".to_string(),
                },
                TraySensorPin {
                    sensor_id: "gpu.0.temp".to_string(),
                    label: "GPU".to_string(),
                    color_hex: "#10B981".to_string(),
                },
            ],
            window_rect: None,
            subsystems: SubsystemSettings::default(),
            overview: OverviewConfig::default(),
            peripheral_transports: BTreeMap::new(),
            custom_themes: Vec::new(),
            background_image_path: None,
            background_image_opacity: 55,
        }
    }
}

impl AppSettings {
    pub fn sanitize(&mut self) {
        for ct in &mut self.custom_themes {
            ct.sanitize();
        }
        let is_custom = self.custom_themes.iter().any(|c| c.id == self.theme_id);
        if !is_custom {
            self.theme_id = find_by_id(&self.theme_id).id.to_string();
        }
        self.background_image_opacity = self.background_image_opacity.clamp(15, 100);
        if let Some(p) = &self.background_image_path {
            if p.trim().is_empty() {
                self.background_image_path = None;
            }
        }
        self.poll_interval_ms = match self.poll_interval_ms {
            0..=750 => 500,
            751..=1500 => 1000,
            _ => 2000,
        };
        if self.tray_sensors.len() > 5 {
            self.tray_sensors.truncate(5);
        }
        if let Some(r) = &mut self.window_rect {
            if r.width < 640 {
                r.width = 640;
            }
            if r.height < 420 {
                r.height = 420;
            }
        }
    }
}

pub fn default_settings_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ClearStat").join("settings.json")
}

pub fn load_settings(path: Option<&Path>) -> AppSettings {
    let owned;
    let target = match path {
        Some(p) => p,
        None => {
            owned = default_settings_path();
            if !owned.exists() {
                // Seamless one-time fallback from legacy PcResourceMonitor folder
                if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                    let legacy = PathBuf::from(local).join("PcResourceMonitor").join("settings.json");
                    if legacy.exists() {
                        if let Ok(raw_leg) = std::fs::read_to_string(&legacy) {
                            let clean_raw = raw_leg.trim_start_matches('\u{FEFF}');
                            if let Ok(mut parsed) = serde_json::from_str::<AppSettings>(clean_raw) {
                                parsed.sanitize();
                                return parsed;
                            }
                        }
                    }
                }
            }
            &owned
        }
    };

    let Ok(raw) = std::fs::read_to_string(target) else {
        return AppSettings::default();
    };
    let clean_raw = raw.trim_start_matches('\u{FEFF}');
    let Ok(mut parsed) = serde_json::from_str::<AppSettings>(clean_raw) else {
        return AppSettings::default();
    };
    parsed.sanitize();
    parsed
}

pub fn save_settings(settings: &AppSettings, path: Option<&Path>) {
    #[cfg(test)]
    if path.is_none() {
        panic!("Tests must pass an explicit temporary path to save_settings");
    }

    let owned;
    let target = match path {
        Some(p) => p,
        None => {
            owned = default_settings_path();
            &owned
        }
    };

    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut clean = settings.clone();
    clean.sanitize();
    if let Ok(json) = serde_json::to_string_pretty(&clean) {
        let tmp = target.with_extension("json.tmp");
        if std::fs::write(&tmp, &json).is_ok() {
            if std::fs::rename(&tmp, target).is_err() {
                let _ = std::fs::write(target, &json);
                let _ = std::fs::remove_file(&tmp);
            }
        } else {
            let _ = std::fs::write(target, &json);
        }
    }
}

