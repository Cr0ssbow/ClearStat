pub mod catalog;
pub mod color;
pub mod i18n;
pub mod icons;
pub mod particles;
pub mod settings;

pub use catalog::{AppThemeDefinition, DEFAULT_THEME_ID, THEMES, ThemeSurfacePalette, WeatherEffectKind, find_by_id};
pub use color::{ArgbColor, hsl_to_color};
pub use i18n::{LanguagePreference, UiStrings, detect_os_is_russian, resolve_is_english, tr, ui_strings};
pub use icons::{PathCmd, parse_svg_path, paths, weather_icon_path};
pub use particles::{AmbientOrbState, PARTICLE_POOL_SIZE, Particle, ParticleShape, WeatherSimulation, compute_ambient_orbs};
pub use settings::{AppSettings, OverviewConfig, SubsystemSettings, TraySensorPin, UiMode, WindowRect, default_settings_path, load_settings, save_settings};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_13_themes_present_with_valid_dark_and_light_palettes() {
        assert_eq!(THEMES.len(), 13);
        let expected_ids = [
            "standard",
            "winter-snow",
            "spring-rain",
            "summer-sun",
            "autumn-leaves",
            "aurora",
            "cyberpunk",
            "cosmos",
            "ocean",
            "sunset-ember",
            "fireplace",
            "aquarium",
            "bonsai",
        ];
        for id in expected_ids {
            let t = find_by_id(id);
            assert_eq!(t.id, id);
            assert_ne!(t.dark_palette.window_bg_top, t.light_palette.window_bg_top);
            assert_ne!(t.dark_palette.primary_text, t.light_palette.primary_text);
            assert!(!t.name(false).is_empty());
            assert!(!t.name(true).is_empty());
        }
        assert_eq!(find_by_id("unknown-id").id, DEFAULT_THEME_ID);
    }

    #[test]
    fn weather_simulation_uses_fixed_pool_of_40_particles() {
        let mut sim = WeatherSimulation::new();
        for theme in &THEMES {
            sim.configure(theme.weather_effect, false, true, 1200.0, 800.0);
            if theme.weather_effect == WeatherEffectKind::None {
                assert_eq!(sim.particles().len(), 0);
            } else {
                assert_eq!(sim.particles().len(), PARTICLE_POOL_SIZE);
                sim.update(0.033, 1200.0, 800.0);
                sim.update(0.066, 1200.0, 800.0);
                assert_eq!(sim.particles().len(), PARTICLE_POOL_SIZE);
            }
        }
        sim.configure(WeatherEffectKind::Snow, true, false, 1200.0, 800.0);
        assert_eq!(sim.particles().len(), 0);
    }

    #[test]
    fn vector_icon_paths_parse_cleanly() {
        for theme in &THEMES {
            let d = weather_icon_path(theme.weather_effect);
            let cmds = parse_svg_path(d);
            assert!(!cmds.is_empty(), "empty path for {}", theme.id);
        }
        assert!(!parse_svg_path(paths::THERMOMETER).is_empty());
        assert!(!parse_svg_path(paths::PALETTE).is_empty());
    }

    #[test]
    fn settings_roundtrip_and_sanitization() {
        let tmp = std::env::temp_dir().join("hwmon_themes_test_settings.json");
        let _ = std::fs::remove_file(&tmp);

        let mut s = AppSettings::default();
        s.ui_mode = UiMode::Minimal;
        s.theme_id = "cyberpunk".to_string();
        s.is_light_theme = true;
        s.weather_animation_enabled = false;
        s.language = LanguagePreference::Ru;
        s.poll_interval_ms = 500;
        s.window_rect = Some(WindowRect {
            x: 100,
            y: 120,
            width: 1120,
            height: 740,
        });
        save_settings(&s, Some(&tmp));

        let loaded = load_settings(Some(&tmp));
        assert_eq!(loaded, s);

        std::fs::write(&tmp, r#"{"theme_id":"missing","poll_interval_ms":9999}"#).unwrap();
        let sanitized = load_settings(Some(&tmp));
        assert_eq!(sanitized.theme_id, DEFAULT_THEME_ID);
        assert_eq!(sanitized.poll_interval_ms, 2000);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn language_resolution_respects_auto_ru_en() {
        assert!(!resolve_is_english(LanguagePreference::Ru, false));
        assert!(resolve_is_english(LanguagePreference::En, true));
        assert!(!resolve_is_english(LanguagePreference::Auto, true));
        assert!(resolve_is_english(LanguagePreference::Auto, false));
    }
}
