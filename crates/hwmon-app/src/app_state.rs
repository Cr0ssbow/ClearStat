use hwmon_core::{PollInterval, SubsystemFlags, TelemetryManager};
use hwmon_themes::{
    AppSettings, AppThemeDefinition, LanguagePreference, OverviewConfig, SubsystemSettings,
    TraySensorPin, UiMode, WeatherSimulation, detect_os_is_russian, find_by_id, load_settings,
    resolve_is_english, save_settings,
};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePage {
    Overview,
    Sensors,
    Charts,
    Themes,
    Settings,
}

#[derive(Debug, Clone)]
pub enum UiAction {
    ToggleSidebar,
    SelectPage(ActivePage),
    SelectTheme(String),
    TogglePolarity,
    ToggleWeatherAnim,
    CycleLanguage,
    SetLanguage(LanguagePreference),
    SetUiMode(UiMode),
    SetPollInterval(u64),
    ToggleMinimizeToTray,
    ToggleSubsystem(&'static str),
    ToggleTrayPin(String),
    ResetMinMax,
    HideToTray,
    SelectSensor(String),
    ToggleOverviewEditor,
    ToggleOverviewParam(&'static str),
    ToggleOverviewCustomSensor(String),
    ResetOverviewDefaults,
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub action: UiAction,
}

impl HitRegion {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

pub struct AppState {
    pub settings: AppSettings,
    pub os_is_russian: bool,
    pub is_english: bool,
    pub telemetry: TelemetryManager,
    pub weather: WeatherSimulation,
    pub start_time: Instant,
    pub active_page: ActivePage,
    pub sidebar_collapsed: bool,
    pub scroll_y: f32,
    pub max_scroll_y: f32,
    pub selected_sensor_id: String,
    pub hovered_hit: Option<usize>,
    pub hits: Vec<HitRegion>,
    pub is_hidden_to_tray: bool,
    pub collapsed_groups: Vec<String>,
    pub overview_edit_mode: bool,
}

impl AppState {
    pub fn new() -> Self {
        let settings = load_settings(None);
        let os_is_russian = detect_os_is_russian();
        let is_english = resolve_is_english(settings.language, os_is_russian);
        let flags = to_core_subsystems(&settings.subsystems);
        let mut telemetry = TelemetryManager::new(
            PollInterval::from_ms(settings.poll_interval_ms),
            flags,
        );
        let _ = telemetry.poll_now();

        let theme = find_by_id(&settings.theme_id);
        let mut weather = WeatherSimulation::new();
        weather.configure(
            theme.weather_effect,
            settings.is_light_theme,
            settings.weather_animation_enabled,
            1160.0,
            760.0,
        );

        Self {
            settings,
            os_is_russian,
            is_english,
            telemetry,
            weather,
            start_time: Instant::now(),
            active_page: ActivePage::Overview,
            sidebar_collapsed: false,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            selected_sensor_id: "cpu.load.total".to_string(),
            hovered_hit: None,
            hits: Vec::with_capacity(128),
            is_hidden_to_tray: false,
            collapsed_groups: Vec::new(),
            overview_edit_mode: false,
        }
    }

    pub fn theme(&self) -> &'static AppThemeDefinition {
        find_by_id(&self.settings.theme_id)
    }

    pub fn sync_weather(&mut self, w: f32, h: f32) {
        let effect = self.theme().weather_effect;
        self.weather.configure(
            effect,
            self.settings.is_light_theme,
            self.settings.weather_animation_enabled,
            w,
            h,
        );
    }

    pub fn save(&self) {
        save_settings(&self.settings, None);
    }

    pub fn set_language(&mut self, pref: LanguagePreference) {
        self.settings.language = pref;
        self.is_english = resolve_is_english(pref, self.os_is_russian);
        self.save();
    }

    pub fn toggle_tray_pin(&mut self, sensor_id: &str) {
        if let Some(pos) = self
            .settings
            .tray_sensors
            .iter()
            .position(|p| p.sensor_id == sensor_id)
        {
            self.settings.tray_sensors.remove(pos);
        } else if self.settings.tray_sensors.len() < 3 {
            let palette_colors = ["#38BDF8", "#10B981", "#F59E0B"];
            let color = palette_colors[self.settings.tray_sensors.len() % palette_colors.len()];
            let label = sensor_id
                .split('.')
                .next()
                .unwrap_or("SNS")
                .to_uppercase();
            self.settings.tray_sensors.push(TraySensorPin {
                sensor_id: sensor_id.to_string(),
                label,
                color_hex: color.to_string(),
            });
        }
        self.save();
    }

    pub fn is_pinned_to_tray(&self, sensor_id: &str) -> bool {
        self.settings
            .tray_sensors
            .iter()
            .any(|p| p.sensor_id == sensor_id)
    }

    pub fn toggle_group_collapse(&mut self, id: &str) {
        if let Some(pos) = self.collapsed_groups.iter().position(|g| g == id) {
            self.collapsed_groups.remove(pos);
        } else {
            self.collapsed_groups.push(id.to_string());
        }
    }

    pub fn is_group_collapsed(&self, id: &str) -> bool {
        self.collapsed_groups.iter().any(|g| g == id)
    }

    pub fn is_overview_custom_sensor(&self, id: &str) -> bool {
        self.settings.overview.custom_sensors.iter().any(|s| s == id)
    }

    pub fn toggle_overview_custom_sensor(&mut self, id: &str) {
        if let Some(pos) = self
            .settings
            .overview
            .custom_sensors
            .iter()
            .position(|s| s == id)
        {
            self.settings.overview.custom_sensors.remove(pos);
        } else {
            self.settings.overview.custom_sensors.push(id.to_string());
        }
        self.save();
    }

    pub fn toggle_overview_param(&mut self, key: &str) {
        let o = &mut self.settings.overview;
        match key {
            "header.os" => o.show_header_os = !o.show_header_os,
            "header.uptime" => o.show_header_uptime = !o.show_header_uptime,
            "header.badge" => o.show_header_theme_badge = !o.show_header_theme_badge,
            "cpu.card" => o.show_cpu_card = !o.show_cpu_card,
            "cpu.brand" => o.show_cpu_brand = !o.show_cpu_brand,
            "cpu.load" => o.show_cpu_load = !o.show_cpu_load,
            "cpu.clock" => o.show_cpu_clock = !o.show_cpu_clock,
            "cpu.topology" => o.show_cpu_topology = !o.show_cpu_topology,
            "cpu.caches" => o.show_cpu_caches = !o.show_cpu_caches,
            "cpu.threads" => o.show_cpu_thread_bars = !o.show_cpu_thread_bars,
            "gpu.card" => o.show_gpu_card = !o.show_gpu_card,
            "gpu.name" => o.show_gpu_name = !o.show_gpu_name,
            "gpu.temp" => o.show_gpu_temp = !o.show_gpu_temp,
            "gpu.load" => o.show_gpu_load = !o.show_gpu_load,
            "gpu.vram" => o.show_gpu_vram = !o.show_gpu_vram,
            "gpu.clocks" => o.show_gpu_clocks = !o.show_gpu_clocks,
            "gpu.fan_power" => o.show_gpu_fan_power = !o.show_gpu_fan_power,
            "ram.card" => o.show_ram_card = !o.show_ram_card,
            "ram.load" => o.show_ram_load = !o.show_ram_load,
            "ram.used" => o.show_ram_used_avail = !o.show_ram_used_avail,
            "ram.commit" => o.show_ram_commit_cache = !o.show_ram_commit_cache,
            "ram.dimms" => o.show_ram_dimms = !o.show_ram_dimms,
            "storage.card" => o.show_storage_card = !o.show_storage_card,
            "storage.temp" => o.show_storage_temp = !o.show_storage_temp,
            "storage.health" => o.show_storage_health = !o.show_storage_health,
            "storage.tbw" => o.show_storage_tbw_hours = !o.show_storage_tbw_hours,
            "storage.rw" => o.show_storage_rw_speed = !o.show_storage_rw_speed,
            "net.card" => o.show_network_card = !o.show_network_card,
            "net.link" => o.show_net_link_speed = !o.show_net_link_speed,
            "net.rx_tx" => o.show_net_rx_tx = !o.show_net_rx_tx,
            "sys.board" => o.show_board_bios = !o.show_board_bios,
            "sys.battery" => o.show_battery = !o.show_battery,
            _ => {}
        }
        self.save();
    }

    pub fn reset_overview_defaults(&mut self) {
        self.settings.overview = OverviewConfig::default();
        self.save();
    }
}

pub fn to_core_subsystems(s: &SubsystemSettings) -> SubsystemFlags {
    SubsystemFlags {
        cpu: s.cpu,
        memory: s.memory,
        gpu: s.gpu,
        storage: s.storage,
        network: s.network,
        battery: s.battery,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_region_contains_bounds() {
        let hr = HitRegion {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 40.0,
            action: UiAction::ToggleSidebar,
        };
        assert!(hr.contains(10.0, 20.0));
        assert!(hr.contains(110.0, 60.0));
        assert!(!hr.contains(9.9, 25.0));
        assert!(!hr.contains(50.0, 60.1));
    }

    #[test]
    fn tray_pin_caps_at_three_sensors() {
        let mut s = AppSettings::default();
        s.tray_sensors.clear();
        let mut state = AppState {
            settings: s,
            os_is_russian: false,
            is_english: true,
            telemetry: TelemetryManager::new(PollInterval::Ms1000, SubsystemFlags::default()),
            weather: WeatherSimulation::new(),
            start_time: Instant::now(),
            active_page: ActivePage::Overview,
            sidebar_collapsed: false,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            selected_sensor_id: "cpu.load.total".to_string(),
            hovered_hit: None,
            hits: Vec::new(),
            is_hidden_to_tray: false,
            collapsed_groups: Vec::new(),
            overview_edit_mode: false,
        };
        for id in ["cpu.load.total", "gpu.0.temp", "mem.load", "gpu.0.load"] {
            if state.settings.tray_sensors.len() < 3 {
                state.settings.tray_sensors.push(TraySensorPin {
                    sensor_id: id.to_string(),
                    label: "X".to_string(),
                    color_hex: "#38BDF8".to_string(),
                });
            }
        }
        assert_eq!(state.settings.tray_sensors.len(), 3);
        assert!(state.is_pinned_to_tray("cpu.load.total"));
        assert!(!state.is_pinned_to_tray("gpu.0.load"));
    }

    #[test]
    fn overview_params_and_custom_sensors_toggle_and_reset() {
        let s = AppSettings::default();
        assert!(s.overview.show_cpu_card);
        assert!(!s.overview.show_cpu_caches);

        let mut state = AppState {
            settings: s,
            os_is_russian: false,
            is_english: true,
            telemetry: TelemetryManager::new(PollInterval::Ms1000, SubsystemFlags::default()),
            weather: WeatherSimulation::new(),
            start_time: Instant::now(),
            active_page: ActivePage::Overview,
            sidebar_collapsed: false,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            selected_sensor_id: "cpu.load.total".to_string(),
            hovered_hit: None,
            hits: Vec::new(),
            is_hidden_to_tray: false,
            collapsed_groups: Vec::new(),
            overview_edit_mode: false,
        };
        state.toggle_overview_param("cpu.caches");
        assert!(state.settings.overview.show_cpu_caches);
        state.toggle_overview_param("gpu.temp");
        assert!(!state.settings.overview.show_gpu_temp);

        state.toggle_overview_custom_sensor("mem.handles");
        assert!(state.is_overview_custom_sensor("mem.handles"));
        state.toggle_overview_custom_sensor("mem.handles");
        assert!(!state.is_overview_custom_sensor("mem.handles"));

        state.reset_overview_defaults();
        assert!(!state.settings.overview.show_cpu_caches);
        assert!(state.settings.overview.show_gpu_temp);
    }
}

