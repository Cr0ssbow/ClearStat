use crate::catalog::{AppThemeDefinition, ThemeSurfacePalette, WeatherEffectKind};
use crate::color::{ArgbColor, parse_hex_color, rgb_to_hue};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomThemeConfig {
    pub id: String,
    pub name: String,
    pub accent_primary: String,
    pub accent_secondary: String,
    pub background_color: String,
    pub card_opacity: u8,
    pub weather_effect: String,
    pub background_image_path: Option<String>,
    pub background_image_opacity: u8,
    pub is_light: bool,
}

impl Default for CustomThemeConfig {
    fn default() -> Self {
        Self {
            id: "custom-1".to_string(),
            name: "My Theme".to_string(),
            accent_primary: "#38BDF8".to_string(),
            accent_secondary: "#818CF8".to_string(),
            background_color: "#0B1120".to_string(),
            card_opacity: 72,
            weather_effect: "aurora".to_string(),
            background_image_path: None,
            background_image_opacity: 60,
            is_light: false,
        }
    }
}

impl CustomThemeConfig {
    pub fn from_builtin(
        def: &AppThemeDefinition,
        is_light: bool,
        new_id: String,
        new_name: String,
        bg_image: Option<String>,
        bg_image_opacity: u8,
    ) -> Self {
        let pal = def.palette(is_light);
        Self {
            id: new_id,
            name: new_name,
            accent_primary: pal.accent_primary.to_hex_rgb(),
            accent_secondary: pal.accent_secondary.to_hex_rgb(),
            background_color: pal.window_bg_top.to_hex_rgb(),
            card_opacity: 72,
            weather_effect: weather_to_slug(def.weather_effect).to_string(),
            background_image_path: bg_image,
            background_image_opacity: bg_image_opacity.clamp(15, 100),
            is_light,
        }
    }

    pub fn sanitize(&mut self) {
        let clean_name = self.name.trim();
        if clean_name.is_empty() {
            self.name = "Custom Theme".to_string();
        } else {
            self.name = clean_name.chars().take(40).collect();
        }
        if self.id.trim().is_empty() {
            self.id = "custom-imported".to_string();
        }
        if parse_hex_color(&self.accent_primary).is_none() {
            self.accent_primary = "#38BDF8".to_string();
        }
        if parse_hex_color(&self.accent_secondary).is_none() {
            self.accent_secondary = "#818CF8".to_string();
        }
        if parse_hex_color(&self.background_color).is_none() {
            self.background_color = if self.is_light {
                "#EEF4FB".to_string()
            } else {
                "#0B1120".to_string()
            };
        }
        self.card_opacity = self.card_opacity.clamp(25, 95);
        self.background_image_opacity = self.background_image_opacity.clamp(15, 100);
        self.weather_effect = weather_to_slug(self.parsed_weather()).to_string();
    }

    pub fn parsed_weather(&self) -> WeatherEffectKind {
        weather_from_slug(&self.weather_effect)
    }

    pub fn preview_colors(&self) -> [ArgbColor; 3] {
        [
            parse_hex_color(&self.accent_primary).unwrap_or(ArgbColor::rgb(56, 189, 248)),
            parse_hex_color(&self.accent_secondary).unwrap_or(ArgbColor::rgb(129, 140, 248)),
            parse_hex_color(&self.background_color).unwrap_or(ArgbColor::rgb(15, 23, 42)),
        ]
    }

    /// Derives a full high-contrast Liquid Glass surface palette from the custom colors & opacity.
    pub fn build_palette(&self, use_light_polarity: bool) -> ThemeSurfacePalette {
        let acc1 = parse_hex_color(&self.accent_primary).unwrap_or(ArgbColor::rgb(56, 189, 248));
        let acc2 = parse_hex_color(&self.accent_secondary).unwrap_or(ArgbColor::rgb(129, 140, 248));
        let user_bg = parse_hex_color(&self.background_color).unwrap_or(ArgbColor::rgb(11, 17, 32));

        let luma = (0.299 * user_bg.r as f32 + 0.587 * user_bg.g as f32 + 0.114 * user_bg.b as f32) / 255.0;
        let bg = if use_light_polarity && luma < 0.55 {
            ArgbColor::rgb(
                (232.0 + user_bg.r as f32 * 0.08).min(248.0) as u8,
                (238.0 + user_bg.g as f32 * 0.08).min(250.0) as u8,
                (246.0 + user_bg.b as f32 * 0.08).min(254.0) as u8,
            )
        } else if !use_light_polarity && luma > 0.55 {
            ArgbColor::rgb(12, 18, 32)
        } else {
            user_bg
        };

        let card_alpha = ((self.card_opacity.clamp(25, 95) as f32 / 100.0) * 255.0) as u8;
        let inner_alpha = card_alpha.saturating_sub(25).max(36);
        let h1 = rgb_to_hue(acc1);
        let h2 = rgb_to_hue(acc2);

        if use_light_polarity {
            ThemeSurfacePalette {
                window_bg_top: bg,
                primary_text: ArgbColor::rgb(15, 23, 42),
                secondary_text: ArgbColor::rgb(71, 85, 105),
                disabled_text: ArgbColor::rgb(148, 163, 184),
                glass_card_top: ArgbColor::rgb(255, 255, 255).with_alpha(card_alpha.max(150)),
                glass_card_mid: ArgbColor::rgb(248, 250, 252).with_alpha(card_alpha.max(135)),
                glass_card_bottom: ArgbColor::rgb(241, 245, 249).with_alpha(card_alpha.max(125)),
                glass_border_top: ArgbColor::argb(180, 255, 255, 255),
                glass_border_mid: acc1.with_alpha(95),
                glass_border_bottom: ArgbColor::argb(110, 148, 163, 184),
                glass_inner_top: ArgbColor::rgb(255, 255, 255).with_alpha(inner_alpha.max(120)),
                glass_inner_bottom: ArgbColor::rgb(241, 245, 249).with_alpha(inner_alpha.max(100)),
                glass_inner_border: ArgbColor::argb(110, 148, 163, 184),
                accent_primary: acc1,
                accent_secondary: acc2,
                control_bg: ArgbColor::argb(210, 248, 250, 252),
                control_hover_bg: ArgbColor::argb(235, 226, 232, 240),
                control_disabled_bg: ArgbColor::argb(150, 241, 245, 249),
                control_border: ArgbColor::argb(150, 148, 163, 184),
                control_hover_border: acc1,
                control_disabled_border: ArgbColor::argb(100, 203, 213, 225),
                control_arrow: ArgbColor::rgb(71, 85, 105),
                popup_bg: ArgbColor::argb(245, 255, 255, 255),
                popup_border: ArgbColor::argb(160, 148, 163, 184),
                item_hover: acc1.with_alpha(38),
                item_selected: acc1.with_alpha(72),
                grid_header_bg: ArgbColor::argb(220, 241, 245, 249),
                grid_alt_row: ArgbColor::argb(90, 248, 250, 252),
                grid_line: ArgbColor::argb(120, 203, 213, 225),
                tooltip_bg: ArgbColor::argb(245, 255, 255, 255),
                tooltip_fg: ArgbColor::rgb(15, 23, 42),
                speed_badge_bg: acc1.with_alpha(38),
                secondary_btn_bg: ArgbColor::argb(200, 241, 245, 249),
                secondary_btn_hover_bg: ArgbColor::argb(225, 226, 232, 240),
                active_tab_bg: acc1.with_alpha(55),
                active_tab_border: acc1,
                orb_hue1: h1,
                orb_hue2: h2,
                orb_hue3: (h1 + 35.0) % 360.0,
                orb_hue4: (h2 + 320.0) % 360.0,
                orb_hue_drift: 14.0,
                orb_saturation: 0.72,
                orb_lightness: 0.68,
            }
        } else {
            let card_top = bg.blend_over_opaque(ArgbColor::argb(38, 255, 255, 255));
            let card_mid = bg.blend_over_opaque(ArgbColor::argb(22, 255, 255, 255));
            let card_bot = bg.blend_over_opaque(ArgbColor::argb(12, 255, 255, 255));
            ThemeSurfacePalette {
                window_bg_top: bg,
                primary_text: ArgbColor::rgb(241, 245, 249),
                secondary_text: ArgbColor::rgb(160, 174, 192),
                disabled_text: ArgbColor::rgb(100, 116, 139),
                glass_card_top: card_top.with_alpha(card_alpha),
                glass_card_mid: card_mid.with_alpha(card_alpha.saturating_sub(14)),
                glass_card_bottom: card_bot.with_alpha(card_alpha.saturating_sub(24)),
                glass_border_top: ArgbColor::argb(80, 255, 255, 255),
                glass_border_mid: acc1.with_alpha(75),
                glass_border_bottom: ArgbColor::argb(34, 255, 255, 255),
                glass_inner_top: card_top.with_alpha(inner_alpha),
                glass_inner_bottom: bg.with_alpha(inner_alpha.saturating_sub(15)),
                glass_inner_border: ArgbColor::argb(46, 255, 255, 255),
                accent_primary: acc1,
                accent_secondary: acc2,
                control_bg: card_mid.with_alpha(195),
                control_hover_bg: card_top.with_alpha(225),
                control_disabled_bg: bg.with_alpha(140),
                control_border: ArgbColor::argb(56, 255, 255, 255),
                control_hover_border: acc1,
                control_disabled_border: ArgbColor::argb(30, 255, 255, 255),
                control_arrow: ArgbColor::rgb(180, 195, 214),
                popup_bg: card_mid.with_alpha(244),
                popup_border: acc1.with_alpha(110),
                item_hover: acc1.with_alpha(40),
                item_selected: acc1.with_alpha(72),
                grid_header_bg: card_top.with_alpha(210),
                grid_alt_row: card_mid.with_alpha(110),
                grid_line: ArgbColor::argb(40, 255, 255, 255),
                tooltip_bg: bg.with_alpha(240),
                tooltip_fg: ArgbColor::rgb(241, 245, 249),
                speed_badge_bg: acc1.with_alpha(48),
                secondary_btn_bg: card_mid.with_alpha(180),
                secondary_btn_hover_bg: card_top.with_alpha(220),
                active_tab_bg: acc1.with_alpha(64),
                active_tab_border: acc1,
                orb_hue1: h1,
                orb_hue2: h2,
                orb_hue3: (h1 + 38.0) % 360.0,
                orb_hue4: (h2 + 322.0) % 360.0,
                orb_hue_drift: 16.0,
                orb_saturation: 0.78,
                orb_lightness: 0.48,
            }
        }
    }

    pub fn export_json(&self) -> Result<String, serde_json::Error> {
        let mut clean = self.clone();
        clean.sanitize();
        serde_json::to_string_pretty(&clean)
    }

    pub fn import_json(raw: &str) -> Result<Self, serde_json::Error> {
        let clean_raw = raw.trim_start_matches('\u{FEFF}');
        let mut parsed: CustomThemeConfig = serde_json::from_str(clean_raw)?;
        parsed.sanitize();
        Ok(parsed)
    }
}

pub fn weather_to_slug(kind: WeatherEffectKind) -> &'static str {
    match kind {
        WeatherEffectKind::None => "none",
        WeatherEffectKind::Snow => "snow",
        WeatherEffectKind::RainAndPetals => "rain",
        WeatherEffectKind::SunMotes => "sun",
        WeatherEffectKind::AutumnLeaves => "leaves",
        WeatherEffectKind::AuroraStars => "aurora",
        WeatherEffectKind::NeonSparks => "neon",
        WeatherEffectKind::CosmicStars => "cosmos",
        WeatherEffectKind::OceanBubbles => "ocean",
        WeatherEffectKind::Embers => "embers",
        WeatherEffectKind::Fireplace => "fireplace",
        WeatherEffectKind::Aquarium => "aquarium",
        WeatherEffectKind::Bonsai => "bonsai",
    }
}

pub fn weather_from_slug(slug: &str) -> WeatherEffectKind {
    match slug.trim().to_ascii_lowercase().as_str() {
        "snow" => WeatherEffectKind::Snow,
        "rain" => WeatherEffectKind::RainAndPetals,
        "sun" => WeatherEffectKind::SunMotes,
        "leaves" => WeatherEffectKind::AutumnLeaves,
        "aurora" => WeatherEffectKind::AuroraStars,
        "neon" => WeatherEffectKind::NeonSparks,
        "cosmos" => WeatherEffectKind::CosmicStars,
        "ocean" => WeatherEffectKind::OceanBubbles,
        "embers" => WeatherEffectKind::Embers,
        "fireplace" => WeatherEffectKind::Fireplace,
        "aquarium" => WeatherEffectKind::Aquarium,
        "bonsai" => WeatherEffectKind::Bonsai,
        _ => WeatherEffectKind::None,
    }
}

