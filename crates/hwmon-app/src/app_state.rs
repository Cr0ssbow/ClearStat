use hwmon_core::peripherals::{PeripheralDevice, TransportPreference};
use hwmon_core::{PollInterval, SensorTree, SubsystemFlags, TelemetryManager};
use hwmon_themes::{
    AppSettings, AppThemeDefinition, CustomThemeConfig, DEFAULT_THEME_ID, LanguagePreference,
    OverviewConfig, PeripheralTransportOverride, SubsystemSettings, ThemeSurfacePalette,
    TraySensorPin, UiMode, WeatherEffectKind, WeatherSimulation, detect_os_is_russian,
    find_by_id, load_settings, resolve_is_english, save_settings, weather_to_slug,
};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey,
    RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::w;

pub const WM_APP_TELEMETRY_READY: u32 = WM_APP + 22;

struct WorkerControl {
    poll_interval: PollInterval,
    subsystems: SubsystemFlags,
    overrides: HashMap<String, TransportPreference>,
    background_tray_mode: bool,
    force_refresh_peripherals: bool,
    reset_min_max: bool,
    trigger_now: bool,
    stop: bool,
}

#[derive(Clone)]
struct TelemetrySnapshot {
    tree: SensorTree,
    peripherals: Vec<PeripheralDevice>,
}

struct WorkerHandle {
    ctrl: Arc<(Mutex<WorkerControl>, Condvar)>,
    pending: Arc<Mutex<Option<TelemetrySnapshot>>>,
    join: Option<JoinHandle<()>>,
}

/// Non-blocking UI-side telemetry hub backed by a dedicated background polling thread.
/// The UI thread never performs synchronous SetupDi, HID, PDH, NVAPI, or disk IOCTL calls.
pub struct TelemetryHub {
    cached_tree: SensorTree,
    cached_peripherals: Vec<PeripheralDevice>,
    worker: Option<WorkerHandle>,
}

impl TelemetryHub {
    pub fn new_offline() -> Self {
        Self {
            cached_tree: SensorTree::default(),
            cached_peripherals: Vec::new(),
            worker: None,
        }
    }

    #[cfg(test)]
    pub fn new_sync_for_tests(poll_interval: PollInterval, flags: SubsystemFlags) -> Self {
        let mut mgr = TelemetryManager::new(poll_interval, flags);
        let _ = mgr.poll_now();
        Self {
            cached_tree: mgr.tree().clone(),
            cached_peripherals: mgr.peripherals().to_vec(),
            worker: None,
        }
    }

    pub fn start_worker(
        &mut self,
        hwnd: HWND,
        poll_interval: PollInterval,
        subsystems: SubsystemFlags,
        overrides: HashMap<String, TransportPreference>,
        background_tray_mode: bool,
    ) {
        self.stop_worker();

        let ctrl = Arc::new((
            Mutex::new(WorkerControl {
                poll_interval,
                subsystems,
                overrides: overrides.clone(),
                background_tray_mode,
                force_refresh_peripherals: false,
                reset_min_max: false,
                trigger_now: true,
                stop: false,
            }),
            Condvar::new(),
        ));
        let pending = Arc::new(Mutex::new(None));

        let ctrl_bg = Arc::clone(&ctrl);
        let pending_bg = Arc::clone(&pending);
        let hwnd_raw = hwnd.0 as isize;

        let join = thread::Builder::new()
            .name("hwmon-worker".to_string())
            .spawn(move || {
                let mut mgr = TelemetryManager::new(poll_interval, subsystems);
                mgr.set_peripheral_transports(overrides);
                mgr.set_background_tray_mode(background_tray_mode);

                loop {
                    let (want_stop, want_refresh_periph, want_reset, new_poll, new_sub, new_ovr, new_bg) = {
                        let (lock, cvar) = &*ctrl_bg;
                        let mut guard = lock.lock().unwrap();
                        if !guard.trigger_now && !guard.stop {
                            let wait_dur = Duration::from_millis(guard.poll_interval.as_ms().max(250));
                            let (g2, _) = cvar.wait_timeout(guard, wait_dur).unwrap();
                            guard = g2;
                        }
                        guard.trigger_now = false;
                        let stop = guard.stop;
                        let refresh_p = std::mem::take(&mut guard.force_refresh_peripherals);
                        let reset = std::mem::take(&mut guard.reset_min_max);
                        let poll = guard.poll_interval;
                        let sub = guard.subsystems;
                        let ovr = guard.overrides.clone();
                        let bg = guard.background_tray_mode;
                        (stop, refresh_p, reset, poll, sub, ovr, bg)
                    };

                    if want_stop {
                        break;
                    }

                    mgr.set_poll_interval(new_poll);
                    mgr.set_subsystems(new_sub);
                    mgr.set_peripheral_transports(new_ovr);
                    mgr.set_background_tray_mode(new_bg);
                    if want_reset {
                        mgr.tree_mut().reset_all_min_max();
                    }
                    if want_refresh_periph {
                        let _ = mgr.force_refresh_peripherals();
                    }
                    let _ = mgr.poll_now();

                    let snap = TelemetrySnapshot {
                        tree: mgr.tree().clone(),
                        peripherals: mgr.peripherals().to_vec(),
                    };
                    if let Ok(mut slot) = pending_bg.lock() {
                        *slot = Some(snap);
                    }
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)),
                            WM_APP_TELEMETRY_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .ok();

        self.worker = Some(WorkerHandle {
            ctrl,
            pending,
            join,
        });
    }

    pub fn stop_worker(&mut self) {
        if let Some(mut w) = self.worker.take() {
            {
                let (lock, cvar) = &*w.ctrl;
                if let Ok(mut g) = lock.lock() {
                    g.stop = true;
                    cvar.notify_all();
                }
            }
            if let Some(j) = w.join.take() {
                let _ = j.join();
            }
        }
    }

    /// Pulls the latest snapshot produced by the background thread without blocking.
    pub fn pull_latest(&mut self) -> bool {
        let Some(w) = &self.worker else {
            return false;
        };
        let Ok(mut slot) = w.pending.try_lock() else {
            return false;
        };
        if let Some(snap) = slot.take() {
            self.cached_tree = snap.tree;
            self.cached_peripherals = snap.peripherals;
            true
        } else {
            false
        }
    }

    pub fn tree(&self) -> &SensorTree {
        &self.cached_tree
    }

    pub fn peripherals(&self) -> &[PeripheralDevice] {
        &self.cached_peripherals
    }

    pub fn reset_all_min_max(&mut self) {
        self.cached_tree.reset_all_min_max();
        self.update_worker(|g| {
            g.reset_min_max = true;
            g.trigger_now = true;
        });
    }

    pub fn set_poll_interval(&mut self, interval: PollInterval) {
        self.update_worker(|g| {
            g.poll_interval = interval;
            g.trigger_now = true;
        });
    }

    pub fn set_subsystems(&mut self, flags: SubsystemFlags) {
        self.update_worker(|g| {
            g.subsystems = flags;
            g.trigger_now = true;
        });
    }

    pub fn set_peripheral_transports(&mut self, overrides: HashMap<String, TransportPreference>) {
        // Immediately reflect transport override on cached UI peripherals for instant button feedback
        for dev in &mut self.cached_peripherals {
            let pref = overrides
                .get(&dev.id)
                .copied()
                .unwrap_or(TransportPreference::Auto);
            dev.transport_pref = pref;
            dev.effective_transport = pref.resolve(dev.auto_transport);
        }
        self.update_worker(|g| {
            g.overrides = overrides;
            g.trigger_now = true;
        });
    }

    pub fn set_background_tray_mode(&mut self, in_tray: bool) {
        self.update_worker(|g| {
            g.background_tray_mode = in_tray;
        });
    }

    pub fn force_refresh_peripherals(&mut self) {
        self.update_worker(|g| {
            g.force_refresh_peripherals = true;
            g.trigger_now = true;
        });
    }

    fn update_worker(&self, f: impl FnOnce(&mut WorkerControl)) {
        if let Some(w) = &self.worker {
            let (lock, cvar) = &*w.ctrl;
            if let Ok(mut g) = lock.lock() {
                f(&mut g);
                cvar.notify_one();
            }
        }
    }
}

impl Drop for TelemetryHub {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePage {
    Overview,
    Sensors,
    Peripherals,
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
    SetPeripheralTransport(String, PeripheralTransportOverride),
    RefreshPeripherals,
    CreateCustomTheme,
    DeleteCustomTheme(String),
    ToggleThemeEditor(String),
    ImportThemeDialog,
    ExportThemeDialog(Option<String>),
    PickBackgroundImageDialog,
    ClearBackgroundImage,
    SetBackgroundOpacity(u8),
    SetCustomThemeAccent(String, String),
    SetCustomThemeBg(String, String),
    SetCustomThemeWeather(String, WeatherEffectKind),
    SetCustomThemeOpacity(String, u8),
    CycleCustomThemeName(String),
    ToggleStartup,
    SetSensorsStarredTab(bool),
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
    pub settings_path: Option<std::path::PathBuf>,
    pub os_is_russian: bool,
    pub is_english: bool,
    pub telemetry: TelemetryHub,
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
    pub theme_editor_id: Option<String>,
    pub pending_export_theme_id: Option<String>,
    pub startup_enabled: bool,
    pub sensors_starred_only: bool,
}

impl AppState {
    pub fn new() -> Self {
        let settings = load_settings(None);
        let os_is_russian = detect_os_is_russian();
        let is_english = resolve_is_english(settings.language, os_is_russian);

        let theme = find_by_id(&settings.theme_id);
        let mut weather = WeatherSimulation::new();
        weather.configure(
            theme.weather_effect,
            settings.is_light_theme,
            settings.weather_animation_enabled,
            1160.0,
            760.0,
        );

        let startup_enabled = if cfg!(test) {
            false
        } else {
            query_windows_startup()
        };

        Self {
            settings,
            settings_path: None,
            os_is_russian,
            is_english,
            telemetry: TelemetryHub::new_offline(),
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
            theme_editor_id: None,
            pending_export_theme_id: None,
            startup_enabled,
            sensors_starred_only: false,
        }
    }

    pub fn start_background_telemetry(&mut self, hwnd: HWND) {
        self.telemetry.start_worker(
            hwnd,
            PollInterval::from_ms(self.settings.poll_interval_ms),
            to_core_subsystems(&self.settings.subsystems),
            to_core_transport_overrides(&self.settings.peripheral_transports),
            self.is_hidden_to_tray,
        );
    }

    pub fn theme(&self) -> &'static AppThemeDefinition {
        find_by_id(&self.settings.theme_id)
    }

    pub fn active_custom_theme(&self) -> Option<&CustomThemeConfig> {
        self.settings
            .custom_themes
            .iter()
            .find(|c| c.id == self.settings.theme_id)
    }

    pub fn resolved_palette(&self) -> ThemeSurfacePalette {
        if let Some(ct) = self.active_custom_theme() {
            ct.build_palette(self.settings.is_light_theme)
        } else {
            *self.theme().palette(self.settings.is_light_theme)
        }
    }

    pub fn resolved_theme_name(&self) -> &str {
        if let Some(ct) = self.active_custom_theme() {
            &ct.name
        } else {
            self.theme().name(self.is_english)
        }
    }

    pub fn resolved_weather_effect(&self) -> WeatherEffectKind {
        if let Some(ct) = self.active_custom_theme() {
            ct.parsed_weather()
        } else {
            self.theme().weather_effect
        }
    }

    pub fn resolved_weather_label(&self) -> &'static str {
        let effect = self.resolved_weather_effect();
        if let Some(found) = hwmon_themes::THEMES.iter().find(|t| t.weather_effect == effect) {
            found.weather_label(self.is_english)
        } else {
            hwmon_themes::tr(self.is_english, "Без эффектов", "Clean Glass")
        }
    }

    pub fn resolved_background_image(&self) -> (Option<&str>, u8) {
        if let Some(ct) = self.active_custom_theme()
            && let Some(p) = ct.background_image_path.as_deref()
        {
            return (Some(p), ct.background_image_opacity);
        }
        (
            self.settings.background_image_path.as_deref(),
            self.settings.background_image_opacity,
        )
    }

    pub fn sync_weather(&mut self, w: f32, h: f32) {
        let effect = self.resolved_weather_effect();
        self.weather.configure(
            effect,
            self.settings.is_light_theme,
            self.settings.weather_animation_enabled,
            w,
            h,
        );
    }

    pub fn save(&self) {
        save_settings(&self.settings, self.settings_path.as_deref());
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
        } else if self.settings.tray_sensors.len() < 5 {
            let palette_colors = ["#38BDF8", "#10B981", "#F59E0B", "#A78BFA", "#FB7185"];
            let color = palette_colors[self.settings.tray_sensors.len() % palette_colors.len()];
            let label = if sensor_id.contains("mouse") {
                "MSE".to_string()
            } else if sensor_id.contains("keyboard") {
                "KBD".to_string()
            } else if sensor_id.contains("headset") {
                "HDS".to_string()
            } else {
                sensor_id
                    .split('.')
                    .next()
                    .unwrap_or("SNS")
                    .to_uppercase()
            };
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

    pub fn set_peripheral_transport(
        &mut self,
        device_id: &str,
        pref: PeripheralTransportOverride,
    ) {
        if pref == PeripheralTransportOverride::Auto {
            self.settings.peripheral_transports.remove(device_id);
        } else {
            self.settings
                .peripheral_transports
                .insert(device_id.to_string(), pref);
        }
        self.telemetry
            .set_peripheral_transports(to_core_transport_overrides(
                &self.settings.peripheral_transports,
            ));
        self.save();
    }

    pub fn create_custom_theme(&mut self) -> String {
        let idx = self.settings.custom_themes.len() + 1;
        let id = format!("custom-{}-{}", idx, self.start_time.elapsed().as_millis());
        let name = if self.is_english {
            format!("My Theme #{idx}")
        } else {
            format!("Моя тема #{idx}")
        };
        let base_def = self.theme();
        let (bg_opt, bg_op) = self.resolved_background_image();
        let bg_img = bg_opt.map(str::to_string);

        let ct = if let Some(active_ct) = self.active_custom_theme() {
            let mut copy = active_ct.clone();
            copy.id = id.clone();
            copy.name = name;
            copy
        } else {
            CustomThemeConfig::from_builtin(
                base_def,
                self.settings.is_light_theme,
                id.clone(),
                name,
                bg_img,
                bg_op,
            )
        };
        self.settings.custom_themes.push(ct);
        self.settings.theme_id = id.clone();
        self.theme_editor_id = Some(id.clone());
        self.save();
        id
    }

    pub fn delete_custom_theme(&mut self, id: &str) {
        self.settings.custom_themes.retain(|c| c.id != id);
        if self.settings.theme_id == id {
            self.settings.theme_id = DEFAULT_THEME_ID.to_string();
        }
        if self.theme_editor_id.as_deref() == Some(id) {
            self.theme_editor_id = None;
        }
        self.save();
    }

    pub fn update_custom_theme(&mut self, id: &str, f: impl FnOnce(&mut CustomThemeConfig)) {
        if let Some(ct) = self.settings.custom_themes.iter_mut().find(|c| c.id == id) {
            f(ct);
            ct.sanitize();
            self.save();
        }
    }

    pub fn cycle_custom_theme_name(&mut self, id: &str) {
        let presets: &[&str] = if self.is_english {
            &[
                "Custom Glass",
                "Neon Pulse",
                "Deep Emerald",
                "Arctic Frost",
                "Midnight Rose",
                "Solar Gold",
            ]
        } else {
            &[
                "Свой стиль",
                "Неоновый импульс",
                "Глубокий изумруд",
                "Арктический лёд",
                "Ночная роза",
                "Солнечное золото",
            ]
        };
        self.update_custom_theme(id, |ct| {
            let pos = presets.iter().position(|&p| p == ct.name);
            let next = match pos {
                Some(i) => presets[(i + 1) % presets.len()],
                None => presets[0],
            };
            ct.name = next.to_string();
        });
    }

    pub fn import_custom_theme_json(&mut self, raw: &str) -> Result<String, String> {
        let mut ct = CustomThemeConfig::import_json(raw).map_err(|e| e.to_string())?;
        let base_id = if ct.id.starts_with("custom-") {
            ct.id.clone()
        } else {
            format!("custom-{}", ct.id)
        };
        if self.settings.custom_themes.iter().any(|c| c.id == base_id) {
            ct.id = format!(
                "{}-{}",
                base_id,
                self.settings.custom_themes.len() + 1
            );
        } else {
            ct.id = base_id;
        }
        let id = ct.id.clone();
        self.settings.is_light_theme = ct.is_light;
        if let Some(bg) = &ct.background_image_path {
            self.settings.background_image_path = Some(bg.clone());
            self.settings.background_image_opacity = ct.background_image_opacity;
        }
        self.settings.custom_themes.push(ct);
        self.settings.theme_id = id.clone();
        self.theme_editor_id = Some(id.clone());
        self.save();
        Ok(id)
    }

    pub fn export_theme_json(&self, id: Option<&str>) -> Option<(String, String)> {
        let target_id = id.unwrap_or(&self.settings.theme_id);
        let cfg = if let Some(ct) = self.settings.custom_themes.iter().find(|c| c.id == target_id) {
            let mut copy = ct.clone();
            if copy.background_image_path.is_none() {
                copy.background_image_path = self.settings.background_image_path.clone();
                copy.background_image_opacity = self.settings.background_image_opacity;
            }
            copy
        } else {
            let def = find_by_id(target_id);
            CustomThemeConfig::from_builtin(
                def,
                self.settings.is_light_theme,
                format!("custom-{}", def.id),
                def.name(self.is_english).to_string(),
                self.settings.background_image_path.clone(),
                self.settings.background_image_opacity,
            )
        };
        let json = cfg.export_json().ok()?;
        let safe_name: String = cfg
            .name
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let filename = if safe_name.is_empty() {
            "theme.hwmontheme.json".to_string()
        } else {
            format!("{safe_name}.hwmontheme.json")
        };
        Some((filename, json))
    }

    pub fn set_background_image(&mut self, path: Option<String>) {
        self.settings.background_image_path = path.clone();
        if let Some(id) = self.active_custom_theme().map(|c| c.id.clone()) {
            self.update_custom_theme(&id, |ct| {
                ct.background_image_path = path;
            });
        } else {
            self.save();
        }
    }

    pub fn set_background_opacity(&mut self, pct: u8) {
        let clamped = pct.clamp(15, 100);
        self.settings.background_image_opacity = clamped;
        if let Some(id) = self.active_custom_theme().map(|c| c.id.clone()) {
            self.update_custom_theme(&id, |ct| {
                ct.background_image_opacity = clamped;
            });
        } else {
            self.save();
        }
    }

    pub fn set_custom_weather(&mut self, id: &str, effect: WeatherEffectKind) {
        self.update_custom_theme(id, |ct| {
            ct.weather_effect = weather_to_slug(effect).to_string();
        });
    }

    pub fn toggle_windows_startup(&mut self) {
        let desired = !self.startup_enabled;
        if cfg!(not(test)) && set_windows_startup(desired) {
            self.startup_enabled = desired;
        }
    }
}

pub fn query_windows_startup() -> bool {
    let mut size = 0u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            w!("ClearStat"),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    status.is_ok() && size > 2
}

pub fn set_windows_startup(enable: bool) -> bool {
    let mut hkey = HKEY::default();
    let open = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            Some(0),
            KEY_READ | KEY_WRITE,
            &mut hkey,
        )
    };
    if open.is_err() {
        return false;
    }

    let ok = if enable {
        let exe_path = match std::env::current_exe() {
            Ok(p) => p,
            Err(_) => {
                unsafe {
                    let _ = RegCloseKey(hkey);
                }
                return false;
            }
        };
        let quoted = format!("\"{}\"", exe_path.display());
        let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = unsafe {
            std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
        };
        unsafe {
            let _ = RegDeleteValueW(hkey, w!("PcResourceMonitor"));
            RegSetValueExW(
                hkey,
                w!("ClearStat"),
                Some(0),
                REG_SZ,
                Some(bytes),
            )
            .is_ok()
        }
    } else {
        let _ = unsafe { RegDeleteValueW(hkey, w!("PcResourceMonitor")) };
        let del = unsafe { RegDeleteValueW(hkey, w!("ClearStat")) };
        del.is_ok()
    };

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    ok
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

pub fn to_core_transport_overrides(
    src: &std::collections::BTreeMap<String, PeripheralTransportOverride>,
) -> HashMap<String, TransportPreference> {
    src.iter()
        .map(|(k, v)| {
            let core_v = match v {
                PeripheralTransportOverride::Auto => TransportPreference::Auto,
                PeripheralTransportOverride::Cable => TransportPreference::Cable,
                PeripheralTransportOverride::Bluetooth => TransportPreference::Bluetooth,
                PeripheralTransportOverride::Radio24Ghz => TransportPreference::Radio24Ghz,
            };
            (k.clone(), core_v)
        })
        .collect()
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
    fn tray_pin_caps_at_five_sensors() {
        let tmp = std::env::temp_dir().join("hwmon_app_test_pins.json");
        let _ = std::fs::remove_file(&tmp);
        let mut s = AppSettings::default();
        s.tray_sensors.clear();
        let mut state = AppState {
            settings: s,
            settings_path: Some(tmp.clone()),
            os_is_russian: false,
            is_english: true,
            telemetry: TelemetryHub::new_sync_for_tests(PollInterval::Ms1000, SubsystemFlags::default()),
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
            theme_editor_id: None,
            pending_export_theme_id: None,
            startup_enabled: false,
            sensors_starred_only: false,
        };
        for id in [
            "cpu.load.total",
            "gpu.0.temp",
            "mem.load",
            "periph.mouse.battery",
            "periph.keyboard.battery",
            "periph.headset.battery",
        ] {
            state.toggle_tray_pin(id);
        }
        assert_eq!(state.settings.tray_sensors.len(), 5);
        assert!(state.is_pinned_to_tray("cpu.load.total"));
        assert!(state.is_pinned_to_tray("periph.keyboard.battery"));
        assert!(!state.is_pinned_to_tray("periph.headset.battery"));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn overview_params_and_custom_sensors_toggle_and_reset() {
        let tmp = std::env::temp_dir().join("hwmon_app_test_overview.json");
        let _ = std::fs::remove_file(&tmp);
        let s = AppSettings::default();
        assert!(!s.minimize_to_tray);
        assert!(s.overview.show_cpu_card);
        assert!(!s.overview.show_cpu_caches);

        let mut state = AppState {
            settings: s,
            settings_path: Some(tmp.clone()),
            os_is_russian: false,
            is_english: true,
            telemetry: TelemetryHub::new_sync_for_tests(PollInterval::Ms1000, SubsystemFlags::default()),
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
            theme_editor_id: None,
            pending_export_theme_id: None,
            startup_enabled: false,
            sensors_starred_only: false,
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
        let _ = std::fs::remove_file(&tmp);
    }
}
