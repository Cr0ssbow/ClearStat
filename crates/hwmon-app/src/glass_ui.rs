use crate::app_state::{ActivePage, AppState, HitRegion, UiAction};
use hwmon_core::peripherals::{CapabilitySupport, PeripheralKind, TransportPreference};
use hwmon_core::{SensorGroup, SensorNode};
use hwmon_themes::{
    ArgbColor, LanguagePreference, PARTICLE_POOL_SIZE, ParticleShape, PathCmd,
    PeripheralTransportOverride, THEMES, ThemeSurfacePalette, UiMode, compute_ambient_orbs,
    parse_hex_color, parse_svg_path, paths, tr, ui_strings, weather_icon_path,
};
use std::collections::HashMap;
use windows::Win32::Foundation::{GENERIC_READ, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT,
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1PathGeometry, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapInterpolationModeFant, WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{PCWSTR, w};
use windows_numerics::{Matrix3x2, Vector2 as D2D_POINT_2F};

const D2DERR_RECREATE_TARGET_HR: i32 = 0x8899_000Cu32 as i32;

const ORB_TEX_W: usize = 160;
const ORB_TEX_H: usize = 104;

#[derive(Debug, Clone, Copy)]
enum OverviewCardKind {
    Cpu,
    Gpu,
    Ram,
    Storage,
    NetAndSys,
    Battery,
}

pub struct LiquidGlassUi {
    hwnd: HWND,
    d2d_factory: ID2D1Factory,
    fmt_title: IDWriteTextFormat,
    fmt_heading: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_small: IDWriteTextFormat,
    fmt_value_right: IDWriteTextFormat,
    fmt_center_bold: IDWriteTextFormat,
    icon_cache: HashMap<&'static str, ID2D1PathGeometry>,
    leaf_geom: ID2D1PathGeometry,
    flame_geom: ID2D1PathGeometry,
    fish_right_geom: ID2D1PathGeometry,
    fish_left_geom: ID2D1PathGeometry,
    // Device-dependent resources: released on minimize-to-tray for 0 MB VRAM!
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    orb_layer_bmp: Option<ID2D1Bitmap>,
    orb_pixels: Vec<u8>,
    last_orb_bucket: u64,
    last_orb_theme: (String, bool),
    bg_image_bmp: Option<ID2D1Bitmap>,
    bg_image_size: (u32, u32),
    loaded_bg_path: Option<String>,
}

impl LiquidGlassUi {
    pub fn new(hwnd: HWND) -> windows::core::Result<Self> {
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        let fmt_title = make_text_format(&dwrite_factory, 18.5, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let fmt_heading = make_text_format(&dwrite_factory, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let fmt_body = make_text_format(&dwrite_factory, 12.5, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let fmt_small = make_text_format(&dwrite_factory, 11.0, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        let fmt_value_right = make_text_format(&dwrite_factory, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let fmt_center_bold = make_text_format(&dwrite_factory, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;

        let mut icon_cache = HashMap::new();
        for path_str in [
            paths::COLLAPSE_ARROW,
            paths::MENU_LINES,
            paths::DIAGNOSTICS,
            paths::PALETTE,
            paths::THERMOMETER,
            paths::MOON,
            paths::SUN,
            paths::GRID_ALL,
            paths::CHART_LINE,
            paths::TRANSLATE,
            paths::PERIPHERALS,
            paths::MOUSE,
            paths::KEYBOARD,
            paths::HEADPHONES,
            paths::MICROPHONE,
            paths::BLUETOOTH,
            paths::USB_CABLE,
            paths::RADIO_WAVE,
            paths::BATTERY_SMALL,
        ] {
            if let Ok(g) = build_svg_geometry(&d2d_factory, path_str) {
                icon_cache.insert(path_str, g);
            }
        }
        for t in &THEMES {
            let p = weather_icon_path(t.weather_effect);
            if !icon_cache.contains_key(p) {
                if let Ok(g) = build_svg_geometry(&d2d_factory, p) {
                    icon_cache.insert(p, g);
                }
            }
        }

        let leaf_geom = build_leaf_geometry(&d2d_factory)?;
        let flame_geom = build_flame_geometry(&d2d_factory)?;
        let fish_right_geom = build_fish_geometry(&d2d_factory, true)?;
        let fish_left_geom = build_fish_geometry(&d2d_factory, false)?;

        Ok(Self {
            hwnd,
            d2d_factory,
            fmt_title,
            fmt_heading,
            fmt_body,
            fmt_small,
            fmt_value_right,
            fmt_center_bold,
            icon_cache,
            leaf_geom,
            flame_geom,
            fish_right_geom,
            fish_left_geom,
            rt: None,
            brush: None,
            orb_layer_bmp: None,
            orb_pixels: vec![0u8; ORB_TEX_W * ORB_TEX_H * 4],
            last_orb_bucket: u64::MAX,
            last_orb_theme: (String::new(), false),
            bg_image_bmp: None,
            bg_image_size: (0, 0),
            loaded_bg_path: None,
        })
    }

    pub fn release_gpu_resources(&mut self) {
        self.bg_image_bmp = None;
        self.loaded_bg_path = None;
        self.orb_layer_bmp = None;
        self.brush = None;
        self.rt = None;
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if let Some(rt) = &self.rt {
            let size = D2D_SIZE_U {
                width: width.max(1),
                height: height.max(1),
            };
            unsafe {
                let _ = rt.Resize(&size);
            }
        }
    }

    fn ensure_target(&mut self) -> Option<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)> {
        if let (Some(rt), Some(brush)) = (&self.rt, &self.brush) {
            return Some((rt.clone(), brush.clone()));
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let width = (rc.right - rc.left).max(1) as u32;
        let height = (rc.bottom - rc.top).max(1) as u32;

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: self.hwnd,
            pixelSize: D2D_SIZE_U { width, height },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };

        let rt = unsafe { self.d2d_factory.CreateHwndRenderTarget(&rt_props, &hwnd_props) }.ok()?;
        unsafe {
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        let brush = unsafe { rt.CreateSolidColorBrush(&d2d_color(ArgbColor::rgb(255, 255, 255)), None) }.ok()?;
        self.orb_layer_bmp = create_orb_layer_bitmap(&rt).ok();
        self.rt = Some(rt.clone());
        self.brush = Some(brush.clone());
        Some((rt, brush))
    }

    pub fn render(&mut self, state: &mut AppState) {
        let Some((rt, brush)) = self.ensure_target() else {
            return;
        };

        let size = unsafe { rt.GetSize() };
        let w = size.width.max(320.0);
        let h = size.height.max(240.0);

        state.sync_weather(w, h);
        let elapsed = state.start_time.elapsed().as_secs_f64();
        if state.settings.weather_animation_enabled {
            state.weather.update(elapsed, w, h);
        }

        let is_light = state.settings.is_light_theme;
        let pal = state.resolved_palette();
        let active_theme_id = state.settings.theme_id.clone();
        let (bg_path_opt, bg_opacity_pct) = {
            let (p, op) = state.resolved_background_image();
            (p.map(str::to_string), op)
        };
        if self.loaded_bg_path != bg_path_opt {
            self.bg_image_bmp = bg_path_opt
                .as_deref()
                .and_then(|path| load_wic_d2d_bitmap(&rt, path));
            if let Some(bmp) = &self.bg_image_bmp {
                let sz = unsafe { bmp.GetPixelSize() };
                self.bg_image_size = (sz.width.max(1), sz.height.max(1));
            } else {
                self.bg_image_size = (0, 0);
            }
            self.loaded_bg_path = bg_path_opt;
        }
        state.hits.clear();

        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&d2d_color(pal.window_bg_top)));
        }

        // 1. Ambient Orbs Layer (throttled CPU gradient upload + GPU compositing)
        if state.settings.weather_animation_enabled {
            if let Some(bmp) = &self.orb_layer_bmp {
                let bucket = (elapsed * 7.0) as u64; // ~140ms cadence for slow-moving blurred orbs
                if self.last_orb_bucket != bucket
                    || self.last_orb_theme.0 != active_theme_id
                    || self.last_orb_theme.1 != is_light
                {
                    let orbs = compute_ambient_orbs(&pal, elapsed, w as f64, h as f64);
                    render_orbs_to_bitmap(
                        bmp,
                        &mut self.orb_pixels,
                        pal.window_bg_top,
                        &orbs,
                        w,
                        h,
                    );
                    self.last_orb_bucket = bucket;
                    self.last_orb_theme = (active_theme_id, is_light);
                }
                let dst = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                };
                unsafe {
                    rt.DrawBitmap(
                        bmp,
                        Some(&dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
            }
        }

        // 1b. Optional User Background Wallpaper (aspect-fill cover behind cards)
        if let Some(bg_bmp) = &self.bg_image_bmp {
            let src = compute_cover_crop(self.bg_image_size.0, self.bg_image_size.1, w, h);
            let dst = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w,
                bottom: h,
            };
            let op = (bg_opacity_pct.clamp(15, 100) as f32) / 100.0;
            unsafe {
                rt.DrawBitmap(
                    bg_bmp,
                    Some(&dst),
                    op,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    Some(&src),
                );
            }
        }

        // 2. Pooled Weather Particle Layer (<= 40 particles, zero per-frame allocations)
        if state.settings.weather_animation_enabled {
            let particles = state.weather.particles();
            let count = particles.len().min(PARTICLE_POOL_SIZE);
            for p in &particles[..count] {
                draw_particle(
                    &rt,
                    &brush,
                    p,
                    &self.leaf_geom,
                    &self.flame_geom,
                    &self.fish_right_geom,
                    &self.fish_left_geom,
                );
            }
        }

        // 3. Layout: Sidebar + Main Content Area
        let pad = 14.0f32;
        let sidebar_w = if state.sidebar_collapsed { 64.0 } else { 216.0 };
        let content_x = pad + sidebar_w + 14.0;
        let content_w = (w - content_x - pad).max(260.0);
        let content_h = (h - pad * 2.0).max(200.0);

        self.draw_sidebar(&rt, &brush, state, &pal, pad, pad, sidebar_w, content_h);

        // Clip main scrollable area
        let clip_rc = D2D_RECT_F {
            left: content_x,
            top: pad,
            right: content_x + content_w,
            bottom: pad + content_h,
        };
        unsafe {
            rt.PushAxisAlignedClip(&clip_rc, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let total_content_h = match state.active_page {
            ActivePage::Overview => self.draw_overview(&rt, &brush, state, &pal, content_x, pad - state.scroll_y, content_w),
            ActivePage::Sensors => self.draw_sensors(&rt, &brush, state, &pal, content_x, pad - state.scroll_y, content_w),
            ActivePage::Peripherals => self.draw_peripherals(&rt, &brush, state, &pal, content_x, pad - state.scroll_y, content_w),
            ActivePage::Charts => self.draw_charts(&rt, &brush, state, &pal, content_x, pad - state.scroll_y, content_w),
            ActivePage::Themes => self.draw_themes(&rt, &brush, state, &pal, content_x, pad - state.scroll_y, content_w),
            ActivePage::Settings => self.draw_settings(&rt, &brush, state, &pal, content_x, pad - state.scroll_y, content_w),
        };

        unsafe {
            rt.PopAxisAlignedClip();
        }

        state.max_scroll_y = (total_content_h - content_h).max(0.0);
        if state.scroll_y > state.max_scroll_y {
            state.scroll_y = state.max_scroll_y;
        }

        let hr = unsafe { rt.EndDraw(None, None) };
        if let Err(e) = hr {
            if e.code().0 == D2DERR_RECREATE_TARGET_HR {
                self.release_gpu_resources();
            }
        }
    }

    fn draw_sidebar(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        draw_glass_card(rt, brush, pal, x, y, w, h, 16.0);
        let s = ui_strings(state.is_english);
        let is_col = state.sidebar_collapsed;

        // Header + collapse button
        let btn_x = if is_col { x + (w - 34.0) * 0.5 } else { x + w - 44.0 };
        let btn_y = y + 12.0;
        let collapse_hit = state.hits.len();
        state.hits.push(HitRegion {
            x: btn_x,
            y: btn_y,
            w: 34.0,
            h: 32.0,
            action: UiAction::ToggleSidebar,
        });
        let hovered = state.hovered_hit == Some(collapse_hit);
        draw_pill(
            rt,
            brush,
            btn_x,
            btn_y,
            34.0,
            32.0,
            9.0,
            if hovered { pal.control_hover_bg } else { pal.control_bg },
            pal.control_border,
        );
        self.draw_icon(
            rt,
            brush,
            if is_col { paths::MENU_LINES } else { paths::COLLAPSE_ARROW },
            btn_x + 8.0,
            btn_y + 7.0,
            18.0,
            pal.primary_text,
        );

        if !is_col {
            draw_text(rt, brush, &self.fmt_heading, "ClearStat", x + 16.0, y + 12.0, w - 66.0, 32.0, pal.primary_text);
        }

        // Nav items
        let nav_items = [
            (ActivePage::Overview, s.nav_overview, paths::GRID_ALL),
            (ActivePage::Sensors, s.nav_sensors, paths::THERMOMETER),
            (ActivePage::Peripherals, s.nav_peripherals, paths::PERIPHERALS),
            (ActivePage::Charts, s.nav_charts, paths::CHART_LINE),
            (ActivePage::Themes, s.nav_themes, paths::PALETTE),
            (ActivePage::Settings, s.nav_settings, paths::DIAGNOSTICS),
        ];

        let mut ny = y + 60.0;
        for (page, label, icon_path) in nav_items {
            let active = state.active_page == page;
            let hit_idx = state.hits.len();
            let item_x = x + 10.0;
            let item_w = w - 20.0;
            let item_h = 38.0;
            state.hits.push(HitRegion {
                x: item_x,
                y: ny,
                w: item_w,
                h: item_h,
                action: UiAction::SelectPage(page),
            });
            let is_hov = state.hovered_hit == Some(hit_idx);
            let bg = if active {
                pal.active_tab_bg
            } else if is_hov {
                pal.item_hover
            } else {
                ArgbColor::argb(0, 0, 0, 0)
            };
            let border = if active {
                pal.active_tab_border
            } else {
                ArgbColor::argb(0, 0, 0, 0)
            };
            if bg.a > 0 {
                draw_pill(rt, brush, item_x, ny, item_w, item_h, 10.0, bg, border);
            }
            let icon_x = if is_col { item_x + (item_w - 20.0) * 0.5 } else { item_x + 11.0 };
            let icon_col = if active { pal.primary_text } else { pal.secondary_text };
            self.draw_icon(rt, brush, icon_path, icon_x, ny + 9.0, 20.0, icon_col);
            if !is_col {
                draw_text(rt, brush, &self.fmt_body, label, item_x + 40.0, ny, item_w - 48.0, item_h, pal.primary_text);
            }
            ny += 44.0;
        }

        // Bottom quick controls
        let mut by = y + h - 140.0;
        let quick_actions = [
            (
                UiAction::TogglePolarity,
                if state.settings.is_light_theme { paths::SUN } else { paths::MOON },
                if state.settings.is_light_theme { s.theme_polarity_light } else { s.theme_polarity_dark },
            ),
            (
                UiAction::CycleLanguage,
                paths::TRANSLATE,
                state.settings.language.display_label(state.is_english),
            ),
            (
                UiAction::SetUiMode(UiMode::Minimal),
                paths::DIAGNOSTICS,
                s.ui_mode_minimal,
            ),
        ];
        for (act, icon, label) in quick_actions {
            let item_x = x + 10.0;
            let item_w = w - 20.0;
            let hit_idx = state.hits.len();
            state.hits.push(HitRegion {
                x: item_x,
                y: by,
                w: item_w,
                h: 30.0,
                action: act,
            });
            let is_hov = state.hovered_hit == Some(hit_idx);
            draw_pill(
                rt,
                brush,
                item_x,
                by,
                item_w,
                30.0,
                8.0,
                if is_hov { pal.control_hover_bg } else { pal.secondary_btn_bg },
                pal.control_border,
            );
            let ix = if is_col { item_x + (item_w - 16.0) * 0.5 } else { item_x + 9.0 };
            self.draw_icon(rt, brush, icon, ix, by + 7.0, 16.0, pal.accent_secondary);
            if !is_col {
                draw_text(rt, brush, &self.fmt_small, label, item_x + 32.0, by + 7.0, item_w - 38.0, 20.0, pal.primary_text);
            }
            by += 35.0;
        }

        // Hide to tray button
        let tray_x = x + 10.0;
        let tray_w = w - 20.0;
        let hit_idx = state.hits.len();
        state.hits.push(HitRegion {
            x: tray_x,
            y: by,
            w: tray_w,
            h: 30.0,
            action: UiAction::HideToTray,
        });
        let is_hov = state.hovered_hit == Some(hit_idx);
        draw_pill(
            rt,
            brush,
            tray_x,
            by,
            tray_w,
            30.0,
            8.0,
            if is_hov { pal.item_selected } else { pal.control_bg },
            pal.accent_primary.with_alpha(130),
        );
        if is_col {
            draw_text(rt, brush, &self.fmt_center_bold, "T", tray_x, by, tray_w, 30.0, pal.primary_text);
        } else {
            draw_text(rt, brush, &self.fmt_center_bold, s.hide_to_tray, tray_x, by, tray_w, 30.0, pal.primary_text);
        }
    }

    fn draw_overview(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let en = state.is_english;
        let ov = state.settings.overview.clone();
        let tree = state.telemetry.tree().clone();
        let mut cy = y;

        // Top Header Card
        draw_glass_card(rt, brush, pal, x, cy, w, 64.0, 14.0);
        draw_text(
            rt,
            brush,
            &self.fmt_title,
            tr(en, "Сводка системы", "System Overview"),
            x + 18.0,
            cy + 6.0,
            w - 390.0,
            28.0,
            pal.primary_text,
        );

        let mut sub_parts = Vec::new();
        if ov.show_header_os {
            sub_parts.push(format!(
                "{} · {}",
                tree.static_info.os.computer_name, tree.static_info.os.os_name
            ));
        }
        if ov.show_header_uptime {
            if let Some(up) = sensor_val(&tree, "sys.uptime") {
                sub_parts.push(format!("{}: {:.2} {}", tr(en, "Аптайм", "Uptime"), up, tr(en, "ч", "h")));
            }
        }
        sub_parts.push(state.resolved_theme_name().to_string());
        let subtitle = sub_parts.join("  ·  ");
        draw_text(rt, brush, &self.fmt_small, &subtitle, x + 18.0, cy + 36.0, w - 390.0, 20.0, pal.secondary_text);

        // Customize button
        let cust_w = 138.0;
        let cust_x = if ov.show_header_theme_badge {
            x + w - 210.0 - cust_w - 22.0
        } else {
            x + w - cust_w - 14.0
        };
        let hit_cust = state.hits.len();
        state.hits.push(HitRegion {
            x: cust_x,
            y: cy + 16.0,
            w: cust_w,
            h: 32.0,
            action: UiAction::ToggleOverviewEditor,
        });
        let cust_hov = state.hovered_hit == Some(hit_cust);
        draw_pill(
            rt,
            brush,
            cust_x,
            cy + 16.0,
            cust_w,
            32.0,
            9.0,
            if state.overview_edit_mode {
                pal.active_tab_bg
            } else if cust_hov {
                pal.control_hover_bg
            } else {
                pal.secondary_btn_bg
            },
            if state.overview_edit_mode {
                pal.active_tab_border
            } else {
                pal.control_border
            },
        );
        draw_text(
            rt,
            brush,
            &self.fmt_center_bold,
            if state.overview_edit_mode {
                tr(en, "✓ Готово", "✓ Done")
            } else {
                tr(en, "⚙ Настроить", "⚙ Customize")
            },
            cust_x,
            cy + 16.0,
            cust_w,
            32.0,
            pal.primary_text,
        );

        if ov.show_header_theme_badge {
            let badge_w = 200.0;
            draw_pill(rt, brush, x + w - badge_w - 14.0, cy + 16.0, badge_w, 32.0, 10.0, pal.speed_badge_bg, pal.glass_inner_border);
            self.draw_icon(rt, brush, weather_icon_path(state.resolved_weather_effect()), x + w - badge_w - 4.0, cy + 23.0, 18.0, pal.accent_secondary);
            draw_text(rt, brush, &self.fmt_small, state.resolved_weather_label(), x + w - badge_w + 20.0, cy + 24.0, badge_w - 40.0, 20.0, pal.primary_text);
        }
        cy += 78.0;

        // Inline Overview Customizer Panel
        if state.overview_edit_mode {
            cy += self.draw_overview_editor(rt, brush, state, pal, x, cy, w);
        }

        let gap = 14.0;
        let col_w = (w - gap) * 0.5;
        let mut cards: Vec<OverviewCardKind> = Vec::with_capacity(6);
        if ov.show_cpu_card {
            cards.push(OverviewCardKind::Cpu);
        }
        if ov.show_gpu_card {
            cards.push(OverviewCardKind::Gpu);
        }
        if ov.show_ram_card {
            cards.push(OverviewCardKind::Ram);
        }
        if ov.show_storage_card {
            cards.push(OverviewCardKind::Storage);
        }
        if ov.show_network_card || ov.show_board_bios {
            cards.push(OverviewCardKind::NetAndSys);
        }
        if ov.show_battery {
            cards.push(OverviewCardKind::Battery);
        }

        let mut i = 0;
        while i < cards.len() {
            let left = cards[i];
            let right = cards.get(i + 1).copied();
            let row_h = 205.0f32;
            self.draw_overview_card(rt, brush, &tree, &ov, pal, en, left, x, cy, col_w, row_h);
            if let Some(rcard) = right {
                self.draw_overview_card(rt, brush, &tree, &ov, pal, en, rcard, x + col_w + gap, cy, col_w, row_h);
            }
            cy += row_h + gap;
            i += 2;
        }

        // Custom Pinned Sensors Section
        if !ov.custom_sensors.is_empty() {
            draw_text(
                rt,
                brush,
                &self.fmt_heading,
                tr(en, "Выбранные датчики на сводке", "Pinned Overview Sensors"),
                x + 4.0,
                cy,
                w - 8.0,
                24.0,
                pal.primary_text,
            );
            cy += 30.0;

            let cols = if w >= 840.0 { 3 } else { 2 };
            let cw = (w - gap * (cols - 1) as f32) / cols as f32;
            let ch = 72.0;
            let mut cidx = 0usize;
            for sid in &ov.custom_sensors {
                let cx = x + (cidx as f32) * (cw + gap);
                draw_glass_card(rt, brush, pal, cx, cy, cw, ch, 12.0);
                if let Some(node) = tree.find_sensor(sid) {
                    draw_text(rt, brush, &self.fmt_small, node.name(en), cx + 12.0, cy + 10.0, cw - 48.0, 18.0, pal.secondary_text);
                    let val_str = if let Some(v) = &node.value {
                        v.format_current(en)
                    } else {
                        node.text_value.clone().unwrap_or_else(|| "—".to_string())
                    };
                    draw_text(rt, brush, &self.fmt_title, &val_str, cx + 12.0, cy + 32.0, cw - 24.0, 28.0, pal.accent_secondary);
                } else {
                    draw_text(rt, brush, &self.fmt_small, sid, cx + 12.0, cy + 10.0, cw - 48.0, 18.0, pal.secondary_text);
                    draw_text(rt, brush, &self.fmt_body, "N/A", cx + 12.0, cy + 34.0, cw - 24.0, 22.0, pal.disabled_text);
                }

                // Remove "×" button
                let rx = cx + cw - 28.0;
                let ry = cy + 8.0;
                state.hits.push(HitRegion {
                    x: rx,
                    y: ry,
                    w: 20.0,
                    h: 20.0,
                    action: UiAction::ToggleOverviewCustomSensor(sid.clone()),
                });
                draw_pill(rt, brush, rx, ry, 20.0, 20.0, 6.0, pal.control_bg, pal.control_border);
                draw_text(rt, brush, &self.fmt_center_bold, "×", rx, ry, 20.0, 20.0, pal.primary_text);

                cidx += 1;
                if cidx == cols {
                    cidx = 0;
                    cy += ch + gap;
                }
            }
            if cidx > 0 {
                cy += ch + gap;
            }
        }

        cy - y + 16.0
    }

    fn draw_overview_editor(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let en = state.is_english;
        let ov = state.settings.overview.clone();

        let groups: [(&str, &[(&str, &str, &str, bool)]); 6] = [
            (
                tr(en, "Шапка:", "Header:"),
                &[
                    ("header.os", "ОС / ПК", "OS / Host", ov.show_header_os),
                    ("header.uptime", "Аптайм", "Uptime", ov.show_header_uptime),
                    ("header.badge", "Бейдж темы", "Theme Badge", ov.show_header_theme_badge),
                ],
            ),
            (
                "CPU:",
                &[
                    ("cpu.card", "Карточка", "Card", ov.show_cpu_card),
                    ("cpu.brand", "Модель", "Model", ov.show_cpu_brand),
                    ("cpu.load", "Загрузка %", "Load %", ov.show_cpu_load),
                    ("cpu.clock", "Частота", "Clock", ov.show_cpu_clock),
                    ("cpu.topology", "Ядра/Потоки", "Cores", ov.show_cpu_topology),
                    ("cpu.caches", "Кэши L1-L3", "Caches", ov.show_cpu_caches),
                    ("cpu.threads", "График потоков", "Thread Bars", ov.show_cpu_thread_bars),
                ],
            ),
            (
                "GPU:",
                &[
                    ("gpu.card", "Карточка", "Card", ov.show_gpu_card),
                    ("gpu.name", "Модель", "Model", ov.show_gpu_name),
                    ("gpu.temp", "Темп. °C", "Temp °C", ov.show_gpu_temp),
                    ("gpu.load", "Загрузка %", "Load %", ov.show_gpu_load),
                    ("gpu.vram", "VRAM", "VRAM", ov.show_gpu_vram),
                    ("gpu.clocks", "Частоты", "Clocks", ov.show_gpu_clocks),
                    ("gpu.fan_power", "Кулер / Вт", "Fan / W", ov.show_gpu_fan_power),
                ],
            ),
            (
                "RAM:",
                &[
                    ("ram.card", "Карточка", "Card", ov.show_ram_card),
                    ("ram.load", "Загрузка %", "Load %", ov.show_ram_load),
                    ("ram.used", "Объём ГБ", "Used GB", ov.show_ram_used_avail),
                    ("ram.commit", "Commit / Кэш", "Commit/Cache", ov.show_ram_commit_cache),
                    ("ram.dimms", "Слоты DIMM", "DIMM Slots", ov.show_ram_dimms),
                ],
            ),
            (
                tr(en, "Диски:", "Storage:"),
                &[
                    ("storage.card", "Карточка", "Card", ov.show_storage_card),
                    ("storage.temp", "Темп. °C", "Temp °C", ov.show_storage_temp),
                    ("storage.health", "Ресурс %", "Health %", ov.show_storage_health),
                    ("storage.tbw", "TBW / Часы", "TBW / Hours", ov.show_storage_tbw_hours),
                    ("storage.rw", "Чтение/Запись", "R/W MB/s", ov.show_storage_rw_speed),
                ],
            ),
            (
                tr(en, "Сеть/Плата:", "Net/Sys:"),
                &[
                    ("net.card", "Сеть (карточка)", "Network Card", ov.show_network_card),
                    ("net.link", "Скорость линка", "Link Mbps", ov.show_net_link_speed),
                    ("net.rx_tx", "Приём/Отдача", "Rx / Tx", ov.show_net_rx_tx),
                    ("sys.board", "Плата / BIOS", "Board / BIOS", ov.show_board_bios),
                    ("sys.battery", "Батарея", "Battery", ov.show_battery),
                ],
            ),
        ];

        let panel_h = 266.0;
        draw_glass_card(rt, brush, pal, x, y, w, panel_h, 14.0);
        draw_text(
            rt,
            brush,
            &self.fmt_heading,
            tr(en, "Параметры сводки (любой датчик также можно добавить со вкладки «Датчики»)", "Overview Parameters (pin any individual sensor from the Sensors tab)"),
            x + 16.0,
            y + 10.0,
            w - 170.0,
            24.0,
            pal.primary_text,
        );

        let rst_x = x + w - 144.0;
        state.hits.push(HitRegion {
            x: rst_x,
            y: y + 8.0,
            w: 128.0,
            h: 26.0,
            action: UiAction::ResetOverviewDefaults,
        });
        draw_pill(rt, brush, rst_x, y + 8.0, 128.0, 26.0, 7.0, pal.secondary_btn_bg, pal.control_border);
        draw_text(rt, brush, &self.fmt_center_bold, tr(en, "Сбросить", "Reset"), rst_x, y + 8.0, 128.0, 26.0, pal.primary_text);

        let mut ry = y + 42.0;
        for (gtitle, items) in groups {
            draw_text(rt, brush, &self.fmt_small, gtitle, x + 16.0, ry + 5.0, 88.0, 20.0, pal.accent_secondary);
            let mut px = x + 106.0;
            for &(key, ru, en_lbl, on) in items {
                let lbl = format!("{} {}", if on { "✓" } else { "○" }, tr(en, ru, en_lbl));
                let pw = ((lbl.chars().count() as f32) * 7.2 + 22.0).clamp(76.0, 136.0);
                if px + pw > x + w - 14.0 {
                    ry += 30.0;
                    px = x + 106.0;
                }
                let hit_idx = state.hits.len();
                state.hits.push(HitRegion {
                    x: px,
                    y: ry,
                    w: pw,
                    h: 25.0,
                    action: UiAction::ToggleOverviewParam(key),
                });
                let hov = state.hovered_hit == Some(hit_idx);
                draw_pill(
                    rt,
                    brush,
                    px,
                    ry,
                    pw,
                    25.0,
                    7.0,
                    if on { pal.active_tab_bg } else if hov { pal.control_hover_bg } else { pal.control_bg },
                    if on { pal.active_tab_border } else { pal.control_border },
                );
                draw_text(rt, brush, &self.fmt_center_bold, &lbl, px, ry, pw, 25.0, pal.primary_text);
                px += pw + 6.0;
            }
            ry += 33.0;
        }
        panel_h + 14.0
    }

    fn draw_overview_card(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        tree: &hwmon_core::SensorTree,
        ov: &hwmon_themes::OverviewConfig,
        pal: &ThemeSurfacePalette,
        en: bool,
        kind: OverviewCardKind,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        draw_glass_card(rt, brush, pal, x, y, w, h, 14.0);
        match kind {
            OverviewCardKind::Cpu => {
                let cpu_load = sensor_val(tree, "cpu.load.total").unwrap_or(0.0);
                let cpu_mhz = sensor_val(tree, "cpu.clock.avg").unwrap_or(0.0);
                draw_text(rt, brush, &self.fmt_heading, tr(en, "Процессор (CPU)", "Processor (CPU)"), x + 16.0, y + 12.0, w - 110.0, 24.0, pal.primary_text);
                if ov.show_cpu_load {
                    draw_text(rt, brush, &self.fmt_value_right, &format!("{cpu_load:.1}%"), x + w - 96.0, y + 12.0, 80.0, 24.0, pal.accent_secondary);
                }
                let mut cy = y + 38.0;
                if ov.show_cpu_brand {
                    draw_text(rt, brush, &self.fmt_small, &tree.static_info.cpu.brand, x + 16.0, cy, w - 32.0, 18.0, pal.secondary_text);
                    cy += 22.0;
                }
                if ov.show_cpu_load {
                    draw_progress_bar(rt, brush, pal, x + 16.0, cy, w - 32.0, 8.0, (cpu_load / 100.0) as f32, pal.accent_primary);
                    cy += 16.0;
                }
                let mut line_parts = Vec::new();
                if ov.show_cpu_topology {
                    line_parts.push(format!("{}: {}/{}", tr(en, "Ядра/Потоки", "Cores"), tree.static_info.cpu.physical_cores, tree.static_info.cpu.logical_processors));
                }
                if ov.show_cpu_clock {
                    line_parts.push(format!("{:.0} {}", cpu_mhz, tr(en, "МГц", "MHz")));
                }
                if !line_parts.is_empty() {
                    draw_text(rt, brush, &self.fmt_small, &line_parts.join("  ·  "), x + 16.0, cy, w - 32.0, 18.0, pal.primary_text);
                    cy += 20.0;
                }
                if ov.show_cpu_caches {
                    let c = &tree.static_info.cpu.caches;
                    let cache_line = format!("L1 {}KB · L2 {}KB · L3 {:.1}MB", c.l1_data_kb + c.l1_inst_kb, c.l2_kb, c.l3_kb as f64 / 1024.0);
                    draw_text(rt, brush, &self.fmt_small, &cache_line, x + 16.0, cy, w - 32.0, 18.0, pal.secondary_text);
                    cy += 20.0;
                }
                if ov.show_cpu_thread_bars {
                    if let Some(cpu_g) = tree.roots.iter().find(|r| r.id == "cpu") {
                        if let Some(threads_g) = cpu_g.children.iter().find(|c| c.id == "cpu.threads") {
                            let n = threads_g.sensors.len().min(16);
                            let base_y = y + h - 14.0;
                            let max_h = (base_y - cy - 4.0).clamp(24.0, 74.0);
                            if n > 0 && max_h >= 24.0 {
                                let bar_area_w = w - 32.0;
                                let slot_w = bar_area_w / n as f32;
                                for (i, s) in threads_g.sensors.iter().take(n).enumerate() {
                                    let pct = s.value.as_ref().map(|v| (v.current / 100.0) as f32).unwrap_or(0.0).clamp(0.02, 1.0);
                                    let bx = x + 16.0 + i as f32 * slot_w + 2.0;
                                    let bw = (slot_w - 4.0).max(4.0);
                                    let bh = max_h * pct;
                                    draw_pill(rt, brush, bx, base_y - max_h, bw, max_h, 3.0, pal.glass_inner_bottom, ArgbColor::argb(0, 0, 0, 0));
                                    draw_pill(rt, brush, bx, base_y - bh, bw, bh, 3.0, pal.accent_secondary.with_alpha(210), ArgbColor::argb(0, 0, 0, 0));
                                }
                            }
                        }
                    }
                }
            }
            OverviewCardKind::Gpu => {
                if let Some(gpu_g) = tree.roots.iter().find(|r| r.id.starts_with("gpu.")) {
                    let gpu_load = sensor_val(tree, &format!("{}.load", gpu_g.id)).unwrap_or(0.0);
                    let gpu_temp = sensor_val(tree, &format!("{}.temp", gpu_g.id));
                    let vram_used = sensor_val(tree, &format!("{}.vram.used", gpu_g.id)).unwrap_or(0.0);
                    let vram_total_txt = gpu_g.sensors.iter().find(|s| s.id.ends_with(".vram.total")).and_then(|s| s.text_value.as_deref()).unwrap_or("0 MB");
                    let vram_total_mb = vram_total_txt.split_whitespace().next().and_then(|n| n.parse::<f64>().ok()).unwrap_or(1.0).max(1.0);
                    let core_clk = sensor_val(tree, &format!("{}.clock.core", gpu_g.id));
                    let mem_clk = sensor_val(tree, &format!("{}.clock.mem", gpu_g.id));
                    let fan_rpm = sensor_val(tree, &format!("{}.fan.rpm", gpu_g.id));
                    let fan_pct = sensor_val(tree, &format!("{}.fan.pct", gpu_g.id));
                    let power_w = sensor_val(tree, &format!("{}.power", gpu_g.id));

                    draw_text(rt, brush, &self.fmt_heading, tr(en, "Видеокарта (GPU)", "Graphics (GPU)"), x + 16.0, y + 12.0, w - 110.0, 24.0, pal.primary_text);
                    if ov.show_gpu_temp {
                        let temp_str = gpu_temp.map(|t| format!("{t:.0} °C")).unwrap_or_else(|| "N/A".into());
                        draw_text(rt, brush, &self.fmt_value_right, &temp_str, x + w - 106.0, y + 12.0, 90.0, 24.0, pal.accent_secondary);
                    }
                    let mut cy = y + 38.0;
                    if ov.show_gpu_name {
                        draw_text(rt, brush, &self.fmt_small, gpu_g.name(en), x + 16.0, cy, w - 32.0, 18.0, pal.secondary_text);
                        cy += 22.0;
                    }
                    if ov.show_gpu_load {
                        draw_text(rt, brush, &self.fmt_small, &format!("{}: {gpu_load:.1}%", tr(en, "Загрузка ядра", "Core Load")), x + 16.0, cy, w - 32.0, 18.0, pal.primary_text);
                        cy += 20.0;
                        draw_progress_bar(rt, brush, pal, x + 16.0, cy, w - 32.0, 8.0, (gpu_load / 100.0) as f32, pal.accent_primary);
                        cy += 16.0;
                    }
                    if ov.show_gpu_vram {
                        draw_text(rt, brush, &self.fmt_small, &format!("VRAM: {vram_used:.0} / {vram_total_txt}"), x + 16.0, cy, w - 32.0, 18.0, pal.primary_text);
                        cy += 20.0;
                        draw_progress_bar(rt, brush, pal, x + 16.0, cy, w - 32.0, 8.0, (vram_used / vram_total_mb) as f32, pal.accent_secondary);
                        cy += 16.0;
                    }
                    if ov.show_gpu_clocks {
                        let clk_str = format!(
                            "{}: {}  ·  {}: {}",
                            tr(en, "Ядро", "Core"),
                            core_clk.map(|v| format!("{v:.0} MHz")).unwrap_or_else(|| "N/A".into()),
                            tr(en, "Память", "Mem"),
                            mem_clk.map(|v| format!("{v:.0} MHz")).unwrap_or_else(|| "N/A".into()),
                        );
                        draw_text(rt, brush, &self.fmt_small, &clk_str, x + 16.0, cy, w - 32.0, 18.0, pal.secondary_text);
                        cy += 20.0;
                    }
                    if ov.show_gpu_fan_power {
                        let fan_str = match (fan_rpm, fan_pct) {
                            (Some(r), Some(p)) => format!("{r:.0} RPM ({p:.0}%)"),
                            (Some(r), None) => format!("{r:.0} RPM"),
                            (None, Some(p)) => format!("{p:.0}%"),
                            (None, None) => "N/A".into(),
                        };
                        let fp = format!(
                            "{}: {}  ·  {}: {}",
                            tr(en, "Кулер", "Fan"),
                            fan_str,
                            tr(en, "Питание", "Power"),
                            power_w.map(|v| format!("{v:.1} {}", tr(en, "Вт", "W"))).unwrap_or_else(|| "N/A".into()),
                        );
                        draw_text(rt, brush, &self.fmt_small, &fp, x + 16.0, cy, w - 32.0, 18.0, pal.secondary_text);
                    }
                } else {
                    draw_text(rt, brush, &self.fmt_heading, "GPU", x + 16.0, y + 12.0, w - 32.0, 24.0, pal.primary_text);
                    draw_text(rt, brush, &self.fmt_body, tr(en, "Отключено или не обнаружено", "Disabled or not detected"), x + 16.0, y + 48.0, w - 32.0, 24.0, pal.secondary_text);
                }
            }
            OverviewCardKind::Ram => {
                let mem_load = sensor_val(tree, "mem.load").unwrap_or(0.0);
                let mem_used = sensor_val(tree, "mem.used").unwrap_or(0.0);
                let mem_avail = sensor_val(tree, "mem.avail").unwrap_or(0.0);
                draw_text(rt, brush, &self.fmt_heading, tr(en, "Оперативная память (RAM)", "Memory (RAM)"), x + 16.0, y + 12.0, w - 110.0, 24.0, pal.primary_text);
                if ov.show_ram_load {
                    draw_text(rt, brush, &self.fmt_value_right, &format!("{mem_load:.0}%"), x + w - 96.0, y + 12.0, 80.0, 24.0, pal.accent_secondary);
                }
                let mut cy = y + 38.0;
                if ov.show_ram_used_avail {
                    draw_text(
                        rt,
                        brush,
                        &self.fmt_small,
                        &format!("{:.2} / {:.2} GB ({}: {:.2} GB)", mem_used, mem_used + mem_avail, tr(en, "Доступно", "Free"), mem_avail),
                        x + 16.0,
                        cy,
                        w - 32.0,
                        18.0,
                        pal.primary_text,
                    );
                    cy += 22.0;
                }
                if ov.show_ram_load {
                    draw_progress_bar(rt, brush, pal, x + 16.0, cy, w - 32.0, 8.0, (mem_load / 100.0) as f32, pal.accent_primary);
                    cy += 16.0;
                }
                if ov.show_ram_commit_cache {
                    let commit = sensor_val(tree, "mem.commit").unwrap_or(0.0);
                    let cache = sensor_val(tree, "mem.cache").unwrap_or(0.0);
                    draw_text(
                        rt,
                        brush,
                        &self.fmt_small,
                        &format!(
                            "{}: {commit:.2} {}  ·  {}: {cache:.0} {}",
                            tr(en, "Вирт. резерв (Commit)", "Commit"),
                            tr(en, "ГБ", "GB"),
                            tr(en, "Кэш ОС", "OS Cache"),
                            tr(en, "МБ", "MB")
                        ),
                        x + 16.0,
                        cy,
                        w - 32.0,
                        18.0,
                        pal.secondary_text,
                    );
                    cy += 20.0;
                }
                if ov.show_ram_dimms {
                    for dimm in tree.static_info.smbios.memory_modules.iter().filter(|m| m.size_mb > 0).take(4) {
                        if cy + 18.0 > y + h - 8.0 {
                            break;
                        }
                        let spd = if dimm.configured_speed_mts > 0 { dimm.configured_speed_mts } else { dimm.speed_mts };
                        let line = format!("{} · {:.0} GB {} @ {} MT/s ({})", dimm.device_locator, dimm.size_mb as f64 / 1024.0, dimm.memory_type, spd, dimm.manufacturer);
                        draw_text(rt, brush, &self.fmt_small, &line, x + 16.0, cy, w - 32.0, 18.0, pal.secondary_text);
                        cy += 20.0;
                    }
                }
            }
            OverviewCardKind::Storage => {
                draw_text(rt, brush, &self.fmt_heading, tr(en, "Накопители", "Storage Drives"), x + 16.0, y + 12.0, w - 32.0, 24.0, pal.primary_text);
                let mut sy = y + 40.0;
                if let Some(st) = tree.roots.iter().find(|r| r.id == "storage") {
                    for d in st.children.iter().take(3) {
                        if sy + 32.0 > y + h - 6.0 {
                            break;
                        }
                        let mut right_parts = Vec::new();
                        if ov.show_storage_temp {
                            if let Some(t) = d.sensors.iter().find(|s| s.id.ends_with(".temp")).and_then(|s| s.value.as_ref()).map(|v| format!("{:.0}°C", v.current)) {
                                right_parts.push(t);
                            }
                        }
                        if ov.show_storage_health {
                            if let Some(hp) = d.sensors.iter().find(|s| s.id.ends_with(".health")).and_then(|s| s.value.as_ref()).map(|v| format!("{:.0}%", v.current)) {
                                right_parts.push(hp);
                            }
                        }
                        draw_text(rt, brush, &self.fmt_small, d.name(en), x + 16.0, sy, w - 110.0, 18.0, pal.primary_text);
                        if !right_parts.is_empty() {
                            draw_text(rt, brush, &self.fmt_value_right, &right_parts.join(" · "), x + w - 106.0, sy - 2.0, 90.0, 20.0, pal.accent_secondary);
                        }
                        sy += 19.0;

                        let mut sub_parts = Vec::new();
                        if ov.show_storage_rw_speed {
                            let r_mb = d.sensors.iter().find(|s| s.id.ends_with(".read")).and_then(|s| s.value.as_ref()).map(|v| v.current).unwrap_or(0.0);
                            let w_mb = d.sensors.iter().find(|s| s.id.ends_with(".write")).and_then(|s| s.value.as_ref()).map(|v| v.current).unwrap_or(0.0);
                            sub_parts.push(format!("R {r_mb:.2} · W {w_mb:.2} MB/s"));
                        }
                        if ov.show_storage_tbw_hours {
                            if let Some(tbw) = d.sensors.iter().find(|s| s.id.ends_with(".tbw")).and_then(|s| s.value.as_ref()).map(|v| v.current) {
                                sub_parts.push(format!("{tbw:.1} TBW"));
                            }
                            if let Some(poh) = d.sensors.iter().find(|s| s.id.ends_with(".poh")).and_then(|s| s.value.as_ref()).map(|v| v.current) {
                                sub_parts.push(format!("{poh:.0}h"));
                            }
                        }
                        if !sub_parts.is_empty() {
                            draw_text(rt, brush, &self.fmt_small, &sub_parts.join("  ·  "), x + 16.0, sy, w - 32.0, 18.0, pal.secondary_text);
                            sy += 21.0;
                        } else {
                            sy += 6.0;
                        }
                    }
                } else {
                    draw_text(rt, brush, &self.fmt_small, tr(en, "Диски не обнаружены", "No drives detected"), x + 16.0, sy, w - 32.0, 18.0, pal.secondary_text);
                }
            }
            OverviewCardKind::NetAndSys => {
                draw_text(rt, brush, &self.fmt_heading, tr(en, "Сеть и система", "Network & System"), x + 16.0, y + 12.0, w - 32.0, 24.0, pal.primary_text);
                let mut ny = y + 40.0;
                if ov.show_network_card {
                    if let Some(net) = tree.roots.iter().find(|r| r.id == "network") {
                        for nic in net.children.iter().take(2) {
                            draw_text(rt, brush, &self.fmt_small, nic.name(en), x + 16.0, ny, w - 32.0, 18.0, pal.primary_text);
                            ny += 19.0;
                            let mut parts = Vec::new();
                            if ov.show_net_rx_tx {
                                let rx = nic.sensors.iter().find(|s| s.id.ends_with(".rx")).and_then(|s| s.value.as_ref()).map(|v| v.current).unwrap_or(0.0);
                                let tx = nic.sensors.iter().find(|s| s.id.ends_with(".tx")).and_then(|s| s.value.as_ref()).map(|v| v.current).unwrap_or(0.0);
                                parts.push(format!("↓ {rx:.1} KB/s  ↑ {tx:.1} KB/s"));
                            }
                            if ov.show_net_link_speed {
                                if let Some(lnk) = nic.sensors.iter().find(|s| s.id.ends_with(".link")).and_then(|s| s.text_value.as_deref()) {
                                    parts.push(lnk.to_string());
                                }
                            }
                            if !parts.is_empty() {
                                draw_text(rt, brush, &self.fmt_small, &parts.join("  ·  "), x + 16.0, ny, w - 32.0, 18.0, pal.accent_secondary);
                                ny += 22.0;
                            }
                        }
                    }
                }
                if ov.show_board_bios {
                    let b = &tree.static_info.smbios.baseboard;
                    let bios = &tree.static_info.smbios.bios;
                    if !b.product.is_empty() {
                        draw_text(rt, brush, &self.fmt_small, &format!("{}: {} {}", tr(en, "Плата", "Board"), b.manufacturer, b.product), x + 16.0, ny, w - 32.0, 18.0, pal.secondary_text);
                        ny += 19.0;
                    }
                    if !bios.version.is_empty() {
                        draw_text(rt, brush, &self.fmt_small, &format!("BIOS: {} ({})", bios.version, bios.release_date), x + 16.0, ny, w - 32.0, 18.0, pal.secondary_text);
                    }
                }
            }
            OverviewCardKind::Battery => {
                draw_text(rt, brush, &self.fmt_heading, tr(en, "Батарея", "Battery"), x + 16.0, y + 12.0, w - 110.0, 24.0, pal.primary_text);
                if tree.roots.iter().any(|r| r.id == "battery") {
                    let chg = sensor_val(tree, "bat.0.charge").unwrap_or(0.0);
                    draw_text(rt, brush, &self.fmt_value_right, &format!("{chg:.0}%"), x + w - 96.0, y + 12.0, 80.0, 24.0, pal.accent_secondary);
                    draw_progress_bar(rt, brush, pal, x + 16.0, y + 46.0, w - 32.0, 8.0, (chg / 100.0) as f32, pal.accent_primary);
                    let pwr = sensor_val(tree, "bat.0.power").unwrap_or(0.0);
                    let wear = sensor_val(tree, "bat.0.wear");
                    let line = format!(
                        "{}: {:.2} W{}",
                        tr(en, "Мощность", "Power"),
                        pwr,
                        wear.map(|w| format!("  ·  {}: {:.1}%", tr(en, "Износ", "Wear"), w)).unwrap_or_default()
                    );
                    draw_text(rt, brush, &self.fmt_small, &line, x + 16.0, y + 66.0, w - 32.0, 18.0, pal.secondary_text);
                } else {
                    draw_text(
                        rt,
                        brush,
                        &self.fmt_small,
                        tr(en, "Встроенная батарея не обнаружена (настольный ПК или ИБП без HID)", "No built-in battery detected (Desktop PC)"),
                        x + 16.0,
                        y + 48.0,
                        w - 32.0,
                        42.0,
                        pal.secondary_text,
                    );
                }
            }
        }
    }

    fn draw_sensors(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let en = state.is_english;
        let s = ui_strings(en);
        let mut cy = y;

        // Top toolbar strip with All / Starred sub-tabs
        draw_glass_card(rt, brush, pal, x, cy, w, 48.0, 12.0);
        draw_text(rt, brush, &self.fmt_heading, s.nav_sensors, x + 16.0, cy + 11.0, 130.0, 26.0, pal.primary_text);

        let starred_count = state.settings.overview.custom_sensors.len();
        let tab_specs = [
            (false, tr(en, "Все датчики", "All Sensors").to_string()),
            (true, format!("★ {} ({starred_count})", tr(en, "Избранные", "Starred"))),
        ];
        let mut tx = x + 150.0;
        for (is_starred_tab, t_lbl) in tab_specs {
            let active = state.sensors_starred_only == is_starred_tab;
            let tw = 158.0;
            state.hits.push(HitRegion {
                x: tx,
                y: cy + 9.0,
                w: tw,
                h: 30.0,
                action: UiAction::SetSensorsStarredTab(is_starred_tab),
            });
            draw_pill(
                rt,
                brush,
                tx,
                cy + 9.0,
                tw,
                30.0,
                8.0,
                if active { pal.active_tab_bg } else { pal.control_bg },
                if active { pal.active_tab_border } else { pal.control_border },
            );
            draw_text(rt, brush, &self.fmt_center_bold, &t_lbl, tx, cy + 9.0, tw, 30.0, pal.primary_text);
            tx += tw + 10.0;
        }

        let rst_x = x + w - 146.0;
        let hit_idx = state.hits.len();
        state.hits.push(HitRegion {
            x: rst_x,
            y: cy + 9.0,
            w: 132.0,
            h: 30.0,
            action: UiAction::ResetMinMax,
        });
        let hov = state.hovered_hit == Some(hit_idx);
        draw_pill(rt, brush, rst_x, cy + 9.0, 132.0, 30.0, 8.0, if hov { pal.control_hover_bg } else { pal.secondary_btn_bg }, pal.control_border);
        draw_text(rt, brush, &self.fmt_center_bold, s.reset_minmax, rst_x, cy + 9.0, 132.0, 30.0, pal.primary_text);
        cy += 60.0;

        // Table Header
        draw_pill(rt, brush, x, cy, w, 30.0, 8.0, pal.grid_header_bg, pal.glass_inner_border);
        let col_cur_x = x + w - 405.0;
        let col_min_x = x + w - 295.0;
        let col_max_x = x + w - 185.0;
        draw_text(rt, brush, &self.fmt_small, s.col_sensor, x + 14.0, cy + 7.0, 250.0, 18.0, pal.secondary_text);
        draw_text(rt, brush, &self.fmt_value_right, s.col_current, col_cur_x, cy + 3.0, 100.0, 24.0, pal.secondary_text);
        draw_text(rt, brush, &self.fmt_value_right, s.col_min, col_min_x, cy + 3.0, 100.0, 24.0, pal.secondary_text);
        draw_text(rt, brush, &self.fmt_value_right, s.col_max, col_max_x, cy + 3.0, 95.0, 24.0, pal.secondary_text);
        draw_text(rt, brush, &self.fmt_value_right, tr(en, "Сводка", "Overview"), x + w - 82.0, cy + 3.0, 72.0, 24.0, pal.secondary_text);
        cy += 36.0;

        let roots = state.telemetry.tree().roots.clone();
        let mut row_idx = 0usize;
        if state.sensors_starred_only {
            let mut starred_nodes = Vec::new();
            collect_starred_nodes(&roots, state, &mut starred_nodes);
            if starred_nodes.is_empty() {
                draw_glass_card(rt, brush, pal, x, cy, w, 74.0, 12.0);
                draw_text(
                    rt,
                    brush,
                    &self.fmt_body,
                    tr(
                        en,
                        "Нет избранных датчиков. Нажмите «+ ☆» напротив нужных параметров во вкладке «Все датчики».",
                        "No starred sensors yet. Click \"+ ☆\" next to any sensor in \"All Sensors\" to pin it here.",
                    ),
                    x + 18.0,
                    cy + 20.0,
                    w - 36.0,
                    32.0,
                    pal.secondary_text,
                );
                cy += 84.0;
            } else {
                for node in &starred_nodes {
                    cy = self.draw_single_sensor_row(rt, brush, state, pal, node, x, cy, w, 0.0, &mut row_idx);
                }
            }
        } else {
            for root in &roots {
                cy = self.draw_sensor_group_rows(rt, brush, state, pal, root, x, cy, w, 0, &mut row_idx);
            }
        }

        // Selected Sparkline preview at bottom if numeric
        if let Some(node) = state.telemetry.tree().find_sensor(&state.selected_sensor_id).cloned() {
            if node.history.len() >= 2 {
                cy += 8.0;
                draw_glass_card(rt, brush, pal, x, cy, w, 110.0, 12.0);
                draw_text(rt, brush, &self.fmt_heading, node.name(en), x + 16.0, cy + 8.0, w - 32.0, 22.0, pal.primary_text);
                draw_sparkline_d2d(rt, brush, pal, &node, x + 16.0, cy + 36.0, w - 32.0, 62.0);
                cy += 120.0;
            }
        }

        cy - y + 16.0
    }

    fn draw_sensor_group_rows(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        g: &SensorGroup,
        x: f32,
        mut cy: f32,
        w: f32,
        depth: usize,
        row_idx: &mut usize,
    ) -> f32 {
        let indent = (depth as f32) * 16.0;
        let collapsed = state.is_group_collapsed(&g.id);
        let prefix = if collapsed { "▸ " } else { "▾ " };
        let hit_idx = state.hits.len();
        state.hits.push(HitRegion {
            x,
            y: cy,
            w,
            h: 28.0,
            action: UiAction::SelectSensor(format!("__toggle__{}", g.id)),
        });
        let hov = state.hovered_hit == Some(hit_idx);
        draw_pill(
            rt,
            brush,
            x,
            cy,
            w,
            26.0,
            6.0,
            if hov { pal.item_hover } else { pal.glass_inner_top },
            pal.glass_inner_border,
        );
        draw_text(
            rt,
            brush,
            &self.fmt_heading,
            &format!("{prefix}{}", g.name(state.is_english)),
            x + 12.0 + indent,
            cy + 2.0,
            w - 24.0 - indent,
            22.0,
            pal.accent_secondary,
        );
        cy += 28.0;

        if collapsed {
            return cy;
        }

        for s in &g.sensors {
            cy = self.draw_single_sensor_row(rt, brush, state, pal, s, x, cy, w, indent, row_idx);
        }

        for c in &g.children {
            cy = self.draw_sensor_group_rows(rt, brush, state, pal, c, x, cy, w, depth + 1, row_idx);
        }
        cy
    }

    fn draw_single_sensor_row(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        s: &SensorNode,
        x: f32,
        mut cy: f32,
        w: f32,
        indent: f32,
        row_idx: &mut usize,
    ) -> f32 {
        let col_cur_x = x + w - 405.0;
        let col_min_x = x + w - 295.0;
        let col_max_x = x + w - 185.0;
        let pin_x = x + w - 78.0;

        let name_w = if s.text_value.is_some() {
            180.0f32.min(w - 380.0 - indent).max(110.0)
        } else {
            (w - 435.0 - indent).max(120.0)
        };
        let txt_x = (x + 28.0 + indent + name_w).min(col_cur_x - 100.0);
        let txt_w = (pin_x - 12.0 - txt_x).max(240.0);
        let est_lines = if let Some(txt) = &s.text_value {
            let chars = txt.chars().count() as f32;
            let cpl = (txt_w / 6.6).max(20.0);
            (chars / cpl).ceil().max(1.0) as usize
        } else {
            1
        };
        let row_h = if est_lines > 1 {
            8.0 + (est_lines as f32) * 16.0
        } else {
            24.0
        };

        let selected = state.selected_sensor_id == s.id;
        let hit_idx = state.hits.len();
        if s.value.is_some() {
            state.hits.push(HitRegion {
                x,
                y: cy,
                w: w - 86.0,
                h: row_h,
                action: UiAction::SelectSensor(s.id.clone()),
            });
        }
        let is_hov = state.hovered_hit == Some(hit_idx);
        if selected {
            draw_pill(rt, brush, x, cy, w, row_h, 5.0, pal.item_selected, pal.active_tab_border);
        } else if is_hov && s.value.is_some() {
            draw_pill(rt, brush, x, cy, w, row_h, 5.0, pal.item_hover, ArgbColor::argb(0, 0, 0, 0));
        } else if *row_idx % 2 == 1 {
            draw_pill(rt, brush, x, cy, w, row_h, 4.0, pal.grid_alt_row, ArgbColor::argb(0, 0, 0, 0));
        }
        *row_idx += 1;

        draw_text(rt, brush, &self.fmt_body, s.name(state.is_english), x + 22.0 + indent, cy, name_w, row_h, pal.primary_text);
        if let Some(v) = &s.value {
            draw_text(rt, brush, &self.fmt_value_right, &v.format_current(state.is_english), col_cur_x, cy, 100.0, row_h, pal.primary_text);
            draw_text(rt, brush, &self.fmt_value_right, &v.format_min(state.is_english), col_min_x, cy, 100.0, row_h, pal.secondary_text);
            draw_text(rt, brush, &self.fmt_value_right, &v.format_max(state.is_english), col_max_x, cy, 95.0, row_h, pal.secondary_text);
        } else if let Some(txt) = &s.text_value {
            draw_text(rt, brush, &self.fmt_value_right, txt, txt_x, cy, txt_w, row_h, pal.secondary_text);
        }

        let pin_y = cy + (row_h - 20.0) * 0.5;
        let pinned_ov = state.is_overview_custom_sensor(&s.id);
        let pin_hit = state.hits.len();
        state.hits.push(HitRegion {
            x: pin_x,
            y: pin_y,
            w: 70.0,
            h: 20.0,
            action: UiAction::ToggleOverviewCustomSensor(s.id.clone()),
        });
        let pin_hov = state.hovered_hit == Some(pin_hit);
        draw_pill(
            rt,
            brush,
            pin_x,
            pin_y,
            70.0,
            20.0,
            5.0,
            if pinned_ov { pal.active_tab_bg } else if pin_hov { pal.control_hover_bg } else { pal.secondary_btn_bg },
            if pinned_ov { pal.active_tab_border } else { pal.control_border },
        );
        draw_text(
            rt,
            brush,
            &self.fmt_center_bold,
            if pinned_ov { "★" } else { "+ ☆" },
            pin_x,
            pin_y,
            70.0,
            20.0,
            pal.primary_text,
        );
        cy += row_h + 1.0;
        cy
    }

    fn draw_charts(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let en = state.is_english;
        let mut cy = y;
        draw_text(rt, brush, &self.fmt_title, tr(en, "Живые графики", "Live Telemetry Charts"), x + 4.0, cy, w, 30.0, pal.primary_text);
        cy += 38.0;

        let chart_ids = [
            "cpu.load.total",
            "cpu.clock.avg",
            "gpu.0.temp",
            "gpu.0.load",
            "mem.load",
            "drive.0.read",
            "drive.1.read",
            "net.0.rx",
        ];

        let gap = 14.0;
        let card_w = (w - gap) * 0.5;
        let card_h = 155.0;
        let mut col = 0usize;

        for id in chart_ids {
            let Some(node) = state.telemetry.tree().find_sensor(id).cloned() else {
                continue;
            };
            let cx = x + (col as f32) * (card_w + gap);
            draw_glass_card(rt, brush, pal, cx, cy, card_w, card_h, 14.0);
            draw_text(rt, brush, &self.fmt_heading, node.name(en), cx + 14.0, cy + 10.0, card_w - 130.0, 22.0, pal.primary_text);
            if let Some(v) = &node.value {
                draw_text(rt, brush, &self.fmt_value_right, &v.format_current(en), cx + card_w - 115.0, cy + 10.0, 100.0, 22.0, pal.accent_secondary);
            }

            // Pin to tray toggle pill
            let pinned = state.is_pinned_to_tray(id);
            let pin_x = cx + 14.0;
            let pin_y = cy + card_h - 32.0;
            let hit_idx = state.hits.len();
            state.hits.push(HitRegion {
                x: pin_x,
                y: pin_y,
                w: 140.0,
                h: 22.0,
                action: UiAction::ToggleTrayPin(id.to_string()),
            });
            let hov = state.hovered_hit == Some(hit_idx);
            draw_pill(
                rt,
                brush,
                pin_x,
                pin_y,
                140.0,
                22.0,
                6.0,
                if pinned { pal.active_tab_bg } else if hov { pal.control_hover_bg } else { pal.secondary_btn_bg },
                if pinned { pal.active_tab_border } else { pal.control_border },
            );
            let pin_lbl = if pinned {
                tr(en, "✓ В трее", "✓ Pinned to Tray")
            } else {
                tr(en, "+ В трей", "+ Pin to Tray")
            };
            draw_text(rt, brush, &self.fmt_small, pin_lbl, pin_x + 8.0, pin_y + 3.0, 124.0, 16.0, pal.primary_text);

            // Pin to Overview toggle pill
            let pinned_ov = state.is_overview_custom_sensor(id);
            let ov_x = pin_x + 148.0;
            let ov_hit = state.hits.len();
            state.hits.push(HitRegion {
                x: ov_x,
                y: pin_y,
                w: 140.0,
                h: 22.0,
                action: UiAction::ToggleOverviewCustomSensor(id.to_string()),
            });
            let ov_hov = state.hovered_hit == Some(ov_hit);
            draw_pill(
                rt,
                brush,
                ov_x,
                pin_y,
                140.0,
                22.0,
                6.0,
                if pinned_ov { pal.active_tab_bg } else if ov_hov { pal.control_hover_bg } else { pal.secondary_btn_bg },
                if pinned_ov { pal.active_tab_border } else { pal.control_border },
            );
            let ov_lbl = if pinned_ov {
                tr(en, "✓ На сводке", "✓ On Overview")
            } else {
                tr(en, "+ На сводку", "+ To Overview")
            };
            draw_text(rt, brush, &self.fmt_small, ov_lbl, ov_x + 8.0, pin_y + 3.0, 124.0, 16.0, pal.primary_text);

            draw_sparkline_d2d(rt, brush, pal, &node, cx + 14.0, cy + 40.0, card_w - 28.0, 72.0);

            col += 1;
            if col == 2 {
                col = 0;
                cy += card_h + gap;
            }
        }
        if col == 1 {
            cy += card_h + gap;
        }
        cy - y + 16.0
    }

    fn draw_themes(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let en = state.is_english;
        let s = ui_strings(en);
        let mut cy = y;

        // Top controls bar: Title + Dark/Light + Weather toggle
        draw_glass_card(rt, brush, pal, x, cy, w, 58.0, 14.0);
        draw_text(
            rt,
            brush,
            &self.fmt_title,
            tr(en, "Темы и оформление", "Themes & Appearance"),
            x + 16.0,
            cy + 14.0,
            260.0,
            30.0,
            pal.primary_text,
        );

        // Dark/Light button
        let pol_x = x + w - 350.0;
        let hit_pol = state.hits.len();
        state.hits.push(HitRegion {
            x: pol_x,
            y: cy + 13.0,
            w: 120.0,
            h: 32.0,
            action: UiAction::TogglePolarity,
        });
        draw_pill(
            rt,
            brush,
            pol_x,
            cy + 13.0,
            120.0,
            32.0,
            9.0,
            if state.hovered_hit == Some(hit_pol) { pal.control_hover_bg } else { pal.secondary_btn_bg },
            pal.control_border,
        );
        self.draw_icon(
            rt,
            brush,
            if state.settings.is_light_theme { paths::SUN } else { paths::MOON },
            pol_x + 10.0,
            cy + 21.0,
            16.0,
            pal.accent_secondary,
        );
        draw_text(
            rt,
            brush,
            &self.fmt_small,
            if state.settings.is_light_theme { s.theme_polarity_light } else { s.theme_polarity_dark },
            pol_x + 32.0,
            cy + 21.0,
            80.0,
            20.0,
            pal.primary_text,
        );

        // Weather animation checkbox pill
        let wx = x + w - 218.0;
        state.hits.push(HitRegion {
            x: wx,
            y: cy + 13.0,
            w: 204.0,
            h: 32.0,
            action: UiAction::ToggleWeatherAnim,
        });
        let w_on = state.settings.weather_animation_enabled;
        draw_pill(
            rt,
            brush,
            wx,
            cy + 13.0,
            204.0,
            32.0,
            9.0,
            if w_on { pal.active_tab_bg } else { pal.control_bg },
            if w_on { pal.active_tab_border } else { pal.control_border },
        );
        draw_text(
            rt,
            brush,
            &self.fmt_center_bold,
            &format!("{} {}", if w_on { "✓" } else { "○" }, s.weather_anim_label),
            wx + 6.0,
            cy + 13.0,
            192.0,
            32.0,
            pal.primary_text,
        );
        cy += 68.0;

        // Custom Theme Actions + Wallpaper Card
        draw_glass_card(rt, brush, pal, x, cy, w, 106.0, 14.0);
        let btn_specs = [
            (tr(en, "+ Создать тему", "+ Create Theme"), 142.0f32, UiAction::CreateCustomTheme),
            (tr(en, "Импорт JSON", "Import JSON"), 118.0, UiAction::ImportThemeDialog),
            (tr(en, "Экспорт темы", "Export Theme"), 126.0, UiAction::ExportThemeDialog(None)),
            (tr(en, "Картинка фона", "Load Wallpaper"), 142.0, UiAction::PickBackgroundImageDialog),
        ];
        let mut bx = x + 16.0;
        for (lbl, bw, act) in btn_specs {
            let hit_i = state.hits.len();
            state.hits.push(HitRegion {
                x: bx,
                y: cy + 14.0,
                w: bw,
                h: 32.0,
                action: act,
            });
            let hov = state.hovered_hit == Some(hit_i);
            draw_pill(
                rt,
                brush,
                bx,
                cy + 14.0,
                bw,
                32.0,
                9.0,
                if hov { pal.control_hover_bg } else { pal.secondary_btn_bg },
                pal.control_border,
            );
            draw_text(rt, brush, &self.fmt_center_bold, lbl, bx, cy + 14.0, bw, 32.0, pal.primary_text);
            bx += bw + 10.0;
        }

        // Background image status & opacity row
        let (bg_opt, bg_opacity) = {
            let (p, op) = state.resolved_background_image();
            (p.map(str::to_string), op)
        };
        if let Some(bg_path) = bg_opt {
            let file_label = std::path::Path::new(&bg_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&bg_path);
            draw_text(
                rt,
                brush,
                &self.fmt_small,
                &format!("{}: {file_label}", tr(en, "Фон", "Wallpaper")),
                x + 16.0,
                cy + 64.0,
                (w - 360.0).max(160.0),
                20.0,
                pal.accent_secondary,
            );

            let mut ox = x + w - 332.0;
            for pct in [25u8, 50, 75, 100] {
                let active = bg_opacity == pct || (bg_opacity.abs_diff(pct) <= 10 && pct == 50);
                state.hits.push(HitRegion {
                    x: ox,
                    y: cy + 58.0,
                    w: 52.0,
                    h: 28.0,
                    action: UiAction::SetBackgroundOpacity(pct),
                });
                draw_pill(
                    rt,
                    brush,
                    ox,
                    cy + 58.0,
                    52.0,
                    28.0,
                    7.0,
                    if active { pal.active_tab_bg } else { pal.control_bg },
                    if active { pal.active_tab_border } else { pal.control_border },
                );
                draw_text(rt, brush, &self.fmt_small, &format!("{pct}%"), ox + 10.0, cy + 63.0, 38.0, 18.0, pal.primary_text);
                ox += 56.0;
            }
            state.hits.push(HitRegion {
                x: ox + 4.0,
                y: cy + 58.0,
                w: 88.0,
                h: 28.0,
                action: UiAction::ClearBackgroundImage,
            });
            draw_pill(
                rt,
                brush,
                ox + 4.0,
                cy + 58.0,
                88.0,
                28.0,
                7.0,
                pal.secondary_btn_bg,
                ArgbColor::rgb(248, 113, 113).with_alpha(160),
            );
            draw_text(
                rt,
                brush,
                &self.fmt_center_bold,
                tr(en, "Убрать фон", "Clear"),
                ox + 4.0,
                cy + 58.0,
                88.0,
                28.0,
                pal.primary_text,
            );
        } else {
            draw_text(
                rt,
                brush,
                &self.fmt_small,
                tr(
                    en,
                    "Фон не выбран (PNG, JPG, BMP, WebP — оптимально 1920×1080 или 1600×1000, горизонтальное фото)",
                    "No wallpaper selected (PNG, JPG, BMP, WebP — best 1920×1080 or 1600×1000 landscape)",
                ),
                x + 16.0,
                cy + 64.0,
                w - 32.0,
                22.0,
                pal.secondary_text,
            );
        }
        cy += 118.0;

        // Inline Custom Theme Studio Editor
        if let Some(edit_id) = state.theme_editor_id.clone()
            && let Some(ct) = state.settings.custom_themes.iter().find(|c| c.id == edit_id).cloned()
        {
            cy += self.draw_theme_studio(rt, brush, state, pal, &ct, x, cy, w);
        }

        // Custom Themes Section (if any)
        let custom_list = state.settings.custom_themes.clone();
        let cols = if w >= 860.0 { 3 } else { 2 };
        let gap = 14.0;
        let card_w = (w - gap * (cols - 1) as f32) / cols as f32;

        if !custom_list.is_empty() {
            draw_text(
                rt,
                brush,
                &self.fmt_heading,
                tr(en, "Пользовательские темы", "Custom Themes"),
                x + 4.0,
                cy,
                320.0,
                24.0,
                pal.primary_text,
            );
            cy += 30.0;

            let c_card_h = 112.0;
            let mut col = 0usize;
            for ct in &custom_list {
                let cx = x + (col as f32) * (card_w + gap);
                let active = ct.id == state.settings.theme_id;
                let hit_idx = state.hits.len();
                state.hits.push(HitRegion {
                    x: cx,
                    y: cy,
                    w: card_w,
                    h: c_card_h - 34.0,
                    action: UiAction::SelectTheme(ct.id.clone()),
                });
                let hov = state.hovered_hit == Some(hit_idx);
                let preview = ct.preview_colors();
                draw_glass_card(rt, brush, pal, cx, cy, card_w, c_card_h, 14.0);
                if active || hov {
                    draw_pill(
                        rt,
                        brush,
                        cx,
                        cy,
                        card_w,
                        c_card_h,
                        14.0,
                        if active { pal.item_selected.with_alpha(55) } else { pal.item_hover.with_alpha(40) },
                        if active { preview[0] } else { pal.control_hover_border },
                    );
                }

                self.draw_icon(
                    rt,
                    brush,
                    weather_icon_path(ct.parsed_weather()),
                    cx + 14.0,
                    cy + 14.0,
                    22.0,
                    preview[1],
                );
                draw_text(rt, brush, &self.fmt_heading, &ct.name, cx + 44.0, cy + 12.0, card_w - 110.0, 24.0, pal.primary_text);
                for (di, col_dot) in preview.iter().enumerate() {
                    let dx = cx + card_w - 58.0 + (di as f32) * 15.0;
                    unsafe {
                        brush.SetColor(&d2d_color(*col_dot));
                        rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: dx, y: cy + 23.0 }, radiusX: 5.5, radiusY: 5.5 }, brush);
                    }
                }
                draw_text(
                    rt,
                    brush,
                    &self.fmt_small,
                    &format!("{} {}%", tr(en, "Стекло:", "Glass:"), ct.card_opacity),
                    cx + 44.0,
                    cy + 38.0,
                    card_w - 60.0,
                    18.0,
                    pal.secondary_text,
                );

                // Card action pills: Edit / Export / Delete
                let ed_on = state.theme_editor_id.as_deref() == Some(ct.id.as_str());
                let btn_y = cy + c_card_h - 36.0;
                state.hits.push(HitRegion {
                    x: cx + 12.0,
                    y: btn_y,
                    w: 96.0,
                    h: 26.0,
                    action: UiAction::ToggleThemeEditor(ct.id.clone()),
                });
                draw_pill(
                    rt,
                    brush,
                    cx + 12.0,
                    btn_y,
                    96.0,
                    26.0,
                    7.0,
                    if ed_on { pal.active_tab_bg } else { pal.control_bg },
                    if ed_on { pal.active_tab_border } else { pal.control_border },
                );
                draw_text(rt, brush, &self.fmt_small, tr(en, "Настроить", "Customize"), cx + 22.0, btn_y + 4.0, 82.0, 18.0, pal.primary_text);

                state.hits.push(HitRegion {
                    x: cx + 114.0,
                    y: btn_y,
                    w: 72.0,
                    h: 26.0,
                    action: UiAction::ExportThemeDialog(Some(ct.id.clone())),
                });
                draw_pill(rt, brush, cx + 114.0, btn_y, 72.0, 26.0, 7.0, pal.control_bg, pal.control_border);
                draw_text(rt, brush, &self.fmt_small, tr(en, "Экспорт", "Export"), cx + 122.0, btn_y + 4.0, 60.0, 18.0, pal.primary_text);

                state.hits.push(HitRegion {
                    x: cx + card_w - 42.0,
                    y: btn_y,
                    w: 30.0,
                    h: 26.0,
                    action: UiAction::DeleteCustomTheme(ct.id.clone()),
                });
                draw_pill(rt, brush, cx + card_w - 42.0, btn_y, 30.0, 26.0, 7.0, pal.control_bg, ArgbColor::rgb(248, 113, 113).with_alpha(150));
                draw_text(rt, brush, &self.fmt_center_bold, "✕", cx + card_w - 42.0, btn_y, 30.0, 26.0, ArgbColor::rgb(248, 113, 113));

                col += 1;
                if col == cols {
                    col = 0;
                    cy += c_card_h + gap;
                }
            }
            if col > 0 {
                cy += c_card_h + gap;
            }
        }

        draw_text(
            rt,
            brush,
            &self.fmt_heading,
            tr(en, "Встроенные темы (13)", "Built-in Themes (13)"),
            x + 4.0,
            cy,
            320.0,
            24.0,
            pal.primary_text,
        );
        cy += 30.0;

        let card_h = 128.0;
        let mut col = 0usize;

        for theme_def in &THEMES {
            let cx = x + (col as f32) * (card_w + gap);
            let active = theme_def.id == state.settings.theme_id;
            let hit_idx = state.hits.len();
            state.hits.push(HitRegion {
                x: cx,
                y: cy,
                w: card_w,
                h: card_h,
                action: UiAction::SelectTheme(theme_def.id.to_string()),
            });
            let hov = state.hovered_hit == Some(hit_idx);
            draw_glass_card(rt, brush, pal, cx, cy, card_w, card_h, 14.0);
            if active || hov {
                draw_pill(
                    rt,
                    brush,
                    cx,
                    cy,
                    card_w,
                    card_h,
                    14.0,
                    if active { pal.item_selected.with_alpha(55) } else { pal.item_hover.with_alpha(40) },
                    if active { theme_def.preview_colors[0] } else { pal.control_hover_border },
                );
            }

            // Icon + Title + Category
            self.draw_icon(rt, brush, weather_icon_path(theme_def.weather_effect), cx + 14.0, cy + 14.0, 22.0, theme_def.preview_colors[1]);
            draw_text(rt, brush, &self.fmt_heading, theme_def.name(en), cx + 44.0, cy + 12.0, card_w - 110.0, 24.0, pal.primary_text);
            draw_text(rt, brush, &self.fmt_small, theme_def.weather_label(en), cx + 44.0, cy + 36.0, card_w - 60.0, 18.0, pal.accent_secondary);

            // 3 Preview hex dots
            for (di, col_dot) in theme_def.preview_colors.iter().enumerate() {
                let dx = cx + card_w - 58.0 + (di as f32) * 15.0;
                unsafe {
                    brush.SetColor(&d2d_color(*col_dot));
                    rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: dx, y: cy + 23.0 }, radiusX: 5.5, radiusY: 5.5 }, brush);
                }
            }

            draw_text(rt, brush, &self.fmt_small, theme_def.description(en), cx + 14.0, cy + 62.0, card_w - 28.0, 54.0, pal.secondary_text);

            col += 1;
            if col == cols {
                col = 0;
                cy += card_h + gap;
            }
        }
        if col > 0 {
            cy += card_h + gap;
        }
        cy - y + 16.0
    }

    fn draw_theme_studio(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        ct: &hwmon_themes::CustomThemeConfig,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let en = state.is_english;
        let studio_h = 266.0;
        draw_glass_card(rt, brush, pal, x, y, w, studio_h, 14.0);

        draw_text(
            rt,
            brush,
            &self.fmt_heading,
            &format!("{}: {}", tr(en, "Конструктор темы", "Theme Studio"), ct.name),
            x + 16.0,
            y + 12.0,
            w - 310.0,
            24.0,
            pal.primary_text,
        );

        // Name cycle, Export, Close Studio buttons
        state.hits.push(HitRegion {
            x: x + w - 284.0,
            y: y + 10.0,
            w: 112.0,
            h: 28.0,
            action: UiAction::CycleCustomThemeName(ct.id.clone()),
        });
        draw_pill(rt, brush, x + w - 284.0, y + 10.0, 112.0, 28.0, 7.0, pal.secondary_btn_bg, pal.control_border);
        draw_text(rt, brush, &self.fmt_center_bold, tr(en, "Сменить имя", "Rename"), x + w - 284.0, y + 10.0, 112.0, 28.0, pal.primary_text);

        state.hits.push(HitRegion {
            x: x + w - 166.0,
            y: y + 10.0,
            w: 78.0,
            h: 28.0,
            action: UiAction::ExportThemeDialog(Some(ct.id.clone())),
        });
        draw_pill(rt, brush, x + w - 166.0, y + 10.0, 78.0, 28.0, 7.0, pal.secondary_btn_bg, pal.control_border);
        draw_text(rt, brush, &self.fmt_center_bold, tr(en, "Экспорт", "Export"), x + w - 166.0, y + 10.0, 78.0, 28.0, pal.primary_text);

        state.hits.push(HitRegion {
            x: x + w - 82.0,
            y: y + 10.0,
            w: 68.0,
            h: 28.0,
            action: UiAction::ToggleThemeEditor(ct.id.clone()),
        });
        draw_pill(rt, brush, x + w - 82.0, y + 10.0, 68.0, 28.0, 7.0, pal.active_tab_bg, pal.active_tab_border);
        draw_text(rt, brush, &self.fmt_center_bold, tr(en, "Готово", "Done"), x + w - 82.0, y + 10.0, 68.0, 28.0, pal.primary_text);

        // Row 1: Accent Swatches
        draw_text(rt, brush, &self.fmt_small, tr(en, "Акцент:", "Accent:"), x + 16.0, y + 52.0, 90.0, 18.0, pal.secondary_text);
        let accents = [
            "#38BDF8", "#10B981", "#F43F5E", "#A78BFA", "#F59E0B", "#06B6D4",
            "#EF4444", "#84CC16", "#6366F1", "#EC4899", "#14B8A6", "#F8FAFC",
        ];
        for (i, hex) in accents.iter().enumerate() {
            let sx = x + 114.0 + (i as f32) * 34.0;
            if sx + 28.0 <= x + w - 14.0 {
                let col = parse_hex_color(hex).unwrap_or(pal.accent_primary);
                let active = ct.accent_primary.eq_ignore_ascii_case(hex);
                state.hits.push(HitRegion {
                    x: sx,
                    y: y + 48.0,
                    w: 28.0,
                    h: 24.0,
                    action: UiAction::SetCustomThemeAccent(ct.id.clone(), (*hex).to_string()),
                });
                draw_pill(
                    rt,
                    brush,
                    sx,
                    y + 48.0,
                    28.0,
                    24.0,
                    6.0,
                    col,
                    if active { pal.primary_text } else { col.with_alpha(180) },
                );
            }
        }

        // Row 2: Background Swatches
        draw_text(rt, brush, &self.fmt_small, tr(en, "Фон темы:", "Theme BG:"), x + 16.0, y + 86.0, 90.0, 18.0, pal.secondary_text);
        let bgs = [
            ("#0B1120", tr(en, "Полночь", "Midnight")),
            ("#050608", tr(en, "Обсидиан", "Obsidian")),
            ("#130924", tr(en, "Неон", "Violet")),
            ("#061A14", tr(en, "Лес", "Forest")),
            ("#041C24", tr(en, "Океан", "Teal")),
            ("#1C0A10", tr(en, "Бордо", "Wine")),
            ("#EEF4FB", tr(en, "Лёд", "Light")),
            ("#F5F2EB", tr(en, "Бумага", "Paper")),
        ];
        for (i, (hex, lbl)) in bgs.iter().enumerate() {
            let sx = x + 114.0 + (i as f32) * 74.0;
            if sx + 68.0 <= x + w - 14.0 {
                let col = parse_hex_color(hex).unwrap_or(pal.window_bg_top);
                let active = ct.background_color.eq_ignore_ascii_case(hex);
                let luma = 0.299 * col.r as f32 + 0.587 * col.g as f32 + 0.114 * col.b as f32;
                let txt_col = if luma > 140.0 { ArgbColor::rgb(15, 23, 42) } else { ArgbColor::rgb(241, 245, 249) };
                state.hits.push(HitRegion {
                    x: sx,
                    y: y + 82.0,
                    w: 68.0,
                    h: 24.0,
                    action: UiAction::SetCustomThemeBg(ct.id.clone(), (*hex).to_string()),
                });
                draw_pill(
                    rt,
                    brush,
                    sx,
                    y + 82.0,
                    68.0,
                    24.0,
                    6.0,
                    col,
                    if active { pal.accent_primary } else { pal.control_border },
                );
                draw_text(rt, brush, &self.fmt_small, lbl, sx + 6.0, y + 85.0, 56.0, 18.0, txt_col);
            }
        }

        // Row 3: Glass Card Opacity
        draw_text(rt, brush, &self.fmt_small, tr(en, "Стекло:", "Glass:"), x + 16.0, y + 120.0, 90.0, 18.0, pal.secondary_text);
        for (i, op) in [40u8, 60, 75, 90].iter().enumerate() {
            let ox = x + 114.0 + (i as f32) * 72.0;
            let active = ct.card_opacity.abs_diff(*op) <= 5;
            state.hits.push(HitRegion {
                x: ox,
                y: y + 116.0,
                w: 64.0,
                h: 26.0,
                action: UiAction::SetCustomThemeOpacity(ct.id.clone(), *op),
            });
            draw_pill(
                rt,
                brush,
                ox,
                y + 116.0,
                64.0,
                26.0,
                7.0,
                if active { pal.active_tab_bg } else { pal.control_bg },
                if active { pal.active_tab_border } else { pal.control_border },
            );
            draw_text(rt, brush, &self.fmt_small, &format!("{op}%"), ox + 16.0, y + 120.0, 44.0, 18.0, pal.primary_text);
        }

        // Row 4: Weather Effects
        draw_text(rt, brush, &self.fmt_small, tr(en, "Погода:", "Effect:"), x + 16.0, y + 158.0, 90.0, 18.0, pal.secondary_text);
        let cur_w = ct.parsed_weather();
        for (i, def) in THEMES.iter().enumerate() {
            let col_idx = i % 6;
            let row_idx = i / 6;
            let wx = x + 114.0 + (col_idx as f32) * 102.0;
            let wy = y + 154.0 + (row_idx as f32) * 32.0;
            if wx + 96.0 <= x + w - 12.0 {
                let active = cur_w == def.weather_effect;
                state.hits.push(HitRegion {
                    x: wx,
                    y: wy,
                    w: 96.0,
                    h: 26.0,
                    action: UiAction::SetCustomThemeWeather(ct.id.clone(), def.weather_effect),
                });
                draw_pill(
                    rt,
                    brush,
                    wx,
                    wy,
                    96.0,
                    26.0,
                    7.0,
                    if active { pal.active_tab_bg } else { pal.control_bg },
                    if active { pal.active_tab_border } else { pal.control_border },
                );
                self.draw_icon(rt, brush, weather_icon_path(def.weather_effect), wx + 6.0, wy + 5.0, 15.0, pal.accent_secondary);
                draw_text(rt, brush, &self.fmt_small, def.name(en), wx + 24.0, wy + 4.0, 68.0, 18.0, pal.primary_text);
            }
        }

        studio_h + 14.0
    }

    fn draw_settings(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let en = state.is_english;
        let s = ui_strings(en);
        let mut cy = y;

        // UI Mode Card
        draw_glass_card(rt, brush, pal, x, cy, w, 84.0, 14.0);
        draw_text(rt, brush, &self.fmt_heading, s.ui_mode_label, x + 16.0, cy + 12.0, 260.0, 24.0, pal.primary_text);
        draw_text(rt, brush, &self.fmt_small, tr(en, "Переключение между Direct2D и экономичным Win32 GDI/ListView", "Switch between Direct2D and ultra-low RAM Win32 GDI/ListView"), x + 16.0, cy + 40.0, w - 340.0, 26.0, pal.secondary_text);

        for (i, (mode, label)) in [
            (UiMode::LiquidGlass, s.ui_mode_liquid_glass),
            (UiMode::Minimal, s.ui_mode_minimal),
        ]
        .iter()
        .enumerate()
        {
            let bx = x + w - 296.0 + (i as f32) * 144.0;
            let active = state.settings.ui_mode == *mode;
            let _hit = state.hits.len();
            state.hits.push(HitRegion {
                x: bx,
                y: cy + 24.0,
                w: 136.0,
                h: 34.0,
                action: UiAction::SetUiMode(*mode),
            });
            draw_pill(rt, brush, bx, cy + 24.0, 136.0, 34.0, 9.0, if active { pal.active_tab_bg } else { pal.secondary_btn_bg }, if active { pal.active_tab_border } else { pal.control_border });
            draw_text(rt, brush, &self.fmt_center_bold, label, bx, cy + 24.0, 136.0, 34.0, pal.primary_text);
        }
        cy += 98.0;

        // Polling & Language & Tray Close & Windows Startup
        draw_glass_card(rt, brush, pal, x, cy, w, 176.0, 14.0);
        draw_text(rt, brush, &self.fmt_heading, s.poll_interval_label, x + 16.0, cy + 14.0, 220.0, 24.0, pal.primary_text);
        for (i, ms) in [500u64, 1000, 2000].iter().enumerate() {
            let bx = x + w - 280.0 + (i as f32) * 88.0;
            let active = state.settings.poll_interval_ms == *ms;
            state.hits.push(HitRegion {
                x: bx,
                y: cy + 12.0,
                w: 80.0,
                h: 28.0,
                action: UiAction::SetPollInterval(*ms),
            });
            draw_pill(rt, brush, bx, cy + 12.0, 80.0, 28.0, 8.0, if active { pal.active_tab_bg } else { pal.secondary_btn_bg }, if active { pal.active_tab_border } else { pal.control_border });
            draw_text(rt, brush, &self.fmt_center_bold, &format!("{ms} ms"), bx, cy + 12.0, 80.0, 28.0, pal.primary_text);
        }

        draw_text(rt, brush, &self.fmt_heading, s.language_label, x + 16.0, cy + 54.0, 220.0, 24.0, pal.primary_text);
        for (i, (pref, label)) in [
            (LanguagePreference::Auto, "Auto"),
            (LanguagePreference::Ru, "RU"),
            (LanguagePreference::En, "EN"),
        ]
        .iter()
        .enumerate()
        {
            let bx = x + w - 280.0 + (i as f32) * 88.0;
            let active = state.settings.language == *pref;
            state.hits.push(HitRegion {
                x: bx,
                y: cy + 52.0,
                w: 80.0,
                h: 28.0,
                action: UiAction::SetLanguage(*pref),
            });
            draw_pill(rt, brush, bx, cy + 52.0, 80.0, 28.0, 8.0, if active { pal.active_tab_bg } else { pal.secondary_btn_bg }, if active { pal.active_tab_border } else { pal.control_border });
            draw_text(rt, brush, &self.fmt_center_bold, label, bx, cy + 52.0, 80.0, 28.0, pal.primary_text);
        }

        draw_text(rt, brush, &self.fmt_heading, s.tray_minimize_label, x + 16.0, cy + 94.0, 320.0, 24.0, pal.primary_text);
        let min_bx = x + w - 116.0;
        let min_on = state.settings.minimize_to_tray;
        state.hits.push(HitRegion {
            x: min_bx,
            y: cy + 92.0,
            w: 100.0,
            h: 28.0,
            action: UiAction::ToggleMinimizeToTray,
        });
        draw_pill(rt, brush, min_bx, cy + 92.0, 100.0, 28.0, 8.0, if min_on { pal.active_tab_bg } else { pal.secondary_btn_bg }, if min_on { pal.active_tab_border } else { pal.control_border });
        draw_text(rt, brush, &self.fmt_center_bold, if min_on { "ON" } else { "OFF" }, min_bx, cy + 92.0, 100.0, 28.0, pal.primary_text);

        draw_text(
            rt,
            brush,
            &self.fmt_heading,
            tr(en, "Запускать вместе с Windows", "Launch at Windows Startup"),
            x + 16.0,
            cy + 134.0,
            340.0,
            24.0,
            pal.primary_text,
        );
        let st_on = state.startup_enabled;
        state.hits.push(HitRegion {
            x: min_bx,
            y: cy + 132.0,
            w: 100.0,
            h: 28.0,
            action: UiAction::ToggleStartup,
        });
        draw_pill(rt, brush, min_bx, cy + 132.0, 100.0, 28.0, 8.0, if st_on { pal.active_tab_bg } else { pal.secondary_btn_bg }, if st_on { pal.active_tab_border } else { pal.control_border });
        draw_text(rt, brush, &self.fmt_center_bold, if st_on { "ON" } else { "OFF" }, min_bx, cy + 132.0, 100.0, 28.0, pal.primary_text);
        cy += 190.0;

        // Subsystems Card
        draw_glass_card(rt, brush, pal, x, cy, w, 92.0, 14.0);
        draw_text(rt, brush, &self.fmt_heading, tr(en, "Активные подсистемы опроса", "Active Telemetry Subsystems"), x + 16.0, cy + 12.0, 320.0, 22.0, pal.primary_text);
        let subs = [
            ("cpu", "CPU", state.settings.subsystems.cpu),
            ("memory", "RAM", state.settings.subsystems.memory),
            ("gpu", "GPU", state.settings.subsystems.gpu),
            ("storage", tr(en, "Диски", "Disks"), state.settings.subsystems.storage),
            ("network", tr(en, "Сеть", "Net"), state.settings.subsystems.network),
            ("battery", tr(en, "Батарея", "Battery"), state.settings.subsystems.battery),
        ];
        for (i, (key, lbl, on)) in subs.iter().enumerate() {
            let bx = x + 16.0 + (i as f32) * 102.0;
            if bx + 94.0 <= x + w {
                state.hits.push(HitRegion {
                    x: bx,
                    y: cy + 44.0,
                    w: 94.0,
                    h: 32.0,
                    action: UiAction::ToggleSubsystem(key),
                });
                draw_pill(rt, brush, bx, cy + 44.0, 94.0, 32.0, 8.0, if *on { pal.active_tab_bg } else { pal.control_bg }, if *on { pal.active_tab_border } else { pal.control_border });
                draw_text(rt, brush, &self.fmt_center_bold, lbl, bx, cy + 44.0, 94.0, 32.0, pal.primary_text);
            }
        }
        cy += 106.0;

        // Tray Live Metrics Pin Card
        draw_glass_card(rt, brush, pal, x, cy, w, 146.0, 14.0);
        draw_text(rt, brush, &self.fmt_heading, s.tray_pins_title, x + 16.0, cy + 12.0, 380.0, 22.0, pal.primary_text);
        let candidates = [
            ("cpu.load.total", "CPU %"),
            ("gpu.0.temp", "GPU °C"),
            ("gpu.0.load", "GPU %"),
            ("mem.load", "RAM %"),
            ("drive.1.temp", "NVMe °C"),
            ("periph.mouse.battery", tr(en, "Мышь %", "Mouse %")),
            ("periph.keyboard.battery", tr(en, "Клава %", "Keybd %")),
            ("periph.headset.battery", tr(en, "Наушники %", "Headset %")),
        ];
        for (i, (sid, lbl)) in candidates.iter().enumerate() {
            let col = i % 5;
            let row = i / 5;
            let bx = x + 16.0 + (col as f32) * 116.0;
            let by = cy + 44.0 + (row as f32) * 44.0;
            if bx + 108.0 <= x + w {
                let pinned = state.is_pinned_to_tray(sid);
                state.hits.push(HitRegion {
                    x: bx,
                    y: by,
                    w: 108.0,
                    h: 34.0,
                    action: UiAction::ToggleTrayPin((*sid).to_string()),
                });
                draw_pill(rt, brush, bx, by, 108.0, 34.0, 8.0, if pinned { pal.active_tab_bg } else { pal.secondary_btn_bg }, if pinned { pal.active_tab_border } else { pal.control_border });
                draw_text(rt, brush, &self.fmt_center_bold, lbl, bx, by, 108.0, 34.0, pal.primary_text);
            }
        }
        cy += 160.0;
        cy - y + 16.0
    }

    fn draw_peripherals(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        state: &mut AppState,
        pal: &ThemeSurfacePalette,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let en = state.is_english;
        let devs = state.telemetry.peripherals().to_vec();
        let mut cy = y;

        // Top Header Card
        draw_glass_card(rt, brush, pal, x, cy, w, 74.0, 14.0);
        draw_text(
            rt,
            brush,
            &self.fmt_heading,
            tr(
                en,
                "Периферия и беспроводные устройства",
                "Peripherals & Wireless Power",
            ),
            x + 16.0,
            cy + 12.0,
            w - 160.0,
            24.0,
            pal.primary_text,
        );
        draw_text(
            rt,
            brush,
            &self.fmt_small,
            tr(
                en,
                "Автоопределение устройств, выбор канала (Кабель / Bluetooth / 2.4 ГГц), возможности и вывод заряда в трей",
                "Auto-detection, transport mode override (Cable / Bluetooth / 2.4 GHz), device capabilities, and Windows tray badges",
            ),
            x + 16.0,
            cy + 39.0,
            w - 160.0,
            24.0,
            pal.secondary_text,
        );

        let ref_bx = x + w - 128.0;
        let ref_idx = state.hits.len();
        state.hits.push(HitRegion {
            x: ref_bx,
            y: cy + 20.0,
            w: 112.0,
            h: 34.0,
            action: UiAction::RefreshPeripherals,
        });
        let ref_hov = state.hovered_hit == Some(ref_idx);
        draw_pill(
            rt,
            brush,
            ref_bx,
            cy + 20.0,
            112.0,
            34.0,
            9.0,
            if ref_hov { pal.control_hover_bg } else { pal.secondary_btn_bg },
            pal.control_border,
        );
        draw_text(
            rt,
            brush,
            &self.fmt_center_bold,
            tr(en, "Сканировать", "Refresh"),
            ref_bx,
            cy + 20.0,
            112.0,
            34.0,
            pal.primary_text,
        );
        cy += 88.0;

        if devs.is_empty() {
            draw_glass_card(rt, brush, pal, x, cy, w, 90.0, 14.0);
            draw_text(
                rt,
                brush,
                &self.fmt_body,
                tr(
                    en,
                    "Подключённые периферийные устройства не найдены. Нажмите «Сканировать».",
                    "No supported peripherals detected. Click Refresh.",
                ),
                x + 18.0,
                cy + 28.0,
                w - 36.0,
                30.0,
                pal.secondary_text,
            );
            return cy + 106.0 - y;
        }

        for dev in &devs {
            let cap_row_h = 34.0f32;
            let caps_h = (dev.capabilities.len() as f32) * cap_row_h;
            let card_h = 148.0 + caps_h + 12.0;

            draw_glass_card(rt, brush, pal, x, cy, w, card_h, 14.0);

            // Device Icon Pill
            let dev_icon = match dev.kind {
                PeripheralKind::Mouse => paths::MOUSE,
                PeripheralKind::Keyboard => paths::KEYBOARD,
                PeripheralKind::Headset => paths::HEADPHONES,
                PeripheralKind::Microphone => paths::MICROPHONE,
                PeripheralKind::RgbController => paths::SPARKLES,
                PeripheralKind::Other => paths::PERIPHERALS,
            };
            draw_pill(
                rt,
                brush,
                x + 16.0,
                cy + 14.0,
                38.0,
                38.0,
                10.0,
                pal.control_bg,
                pal.control_border,
            );
            self.draw_icon(
                rt,
                brush,
                dev_icon,
                x + 24.0,
                cy + 22.0,
                22.0,
                pal.accent_primary,
            );

            // Right side: Battery Badge + Pin to Tray + Pin to Overview (laid out first so title width fits cleanly)
            let mut right_x = x + w - 16.0;

            if dev.supports_tray_battery {
                let ov_pinned = state.is_overview_custom_sensor(&dev.tray_sensor_id);
                right_x -= 96.0;
                state.hits.push(HitRegion {
                    x: right_x,
                    y: cy + 16.0,
                    w: 96.0,
                    h: 32.0,
                    action: UiAction::ToggleOverviewCustomSensor(dev.tray_sensor_id.clone()),
                });
                draw_pill(
                    rt,
                    brush,
                    right_x,
                    cy + 16.0,
                    96.0,
                    32.0,
                    8.0,
                    if ov_pinned { pal.active_tab_bg } else { pal.secondary_btn_bg },
                    if ov_pinned { pal.active_tab_border } else { pal.control_border },
                );
                draw_text(
                    rt,
                    brush,
                    &self.fmt_center_bold,
                    if ov_pinned {
                        tr(en, "✓ Сводка", "✓ Overview")
                    } else {
                        tr(en, "+ Сводка", "+ Overview")
                    },
                    right_x,
                    cy + 16.0,
                    96.0,
                    32.0,
                    pal.primary_text,
                );
                right_x -= 8.0;

                let tray_pinned = state.is_pinned_to_tray(&dev.tray_sensor_id);
                right_x -= 94.0;
                state.hits.push(HitRegion {
                    x: right_x,
                    y: cy + 16.0,
                    w: 94.0,
                    h: 32.0,
                    action: UiAction::ToggleTrayPin(dev.tray_sensor_id.clone()),
                });
                draw_pill(
                    rt,
                    brush,
                    right_x,
                    cy + 16.0,
                    94.0,
                    32.0,
                    8.0,
                    if tray_pinned { pal.active_tab_bg } else { pal.secondary_btn_bg },
                    if tray_pinned { pal.active_tab_border } else { pal.control_border },
                );
                draw_text(
                    rt,
                    brush,
                    &self.fmt_center_bold,
                    if tray_pinned {
                        tr(en, "✓ В трее", "✓ In Tray")
                    } else {
                        tr(en, "+ В трей", "+ To Tray")
                    },
                    right_x,
                    cy + 16.0,
                    94.0,
                    32.0,
                    pal.primary_text,
                );
                right_x -= 10.0;
            }

            if let Some(bat) = &dev.battery {
                let (bat_text, bat_color) = match (bat.percent, bat.charging, bat.standby) {
                    (Some(p), true, _) => (
                        format!("{p}% ⚡"),
                        ArgbColor::rgb(56, 189, 248),
                    ),
                    (Some(p), false, _) => {
                        let col = if p <= 15 {
                            ArgbColor::rgb(248, 113, 113)
                        } else if p <= 35 {
                            ArgbColor::rgb(251, 191, 36)
                        } else {
                            ArgbColor::rgb(74, 222, 128)
                        };
                        (format!("{p}%"), col)
                    }
                    (None, _, true) => (
                        tr(en, "Сон", "Standby").to_string(),
                        pal.secondary_text,
                    ),
                    (None, _, false) => (
                        tr(en, "Нет %", "N/A").to_string(),
                        pal.disabled_text,
                    ),
                };
                let badge_w = 88.0;
                right_x -= badge_w;
                draw_pill(
                    rt,
                    brush,
                    right_x,
                    cy + 16.0,
                    badge_w,
                    32.0,
                    8.0,
                    pal.control_bg,
                    bat_color.with_alpha(180),
                );
                draw_text(
                    rt,
                    brush,
                    &self.fmt_center_bold,
                    &bat_text,
                    right_x,
                    cy + 16.0,
                    badge_w,
                    32.0,
                    bat_color,
                );
                right_x -= 10.0;
            }

            // Title & Vendor / Auto badge
            let title_w = (right_x - (x + 64.0)).max(140.0);
            draw_text(
                rt,
                brush,
                &self.fmt_heading,
                &dev.name,
                x + 64.0,
                cy + 12.0,
                title_w,
                24.0,
                pal.primary_text,
            );
            let mode_tag = if dev.transport_pref == TransportPreference::Auto {
                tr(en, "авто", "auto")
            } else {
                tr(en, "вручную", "manual")
            };
            let sub = format!(
                "{} · {:04X}:{:04X} · {} ({})",
                dev.kind.label(en),
                dev.vid,
                dev.pid,
                dev.effective_transport.label(en),
                mode_tag
            );
            draw_text(
                rt,
                brush,
                &self.fmt_small,
                &sub,
                x + 64.0,
                cy + 36.0,
                title_w,
                20.0,
                pal.secondary_text,
            );

            // Transport selector row
            let mode_y = cy + 62.0;
            draw_text(
                rt,
                brush,
                &self.fmt_small,
                tr(en, "Канал связи:", "Connection:"),
                x + 16.0,
                mode_y + 7.0,
                110.0,
                20.0,
                pal.secondary_text,
            );

            let modes = [
                (PeripheralTransportOverride::Auto, TransportPreference::Auto, paths::CRYSTAL),
                (PeripheralTransportOverride::Cable, TransportPreference::Cable, paths::USB_CABLE),
                (PeripheralTransportOverride::Bluetooth, TransportPreference::Bluetooth, paths::BLUETOOTH),
                (PeripheralTransportOverride::Radio24Ghz, TransportPreference::Radio24Ghz, paths::RADIO_WAVE),
            ];
            for (idx, (ov, core_pref, m_icon)) in modes.iter().enumerate() {
                let bx = x + 128.0 + (idx as f32) * 116.0;
                if bx + 108.0 <= x + w - 16.0 {
                    let active = match (dev.transport_pref, *ov) {
                        (TransportPreference::Auto, PeripheralTransportOverride::Auto) => true,
                        (TransportPreference::Cable, PeripheralTransportOverride::Cable) => true,
                        (TransportPreference::Bluetooth, PeripheralTransportOverride::Bluetooth) => true,
                        (TransportPreference::Radio24Ghz, PeripheralTransportOverride::Radio24Ghz) => true,
                        _ => false,
                    };
                    state.hits.push(HitRegion {
                        x: bx,
                        y: mode_y,
                        w: 108.0,
                        h: 30.0,
                        action: UiAction::SetPeripheralTransport(dev.id.clone(), *ov),
                    });
                    draw_pill(
                        rt,
                        brush,
                        bx,
                        mode_y,
                        108.0,
                        30.0,
                        8.0,
                        if active { pal.active_tab_bg } else { pal.secondary_btn_bg },
                        if active { pal.active_tab_border } else { pal.control_border },
                    );
                    self.draw_icon(
                        rt,
                        brush,
                        m_icon,
                        bx + 8.0,
                        mode_y + 7.0,
                        15.0,
                        if active { pal.accent_primary } else { pal.secondary_text },
                    );
                    draw_text(
                        rt,
                        brush,
                        &self.fmt_small,
                        core_pref.label(en),
                        bx + 28.0,
                        mode_y + 7.0,
                        76.0,
                        18.0,
                        pal.primary_text,
                    );
                }
            }

            // Transport switch explanation hint
            draw_text(
                rt,
                brush,
                &self.fmt_small,
                tr(
                    en,
                    "Подсказка: если 2.4 ГГц донгл определяется как кабель, переключите режим вручную — это обновит список возможностей, опрос HID и подпись в трее.",
                    "Tip: if a 2.4 GHz dongle is detected as Cable, switch manually to update device capabilities, HID battery polling, and tray hints.",
                ),
                x + 16.0,
                mode_y + 34.0,
                w - 32.0,
                22.0,
                pal.disabled_text,
            );

            // Divider + Capabilities list
            let mut cap_y = cy + 128.0;
            draw_text(
                rt,
                brush,
                &self.fmt_small,
                tr(en, "Возможности:", "Capabilities:"),
                x + 16.0,
                cap_y,
                160.0,
                18.0,
                pal.secondary_text,
            );
            cap_y += 18.0;

            for cap in &dev.capabilities {
                let dot_col = match cap.support {
                    CapabilitySupport::Supported => ArgbColor::rgb(74, 222, 128),
                    CapabilitySupport::Conditional => ArgbColor::rgb(251, 191, 36),
                    CapabilitySupport::Unsupported => ArgbColor::rgb(248, 113, 113),
                };
                draw_pill(
                    rt,
                    brush,
                    x + 20.0,
                    cap_y + 5.0,
                    8.0,
                    8.0,
                    4.0,
                    dot_col,
                    dot_col,
                );
                draw_text(
                    rt,
                    brush,
                    &self.fmt_small,
                    cap.label(en),
                    x + 36.0,
                    cap_y,
                    260.0,
                    18.0,
                    pal.primary_text,
                );
                draw_text(
                    rt,
                    brush,
                    &self.fmt_small,
                    cap.detail(en),
                    x + 300.0,
                    cap_y,
                    w - 318.0,
                    28.0,
                    pal.secondary_text,
                );
                cap_y += cap_row_h;
            }

            cy += card_h + 12.0;
        }

        cy - y + 16.0
    }

    fn draw_icon(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        path_key: &'static str,
        x: f32,
        y: f32,
        size: f32,
        color: ArgbColor,
    ) {
        let Some(geom) = self.icon_cache.get(path_key) else {
            return;
        };
        let scale = size / 24.0;
        let xf = Matrix3x2 {
            m11: scale,
            m12: 0.0,
            m21: 0.0,
            m22: scale,
            m31: x,
            m32: y,
        };
        unsafe {
            brush.SetColor(&d2d_color(color));
            rt.SetTransform(&xf);
            rt.DrawGeometry(geom, brush, 1.85 / scale.max(0.5), None);
            rt.SetTransform(&Matrix3x2::identity());
        }
    }
}

fn collect_starred_nodes(groups: &[SensorGroup], state: &AppState, out: &mut Vec<SensorNode>) {
    for g in groups {
        for s in &g.sensors {
            if state.is_overview_custom_sensor(&s.id) {
                out.push(s.clone());
            }
        }
        collect_starred_nodes(&g.children, state, out);
    }
}

fn d2d_color(c: ArgbColor) -> D2D1_COLOR_F {
    let (r, g, b, a) = c.to_d2d_rgba();
    D2D1_COLOR_F { r, g, b, a }
}

fn compute_cover_crop(img_w: u32, img_h: u32, dst_w: f32, dst_h: f32) -> D2D_RECT_F {
    let iw = img_w.max(1) as f32;
    let ih = img_h.max(1) as f32;
    let img_aspect = iw / ih;
    let dst_aspect = dst_w.max(1.0) / dst_h.max(1.0);
    if img_aspect > dst_aspect {
        let crop_w = ih * dst_aspect;
        let left = (iw - crop_w) * 0.5;
        D2D_RECT_F {
            left,
            top: 0.0,
            right: left + crop_w,
            bottom: ih,
        }
    } else {
        let crop_h = iw / dst_aspect;
        let top = (ih - crop_h) * 0.5;
        D2D_RECT_F {
            left: 0.0,
            top,
            right: iw,
            bottom: top + crop_h,
        }
    }
}

fn load_wic_d2d_bitmap(rt: &ID2D1HwndRenderTarget, path: &str) -> Option<ID2D1Bitmap> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut orig_w = 0u32;
        let mut orig_h = 0u32;
        frame.GetSize(&mut orig_w, &mut orig_h).ok()?;
        if orig_w == 0 || orig_h == 0 {
            return None;
        }

        // Cap decoded wallpaper dimensions to <= 1920x1080 to keep RAM/VRAM lightweight
        let max_w = 1920u32;
        let max_h = 1080u32;
        let (target_w, target_h, source): (u32, u32, IWICBitmapSource) =
            if orig_w > max_w || orig_h > max_h {
                let scale = (max_w as f32 / orig_w as f32).min(max_h as f32 / orig_h as f32);
                let tw = ((orig_w as f32 * scale).round() as u32).max(1);
                let th = ((orig_h as f32 * scale).round() as u32).max(1);
                let scaler = factory.CreateBitmapScaler().ok()?;
                scaler
                    .Initialize(&frame, tw, th, WICBitmapInterpolationModeFant)
                    .ok()?;
                (tw, th, scaler.into())
            } else {
                (orig_w, orig_h, frame.into())
            };

        let converted =
            WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &source).ok()?;
        let stride = target_w * 4;
        let buf_len = (stride * target_h) as usize;
        let mut pixels = vec![0u8; buf_len];
        converted.CopyPixels(std::ptr::null(), stride, &mut pixels).ok()?;

        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: target_w,
                height: target_h,
            },
            Some(pixels.as_ptr() as *const _),
            stride,
            &props,
        )
        .ok()
    }
}

fn create_orb_layer_bitmap(rt: &ID2D1HwndRenderTarget) -> windows::core::Result<ID2D1Bitmap> {
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: ORB_TEX_W as u32,
                height: ORB_TEX_H as u32,
            },
            None,
            (ORB_TEX_W * 4) as u32,
            &props,
        )
    }
}

fn render_orbs_to_bitmap(
    bmp: &ID2D1Bitmap,
    pixels: &mut [u8],
    bg: ArgbColor,
    orbs: &[hwmon_themes::AmbientOrbState; 4],
    win_w: f32,
    win_h: f32,
) {
    let bg_r = bg.r as f32;
    let bg_g = bg.g as f32;
    let bg_b = bg.b as f32;

    // Precompute orb centers and inverse squared radii in normalized [0..ORB_TEX_W, 0..ORB_TEX_H] space
    let sx = ORB_TEX_W as f32 / win_w.max(1.0);
    let sy = ORB_TEX_H as f32 / win_h.max(1.0);
    struct OrbPre {
        cx: f32,
        cy: f32,
        inv_rx2: f32,
        inv_ry2: f32,
        r: f32,
        g: f32,
        b: f32,
        op: f32,
    }
    let pre = orbs.map(|o| {
        let rx = (o.width * 0.5 * sx).max(1.0);
        let ry = (o.height * 0.5 * sy).max(1.0);
        OrbPre {
            cx: (o.x + o.width * 0.5) * sx,
            cy: (o.y + o.height * 0.5) * sy,
            inv_rx2: 1.0 / (rx * rx),
            inv_ry2: 1.0 / (ry * ry),
            r: o.color.r as f32,
            g: o.color.g as f32,
            b: o.color.b as f32,
            op: o.opacity,
        }
    });

    for py in 0..ORB_TEX_H {
        let fy = py as f32 + 0.5;
        let row_off = py * ORB_TEX_W * 4;
        for px in 0..ORB_TEX_W {
            let fx = px as f32 + 0.5;
            let mut r = bg_r;
            let mut g = bg_g;
            let mut b = bg_b;
            for o in &pre {
                let dx = fx - o.cx;
                let dy = fy - o.cy;
                let d2 = dx * dx * o.inv_rx2 + dy * dy * o.inv_ry2;
                if d2 < 1.0 {
                    // Smooth falloff without sqrt
                    let w = (1.0 - d2) * (1.0 - d2) * o.op;
                    let inv = 1.0 - w;
                    r = r * inv + o.r * w;
                    g = g * inv + o.g * w;
                    b = b * inv + o.b * w;
                }
            }
            let idx = row_off + px * 4;
            pixels[idx] = b.clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = g.clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = r.clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }

    unsafe {
        let _ = bmp.CopyFromMemory(None, pixels.as_ptr() as *const _, (ORB_TEX_W * 4) as u32);
    }
}

fn draw_particle(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    p: &hwmon_themes::Particle,
    leaf_geom: &ID2D1PathGeometry,
    flame_geom: &ID2D1PathGeometry,
    fish_r_geom: &ID2D1PathGeometry,
    fish_l_geom: &ID2D1PathGeometry,
) {
    let eff_alpha = ((p.fill.a as f32) * p.current_opacity).clamp(0.0, 255.0) as u8;
    let fill = p.fill.with_alpha(eff_alpha);
    unsafe {
        brush.SetColor(&d2d_color(fill));
        match p.shape {
            ParticleShape::Circle | ParticleShape::Oval => {
                let rx = p.width * 0.5;
                let ry = p.height * 0.5;
                if p.angle != 0.0 {
                    let xf = rotation_around(p.angle, p.x + rx, p.y + ry);
                    rt.SetTransform(&xf);
                }
                rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: p.x + rx, y: p.y + ry }, radiusX: rx, radiusY: ry }, brush);
                if let Some(stroke) = p.stroke {
                    let sa = ((stroke.a as f32) * p.current_opacity).clamp(0.0, 255.0) as u8;
                    brush.SetColor(&d2d_color(stroke.with_alpha(sa)));
                    rt.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: p.x + rx, y: p.y + ry }, radiusX: rx, radiusY: ry }, brush, p.stroke_width, None);
                }
                if p.angle != 0.0 {
                    rt.SetTransform(&Matrix3x2::identity());
                }
            }
            ParticleShape::RoundedRect => {
                let cx = p.x + p.width * 0.5;
                let cy = p.y + p.height * 0.5;
                if p.angle != 0.0 {
                    rt.SetTransform(&rotation_around(p.angle, cx, cy));
                }
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: p.x, top: p.y, right: p.x + p.width, bottom: p.y + p.height },
                        radiusX: 1.2,
                        radiusY: 1.2,
                    },
                    brush,
                );
                if p.angle != 0.0 {
                    rt.SetTransform(&Matrix3x2::identity());
                }
            }
            ParticleShape::Leaf => {
                let xf = scale_rotate_translate(p.width, p.height, p.angle, p.x, p.y);
                rt.SetTransform(&xf);
                rt.FillGeometry(leaf_geom, brush, None);
                rt.SetTransform(&Matrix3x2::identity());
            }
            ParticleShape::Flame => {
                let xf = scale_rotate_translate(p.width, p.height, p.angle, p.x, p.y);
                rt.SetTransform(&xf);
                rt.FillGeometry(flame_geom, brush, None);
                rt.SetTransform(&Matrix3x2::identity());
            }
            ParticleShape::FishRight => {
                let xf = scale_rotate_translate(p.width, p.height, 0.0, p.x, p.y);
                rt.SetTransform(&xf);
                rt.FillGeometry(fish_r_geom, brush, None);
                rt.SetTransform(&Matrix3x2::identity());
            }
            ParticleShape::FishLeft => {
                let xf = scale_rotate_translate(p.width, p.height, 0.0, p.x, p.y);
                rt.SetTransform(&xf);
                rt.FillGeometry(fish_l_geom, brush, None);
                rt.SetTransform(&Matrix3x2::identity());
            }
        }
    }
}

fn draw_glass_card(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &ThemeSurfacePalette,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
) {
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        brush.SetColor(&d2d_color(pal.glass_card_mid));
        rt.FillRoundedRectangle(&rr, brush);
        brush.SetColor(&d2d_color(pal.glass_border_mid));
        rt.DrawRoundedRectangle(&rr, brush, 1.15, None);
        // Subtle top rim highlight matching glass_border_top
        brush.SetColor(&d2d_color(pal.glass_border_top));
        rt.DrawLine(
            D2D_POINT_2F { x: x + radius, y: y + 0.6 },
            D2D_POINT_2F { x: x + w - radius, y: y + 0.6 },
            brush,
            1.1,
            None,
        );
    }
}

fn draw_pill(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    fill: ArgbColor,
    border: ArgbColor,
) {
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        if fill.a > 0 {
            brush.SetColor(&d2d_color(fill));
            rt.FillRoundedRectangle(&rr, brush);
        }
        if border.a > 0 {
            brush.SetColor(&d2d_color(border));
            rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
        }
    }
}

fn draw_progress_bar(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &ThemeSurfacePalette,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    frac: f32,
    fill: ArgbColor,
) {
    draw_pill(rt, brush, x, y, w, h, h * 0.5, pal.glass_inner_bottom, pal.glass_inner_border);
    let fw = (w * frac.clamp(0.0, 1.0)).max(if frac > 0.01 { h } else { 0.0 });
    if fw > 0.5 {
        draw_pill(rt, brush, x, y, fw, h, h * 0.5, fill, ArgbColor::argb(0, 0, 0, 0));
    }
}

fn draw_sparkline_d2d(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &ThemeSurfacePalette,
    node: &SensorNode,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    draw_pill(rt, brush, x, y, w, h, 8.0, pal.glass_inner_bottom, pal.glass_inner_border);
    if node.history.len() < 2 {
        return;
    }
    let mut min_v = f32::MAX;
    let mut max_v = f32::MIN;
    for &v in &node.history {
        if v < min_v { min_v = v; }
        if v > max_v { max_v = v; }
    }
    let span = (max_v - min_v).max(1.0);
    let n = node.history.len();
    let pad = 6.0;
    let uw = (w - pad * 2.0).max(10.0);
    let uh = (h - pad * 2.0).max(10.0);

    unsafe {
        brush.SetColor(&d2d_color(pal.accent_secondary));
        let mut prev = D2D_POINT_2F { x: 0.0, y: 0.0 };
        for (i, &val) in node.history.iter().enumerate() {
            let px = x + pad + (i as f32 / (n - 1) as f32) * uw;
            let norm = ((val - min_v) / span).clamp(0.0, 1.0);
            let py = y + pad + uh * (1.0 - norm);
            let pt = D2D_POINT_2F { x: px, y: py };
            if i > 0 {
                rt.DrawLine(prev, pt, brush, 2.0, None);
            }
            prev = pt;
        }
    }
}

fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    fmt: &IDWriteTextFormat,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: ArgbColor,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let rc = D2D_RECT_F {
        left: x,
        top: y,
        right: x + w.max(1.0),
        bottom: y + h.max(1.0),
    };
    unsafe {
        brush.SetColor(&d2d_color(color));
        rt.DrawText(&wide, fmt, &rc, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
}

fn sensor_val(tree: &hwmon_core::SensorTree, id: &str) -> Option<f64> {
    tree.find_sensor(id).and_then(|s| s.value.as_ref()).map(|v| v.current)
}

fn make_text_format(
    dw: &IDWriteFactory,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    p_align: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    unsafe {
        let fmt = dw.CreateTextFormat(
            w!("Segoe UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!(""),
        )?;
        fmt.SetTextAlignment(align)?;
        fmt.SetParagraphAlignment(p_align)?;
        fmt.SetWordWrapping(windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING_WRAP)?;
        Ok(fmt)
    }
}

fn rotation_around(deg: f32, cx: f32, cy: f32) -> Matrix3x2 {
    let rad = deg.to_radians();
    let (s, c) = rad.sin_cos();
    Matrix3x2 {
        m11: c,
        m12: s,
        m21: -s,
        m22: c,
        m31: cx - c * cx + s * cy,
        m32: cy - s * cx - c * cy,
    }
}

fn scale_rotate_translate(sx: f32, sy: f32, deg: f32, tx: f32, ty: f32) -> Matrix3x2 {
    let rad = deg.to_radians();
    let (s, c) = rad.sin_cos();
    let hx = sx * 0.5;
    let hy = sy * 0.5;
    // Scale(sx, sy), then rotate around center (hx, hy), then translate by (tx, ty)
    Matrix3x2 {
        m11: sx * c,
        m12: sx * s,
        m21: -sy * s,
        m22: sy * c,
        m31: tx + hx - hx * c + hy * s,
        m32: ty + hy - hx * s - hy * c,
    }
}

fn build_svg_geometry(factory: &ID2D1Factory, path_str: &str) -> windows::core::Result<ID2D1PathGeometry> {
    let cmds = parse_svg_path(path_str);
    let geom = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geom.Open()? };
    let mut in_figure = false;

    for cmd in cmds {
        match cmd {
            PathCmd::MoveTo(x, y) => {
                if in_figure {
                    unsafe { sink.EndFigure(D2D1_FIGURE_END_OPEN) };
                }
                unsafe { sink.BeginFigure(D2D_POINT_2F { x, y }, D2D1_FIGURE_BEGIN_HOLLOW) };
                in_figure = true;
            }
            PathCmd::LineTo(x, y) => {
                if in_figure {
                    unsafe { sink.AddLine(D2D_POINT_2F { x, y }) };
                }
            }
            PathCmd::CubicTo(x1, y1, x2, y2, x, y) => {
                if in_figure {
                    unsafe {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: D2D_POINT_2F { x: x1, y: y1 },
                            point2: D2D_POINT_2F { x: x2, y: y2 },
                            point3: D2D_POINT_2F { x, y },
                        });
                    }
                }
            }
            PathCmd::ArcTo { rx, ry, x_rot, large_arc, sweep, x, y } => {
                if in_figure {
                    unsafe {
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: D2D_POINT_2F { x, y },
                            size: D2D_SIZE_F { width: rx, height: ry },
                            rotationAngle: x_rot,
                            sweepDirection: if sweep {
                                D2D1_SWEEP_DIRECTION_CLOCKWISE
                            } else {
                                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                            },
                            arcSize: if large_arc {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        });
                    }
                }
            }
            PathCmd::Close => {
                if in_figure {
                    unsafe { sink.EndFigure(D2D1_FIGURE_END_CLOSED) };
                    in_figure = false;
                }
            }
        }
    }
    if in_figure {
        unsafe { sink.EndFigure(D2D1_FIGURE_END_OPEN) };
    }
    unsafe { sink.Close()? };
    Ok(geom)
}

fn build_leaf_geometry(factory: &ID2D1Factory) -> windows::core::Result<ID2D1PathGeometry> {
    let geom = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geom.Open()? };
    unsafe {
        sink.BeginFigure(D2D_POINT_2F { x: 0.0, y: 0.5 }, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
            point1: D2D_POINT_2F { x: 0.5, y: 0.0 },
            point2: D2D_POINT_2F { x: 1.0, y: 0.5 },
        });
        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
            point1: D2D_POINT_2F { x: 0.5, y: 1.0 },
            point2: D2D_POINT_2F { x: 0.0, y: 0.5 },
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
    }
    Ok(geom)
}

fn build_flame_geometry(factory: &ID2D1Factory) -> windows::core::Result<ID2D1PathGeometry> {
    let geom = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geom.Open()? };
    unsafe {
        sink.BeginFigure(D2D_POINT_2F { x: 0.5, y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
            point1: D2D_POINT_2F { x: 1.0, y: 0.55 },
            point2: D2D_POINT_2F { x: 0.5, y: 1.0 },
        });
        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
            point1: D2D_POINT_2F { x: 0.0, y: 0.55 },
            point2: D2D_POINT_2F { x: 0.5, y: 0.0 },
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
    }
    Ok(geom)
}

fn build_fish_geometry(factory: &ID2D1Factory, swim_right: bool) -> windows::core::Result<ID2D1PathGeometry> {
    let geom = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geom.Open()? };
    unsafe {
        if swim_right {
            sink.BeginFigure(D2D_POINT_2F { x: 1.0, y: 0.5 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 0.55, y: 0.0 },
                point2: D2D_POINT_2F { x: 0.25, y: 0.5 },
            });
            sink.AddLine(D2D_POINT_2F { x: 0.0, y: 0.0 });
            sink.AddLine(D2D_POINT_2F { x: 0.0, y: 1.0 });
            sink.AddLine(D2D_POINT_2F { x: 0.25, y: 0.5 });
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 0.55, y: 1.0 },
                point2: D2D_POINT_2F { x: 1.0, y: 0.5 },
            });
        } else {
            sink.BeginFigure(D2D_POINT_2F { x: 0.0, y: 0.5 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 0.45, y: 0.0 },
                point2: D2D_POINT_2F { x: 0.75, y: 0.5 },
            });
            sink.AddLine(D2D_POINT_2F { x: 1.0, y: 0.0 });
            sink.AddLine(D2D_POINT_2F { x: 1.0, y: 1.0 });
            sink.AddLine(D2D_POINT_2F { x: 0.75, y: 0.5 });
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: 0.45, y: 1.0 },
                point2: D2D_POINT_2F { x: 0.0, y: 0.5 },
            });
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
    }
    Ok(geom)
}
