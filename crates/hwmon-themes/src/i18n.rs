use serde::{Deserialize, Serialize};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguagePreference {
    Auto,
    Ru,
    En,
}

impl Default for LanguagePreference {
    fn default() -> Self {
        Self::Auto
    }
}

impl LanguagePreference {
    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Ru,
            Self::Ru => Self::En,
            Self::En => Self::Auto,
        }
    }

    pub fn display_label(self, is_english: bool) -> &'static str {
        match self {
            Self::Auto => if is_english { "Auto (OS)" } else { "Авто (ОС)" },
            Self::Ru => "Русский (RU)",
            Self::En => "English (EN)",
        }
    }
}

/// Detects whether OS UI language is Russian (`LANG_RUSSIAN` = `0x19` in primary lang ID).
pub fn detect_os_is_russian() -> bool {
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    let primary_lang = lang_id & 0x03FF;
    primary_lang == 0x19
}

pub fn resolve_is_english(pref: LanguagePreference, os_is_russian: bool) -> bool {
    match pref {
        LanguagePreference::Ru => false,
        LanguagePreference::En => true,
        LanguagePreference::Auto => !os_is_russian,
    }
}

pub fn tr<'a>(is_english: bool, ru: &'a str, en: &'a str) -> &'a str {
    if is_english { en } else { ru }
}

pub struct UiStrings {
    pub app_title: &'static str,
    pub nav_overview: &'static str,
    pub nav_sensors: &'static str,
    pub nav_peripherals: &'static str,
    pub nav_charts: &'static str,
    pub nav_themes: &'static str,
    pub nav_settings: &'static str,
    pub col_sensor: &'static str,
    pub col_current: &'static str,
    pub col_min: &'static str,
    pub col_max: &'static str,
    pub theme_polarity_dark: &'static str,
    pub theme_polarity_light: &'static str,
    pub weather_anim_label: &'static str,
    pub ui_mode_label: &'static str,
    pub ui_mode_minimal: &'static str,
    pub ui_mode_liquid_glass: &'static str,
    pub poll_interval_label: &'static str,
    pub language_label: &'static str,
    pub tray_minimize_label: &'static str,
    pub reset_minmax: &'static str,
    pub hide_to_tray: &'static str,
    pub tray_show: &'static str,
    pub tray_exit: &'static str,
    pub tray_pins_title: &'static str,
}

pub fn ui_strings(is_english: bool) -> UiStrings {
    if is_english {
        UiStrings {
            app_title: "PC Resource Monitor",
            nav_overview: "Overview",
            nav_sensors: "Sensors",
            nav_peripherals: "Peripherals",
            nav_charts: "Charts",
            nav_themes: "Themes",
            nav_settings: "Settings",
            col_sensor: "Sensor",
            col_current: "Current",
            col_min: "Min",
            col_max: "Max",
            theme_polarity_dark: "Dark",
            theme_polarity_light: "Light",
            weather_anim_label: "Weather & Ambient Orbs",
            ui_mode_label: "Interface Mode",
            ui_mode_minimal: "Minimal Native",
            ui_mode_liquid_glass: "Liquid Glass",
            poll_interval_label: "Polling Interval",
            language_label: "Language",
            tray_minimize_label: "Minimize to Tray on Close",
            reset_minmax: "Reset Min/Max",
            hide_to_tray: "To Tray",
            tray_show: "Open Monitor",
            tray_exit: "Exit",
            tray_pins_title: "Tray Live Metrics (max 5)",
        }
    } else {
        UiStrings {
            app_title: "PC Resource Monitor",
            nav_overview: "Сводка",
            nav_sensors: "Датчики",
            nav_peripherals: "Периферия",
            nav_charts: "Графики",
            nav_themes: "Темы",
            nav_settings: "Настройки",
            col_sensor: "Датчик",
            col_current: "Текущее",
            col_min: "Минимум",
            col_max: "Максимум",
            theme_polarity_dark: "Тёмная",
            theme_polarity_light: "Светлая",
            weather_anim_label: "Анимация погоды и сфер",
            ui_mode_label: "Режим интерфейса",
            ui_mode_minimal: "Minimal Native",
            ui_mode_liquid_glass: "Liquid Glass",
            poll_interval_label: "Интервал опроса",
            language_label: "Язык интерфейса",
            tray_minimize_label: "Сворачивать в трей при закрытии",
            reset_minmax: "Сброс Min/Max",
            hide_to_tray: "В трей",
            tray_show: "Открыть монитор",
            tray_exit: "Выход",
            tray_pins_title: "Показатели в трее (до 5)",
        }
    }
}

