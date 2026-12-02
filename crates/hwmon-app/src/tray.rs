use crate::app_state::AppState;
use hwmon_core::peripherals::PeripheralKind;
use hwmon_themes::{ArgbColor, ui_strings};
use std::mem::size_of;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    HICON, ICONINFO, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, WM_APP,
};
use windows::core::{PCWSTR, w};

pub const WM_TRAY_ICON: u32 = WM_APP + 10;

pub const IDM_TRAY_SHOW: u32 = 4001;
pub const IDM_TRAY_SWITCH_UI: u32 = 4002;
pub const IDM_TRAY_POLARITY: u32 = 4003;
pub const IDM_TRAY_RESET_MINMAX: u32 = 4004;
pub const IDM_TRAY_LANG: u32 = 4005;
pub const IDM_TRAY_EXIT: u32 = 4006;

const MAIN_ICON_ID: u32 = 1;
const METRIC_BASE_ID: u32 = 100;
const MAX_TRAY_SLOTS: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrayVisualKind {
    NumericMetric,
    MouseBattery,
    KeyboardBattery,
    HeadsetBattery,
}

struct MetricIconSlot {
    id: u32,
    hicon: HICON,
    last_key: String,
    last_color: u32,
    last_taskbar_light: bool,
}

pub struct TrayManager {
    hwnd: HWND,
    main_icon: Option<HICON>,
    metric_slots: Vec<MetricIconSlot>,
}

impl TrayManager {
    pub fn new(hwnd: HWND) -> Self {
        let mut mgr = Self {
            hwnd,
            main_icon: None,
            metric_slots: Vec::with_capacity(MAX_TRAY_SLOTS),
        };
        mgr.install_main_icon("PC Resource Monitor", ArgbColor::rgb(2, 132, 199));
        mgr
    }

    pub fn install_main_icon(&mut self, tooltip: &str, accent: ArgbColor) {
        let taskbar_light = detect_taskbar_is_light();
        let icon = load_embedded_tray_icon()
            .unwrap_or_else(|| render_metric_icon("PM", accent, taskbar_light));
        let mut nid = make_nid(self.hwnd, MAIN_ICON_ID);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = icon;
        write_wide(&mut nid.szTip, tooltip);

        let action = if self.main_icon.is_some() {
            NIM_MODIFY
        } else {
            NIM_ADD
        };
        unsafe {
            let _ = Shell_NotifyIconW(action, &nid);
        }
        if let Some(old) = self.main_icon.replace(icon) {
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
    }

    pub fn update(&mut self, state: &AppState) {
        let tree = state.telemetry.tree();
        let peripherals = state.telemetry.peripherals();
        let accent = state.resolved_palette().accent_primary;
        let taskbar_light = detect_taskbar_is_light();

        // Update main icon tooltip with CPU & RAM summary
        let cpu_str = tree
            .find_sensor("cpu.load.total")
            .and_then(|s| s.value.as_ref())
            .map(|v| format!("CPU {:.0}%", v.current))
            .unwrap_or_default();
        let ram_str = tree
            .find_sensor("mem.load")
            .and_then(|s| s.value.as_ref())
            .map(|v| format!("RAM {:.0}%", v.current))
            .unwrap_or_default();
        let tip = format!("PC Resource Monitor\n{cpu_str}  {ram_str}");

        let mut main_nid = make_nid(self.hwnd, MAIN_ICON_ID);
        main_nid.uFlags = NIF_TIP;
        write_wide(&mut main_nid.szTip, &tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &main_nid);
        }

        // Sync up to 5 pinned live metric / peripheral tray icons
        let desired = state.settings.tray_sensors.len().min(MAX_TRAY_SLOTS);
        while self.metric_slots.len() > desired {
            if let Some(slot) = self.metric_slots.pop() {
                let nid = make_nid(self.hwnd, slot.id);
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                    let _ = DestroyIcon(slot.hicon);
                }
            }
        }

        for i in 0..desired {
            let pin = &state.settings.tray_sensors[i];
            let matched_periph = peripherals.iter().find(|d| d.tray_sensor_id == pin.sensor_id);

            let (visual_kind, cache_key, pct_opt, charging, standby, full_tip) =
                if let Some(dev) = matched_periph {
                    let vk = match dev.kind {
                        PeripheralKind::Mouse => TrayVisualKind::MouseBattery,
                        PeripheralKind::Keyboard => TrayVisualKind::KeyboardBattery,
                        PeripheralKind::Headset => TrayVisualKind::HeadsetBattery,
                        _ => TrayVisualKind::NumericMetric,
                    };
                    let pct = dev.battery.as_ref().and_then(|b| b.percent);
                    let chg = dev.battery.as_ref().is_some_and(|b| b.charging);
                    let stb = dev.battery.as_ref().is_some_and(|b| b.standby);
                    let tip = match (pct, chg, stb) {
                        (Some(p), true, _) => format!(
                            "{}: {}% ({})",
                            dev.name,
                            p,
                            hwmon_themes::tr(state.is_english, "зарядка", "charging")
                        ),
                        (Some(p), false, _) => format!("{}: {}%", dev.name, p),
                        (None, _, true) => format!(
                            "{}: {}",
                            dev.name,
                            hwmon_themes::tr(state.is_english, "сон / ожидание", "standby")
                        ),
                        (None, _, false) => format!(
                            "{}: {}",
                            dev.name,
                            dev.effective_transport.label(state.is_english)
                        ),
                    };
                    let key = format!(
                        "{}:{}:{}:{}",
                        vk as u8,
                        pct.map(|v| v.to_string()).unwrap_or_else(|| "na".to_string()),
                        chg as u8,
                        stb as u8
                    );
                    (vk, key, pct, chg, stb, tip)
                } else if pin.sensor_id.starts_with("periph.") {
                    let vk = if pin.sensor_id.contains("mouse") {
                        TrayVisualKind::MouseBattery
                    } else if pin.sensor_id.contains("keyboard") {
                        TrayVisualKind::KeyboardBattery
                    } else {
                        TrayVisualKind::HeadsetBattery
                    };
                    let tip = format!(
                        "{}: {}",
                        pin.label,
                        hwmon_themes::tr(state.is_english, "устройство не подключено", "not connected")
                    );
                    (vk, format!("{}:off", vk as u8), None, false, true, tip)
                } else {
                    let node = tree.find_sensor(&pin.sensor_id);
                    let val_num = node.and_then(|n| n.value.as_ref()).map(|v| v.current);
                    let short_text = match val_num {
                        Some(v) if v >= 1000.0 => format!("{:.0}", v / 1000.0),
                        Some(v) => format!("{:.0}", v),
                        None => "--".to_string(),
                    };
                    let tip = node
                        .and_then(|n| {
                            n.value.as_ref().map(|v| {
                                format!(
                                    "{}: {}",
                                    n.name(state.is_english),
                                    v.format_current(state.is_english)
                                )
                            })
                        })
                        .unwrap_or_else(|| pin.label.clone());
                    (
                        TrayVisualKind::NumericMetric,
                        short_text,
                        None,
                        false,
                        false,
                        tip,
                    )
                };

            let accent_col = parse_color_or(&pin.color_hex, accent);
            let color_key = accent_col.to_colorref();
            let id = METRIC_BASE_ID + i as u32;

            let render_slot_icon = || match visual_kind {
                TrayVisualKind::NumericMetric => {
                    render_metric_icon(&cache_key, accent_col, taskbar_light)
                }
                TrayVisualKind::MouseBattery => render_peripheral_tray_icon(
                    PeripheralKind::Mouse,
                    pct_opt,
                    charging,
                    standby,
                    taskbar_light,
                ),
                TrayVisualKind::KeyboardBattery => render_peripheral_tray_icon(
                    PeripheralKind::Keyboard,
                    pct_opt,
                    charging,
                    standby,
                    taskbar_light,
                ),
                TrayVisualKind::HeadsetBattery => render_peripheral_tray_icon(
                    PeripheralKind::Headset,
                    pct_opt,
                    charging,
                    standby,
                    taskbar_light,
                ),
            };

            if let Some(slot) = self.metric_slots.get_mut(i) {
                if slot.last_key == cache_key
                    && slot.last_color == color_key
                    && slot.last_taskbar_light == taskbar_light
                {
                    continue;
                }
                let new_icon = render_slot_icon();
                let mut nid = make_nid(self.hwnd, id);
                nid.uFlags = NIF_ICON | NIF_TIP;
                nid.hIcon = new_icon;
                write_wide(&mut nid.szTip, &full_tip);
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                    let _ = DestroyIcon(slot.hicon);
                }
                slot.hicon = new_icon;
                slot.last_key = cache_key;
                slot.last_color = color_key;
                slot.last_taskbar_light = taskbar_light;
            } else {
                let icon = render_slot_icon();
                let mut nid = make_nid(self.hwnd, id);
                nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                nid.uCallbackMessage = WM_TRAY_ICON;
                nid.hIcon = icon;
                write_wide(&mut nid.szTip, &full_tip);
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
                }
                self.metric_slots.push(MetricIconSlot {
                    id,
                    hicon: icon,
                    last_key: cache_key,
                    last_color: color_key,
                    last_taskbar_light: taskbar_light,
                });
            }
        }
    }

    pub fn build_context_menu(
        &self,
        state: &AppState,
    ) -> Option<windows::Win32::UI::WindowsAndMessaging::HMENU> {
        let s = ui_strings(state.is_english);
        let menu = unsafe { CreatePopupMenu() }.ok()?;

        let is_glass = state.settings.ui_mode == hwmon_themes::UiMode::LiquidGlass;
        let switch_label = if is_glass {
            hwmon_themes::tr(
                state.is_english,
                "Режим: Liquid Glass → Minimal Native",
                "Mode: Liquid Glass → Minimal Native",
            )
        } else {
            hwmon_themes::tr(
                state.is_english,
                "Режим: Minimal Native → Liquid Glass",
                "Mode: Minimal Native → Liquid Glass",
            )
        };
        let polarity_label = if state.settings.is_light_theme {
            s.theme_polarity_light
        } else {
            s.theme_polarity_dark
        };
        let lang_label = format!(
            "{}: {}",
            s.language_label,
            state.settings.language.display_label(state.is_english)
        );

        unsafe {
            append_item(menu, IDM_TRAY_SHOW, s.tray_show, false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            append_item(menu, IDM_TRAY_SWITCH_UI, switch_label, false);
            append_item(
                menu,
                IDM_TRAY_POLARITY,
                polarity_label,
                state.settings.is_light_theme,
            );
            append_item(menu, IDM_TRAY_LANG, &lang_label, false);
            append_item(menu, IDM_TRAY_RESET_MINMAX, s.reset_minmax, false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            append_item(menu, IDM_TRAY_EXIT, s.tray_exit, false);
        }
        Some(menu)
    }

    pub fn track_and_destroy_menu(
        hwnd: HWND,
        menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    ) {
        unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                None,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }
}

impl Drop for TrayManager {
    fn drop(&mut self) {
        if let Some(icon) = self.main_icon.take() {
            let nid = make_nid(self.hwnd, MAIN_ICON_ID);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyIcon(icon);
            }
        }
        for slot in self.metric_slots.drain(..) {
            let nid = make_nid(self.hwnd, slot.id);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyIcon(slot.hicon);
            }
        }
    }
}

/// Reads Windows 10/11 `SystemUsesLightTheme` so tray icons blend natively with light or dark taskbars.
pub fn detect_taskbar_is_light() -> bool {
    let mut val: u32 = 0;
    let mut size: u32 = size_of::<u32>() as u32;
    let mut ty: u32 = REG_DWORD.0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            Some(&mut ty as *mut u32 as *mut _),
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    status.is_ok() && val == 1
}

unsafe fn append_item(
    menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    id: u32,
    text: &str,
    checked: bool,
) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
    unsafe {
        let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(wide.as_ptr()));
    }
}

fn make_nid(hwnd: HWND, id: u32) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: id,
        ..Default::default()
    }
}

fn write_wide(dst: &mut [u16], text: &str) {
    dst.fill(0);
    for (i, ch) in text.encode_utf16().take(dst.len().saturating_sub(1)).enumerate() {
        dst[i] = ch;
    }
}

fn parse_color_or(hex: &str, fallback: ArgbColor) -> ArgbColor {
    let trimmed = hex.trim().trim_start_matches('#');
    if (trimmed.len() == 6 || trimmed.len() == 8) && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        ArgbColor::from_hex(hex)
    } else {
        fallback
    }
}

fn load_embedded_tray_icon() -> Option<HICON> {
    let hmod = unsafe { GetModuleHandleW(None).ok()? };
    let h = unsafe {
        LoadImageW(
            Some(hmod.into()),
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            32,
            32,
            LR_DEFAULTCOLOR,
        )
        .ok()?
    };
    if h.0.is_null() {
        None
    } else {
        Some(HICON(h.0))
    }
}

/// Renders a Windows 11 native-style transparent numeric icon (`CPU`/`GPU`/`RAM` metric) with a thin accent bar.
fn render_metric_icon(text: &str, accent: ArgbColor, taskbar_light: bool) -> HICON {
    const SIZE: i32 = 32;
    let ink = if taskbar_light {
        ArgbColor::rgb(24, 24, 27)
    } else {
        ArgbColor::rgb(248, 250, 252)
    };
    let font_px = if text.len() >= 3 { 15 } else { 20 };

    let mut pixels = vec![0u32; (SIZE * SIZE) as usize];
    draw_text_into_canvas(&mut pixels, SIZE, text, ink, font_px, 0, -3);

    // Subtle 3px accent underline matching Windows 11 active indicator
    fill_rounded_rect(&mut pixels, SIZE, 5, 27, 22, 3, accent.with_alpha(235));
    create_argb_icon(SIZE, &pixels)
}

/// Renders a Windows 11 Fluent-style monochrome peripheral silhouette + battery bar on transparent background.
fn render_peripheral_tray_icon(
    kind: PeripheralKind,
    percent: Option<u8>,
    charging: bool,
    standby: bool,
    taskbar_light: bool,
) -> HICON {
    const SIZE: i32 = 32;
    let mut pixels = vec![0u32; (SIZE * SIZE) as usize];

    let ink = if taskbar_light {
        ArgbColor::rgb(24, 24, 27)
    } else {
        ArgbColor::rgb(248, 250, 252)
    };
    let icon_ink = if standby || percent.is_none() {
        ink.with_alpha(155)
    } else {
        ink.with_alpha(248)
    };

    // Upper zone (y = 2..22): crisp Fluent monochrome device glyph
    match kind {
        PeripheralKind::Mouse => {
            // Smooth mouse body (x: 9..23, y: 2..20)
            stroke_rounded_rect(&mut pixels, SIZE, 10, 2, 12, 18, 5, 2, icon_ink);
            // Scroll wheel dash
            fill_rect_rgba(&mut pixels, SIZE, 15, 5, 2, 4, icon_ink);
        }
        PeripheralKind::Keyboard => {
            // Keyboard frame (x: 3..29, y: 5..19)
            stroke_rounded_rect(&mut pixels, SIZE, 3, 5, 26, 14, 2, 2, icon_ink);
            // Keycap dots row 1 & spacebar row 2
            for kx in [7, 11, 15, 19, 23] {
                fill_rect_rgba(&mut pixels, SIZE, kx, 9, 2, 2, icon_ink);
            }
            fill_rect_rgba(&mut pixels, SIZE, 10, 14, 12, 2, icon_ink);
        }
        PeripheralKind::Headset => {
            // Headband arc (center x=16, y=12, radius=9)
            draw_arc_ring(&mut pixels, SIZE, 16.0, 12.0, 8.5, 2.2, true, icon_ink);
            // Left & right earcups
            fill_rounded_rect(&mut pixels, SIZE, 5, 11, 4, 9, icon_ink);
            fill_rounded_rect(&mut pixels, SIZE, 23, 11, 4, 9, icon_ink);
        }
        _ => {
            stroke_rounded_rect(&mut pixels, SIZE, 6, 4, 20, 15, 3, 2, icon_ink);
        }
    }

    // Lower zone (y = 23..30): Windows battery gauge pill
    let frame_col = ink.with_alpha(if taskbar_light { 190 } else { 205 });
    stroke_rounded_rect(&mut pixels, SIZE, 4, 23, 23, 7, 1, 1, frame_col);
    // Battery terminal nub on right
    fill_rect_rgba(&mut pixels, SIZE, 27, 25, 2, 3, frame_col);

    if let Some(pct) = percent {
        let clamped = pct.min(100) as i32;
        let fill_w = ((clamped * 19 + 50) / 100).max(2);
        let bar_col = if charging {
            ArgbColor::rgb(56, 189, 248)
        } else if clamped <= 15 {
            ArgbColor::rgb(239, 68, 68)
        } else if clamped <= 35 {
            ArgbColor::rgb(245, 158, 11)
        } else if taskbar_light {
            ArgbColor::rgb(22, 163, 74)
        } else {
            ArgbColor::rgb(74, 222, 128)
        };
        fill_rect_rgba(&mut pixels, SIZE, 6, 25, fill_w, 3, bar_col);
    }

    create_argb_icon(SIZE, &pixels)
}

fn draw_text_into_canvas(
    dst: &mut [u32],
    size: i32,
    text: &str,
    fg: ArgbColor,
    font_px: i32,
    dx: i32,
    dy: i32,
) {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return;
        };
        if bits.is_null() {
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            return;
        }
        let slice = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        slice.fill(0);

        let old_bmp = SelectObject(dc, bmp.into());
        let font = CreateFontW(
            -font_px,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            FONT_CHARSET(0),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(5), // CLEARTYPE / antialiased
            0,
            w!("Segoe UI"),
        );
        let old_font = SelectObject(dc, font.into());
        let _ = SetBkMode(dc, TRANSPARENT);
        // Draw pure white text onto black DIB so max channel value equals glyph coverage alpha
        let _ = SetTextColor(dc, COLORREF(0x00FF_FFFF));

        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut rc = RECT {
            left: dx,
            top: dy,
            right: size + dx,
            bottom: size + dy,
        };
        let _ = DrawTextW(
            dc,
            &mut wide,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let _ = SelectObject(dc, old_font);
        let _ = DeleteObject(font.into());
        let _ = SelectObject(dc, old_bmp);

        for (i, &raw) in slice.iter().enumerate() {
            let r = ((raw >> 16) & 0xFF) as u8;
            let g = ((raw >> 8) & 0xFF) as u8;
            let b = (raw & 0xFF) as u8;
            let cov = r.max(g).max(b);
            if cov > 0 {
                blend_pixel(&mut dst[i], fg.with_alpha(cov));
            }
        }

        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
    }
}

fn create_argb_icon(size: i32, pixels: &[u32]) -> HICON {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(color_bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(dc);
            return HICON::default();
        };
        if !bits.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
            dst.copy_from_slice(pixels);
        }

        // 1bpp all-zero AND mask lets Windows shell honor per-pixel 32-bit alpha channel cleanly
        let mask_bytes = vec![0u8; ((size * size) / 8) as usize];
        let mask_bmp = CreateBitmap(size, size, 1, 1, Some(mask_bytes.as_ptr() as *const _));

        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let hicon = CreateIconIndirect(&ii).unwrap_or_default();

        let _ = DeleteObject(color_bmp.into());
        let _ = DeleteObject(mask_bmp.into());
        let _ = DeleteDC(dc);
        hicon
    }
}

fn blend_pixel(dst: &mut u32, src: ArgbColor) {
    let sa = src.a as u32;
    if sa == 0 {
        return;
    }
    // Premultiplied BGRA in memory (0xAARRGGBB as u32 on little-endian x64)
    let sr = (src.r as u32 * sa + 127) / 255;
    let sg = (src.g as u32 * sa + 127) / 255;
    let sb = (src.b as u32 * sa + 127) / 255;

    let da = (*dst >> 24) & 0xFF;
    let dr = (*dst >> 16) & 0xFF;
    let dg = (*dst >> 8) & 0xFF;
    let db = *dst & 0xFF;
    let inv = 255 - sa;

    let oa = (sa + (da * inv + 127) / 255).min(255);
    let or = (sr + (dr * inv + 127) / 255).min(255);
    let og = (sg + (dg * inv + 127) / 255).min(255);
    let ob = (sb + (db * inv + 127) / 255).min(255);
    *dst = (oa << 24) | (or << 16) | (og << 8) | ob;
}

fn fill_rect_rgba(dst: &mut [u32], size: i32, x: i32, y: i32, w: i32, h: i32, col: ArgbColor) {
    for py in y.max(0)..(y + h).min(size) {
        for px in x.max(0)..(x + w).min(size) {
            blend_pixel(&mut dst[(py * size + px) as usize], col);
        }
    }
}

fn fill_rounded_rect(
    dst: &mut [u32],
    size: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    col: ArgbColor,
) {
    let r = (w.min(h) / 3).max(1);
    for py in y.max(0)..(y + h).min(size) {
        for px in x.max(0)..(x + w).min(size) {
            let rx = (px - x).min(x + w - 1 - px);
            let ry = (py - y).min(y + h - 1 - py);
            if rx < r && ry < r && (r - rx) * (r - rx) + (r - ry) * (r - ry) > r * r {
                continue;
            }
            blend_pixel(&mut dst[(py * size + px) as usize], col);
        }
    }
}

fn stroke_rounded_rect(
    dst: &mut [u32],
    size: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    r: i32,
    stroke: i32,
    col: ArgbColor,
) {
    for py in y.max(0)..(y + h).min(size) {
        for px in x.max(0)..(x + w).min(size) {
            let lx = px - x;
            let rx = x + w - 1 - px;
            let ty = py - y;
            let by = y + h - 1 - py;
            let dx = lx.min(rx);
            let dy = ty.min(by);
            let inside_corner = if dx < r && dy < r {
                let d2 = (r - dx) * (r - dx) + (r - dy) * (r - dy);
                if d2 > r * r {
                    false
                } else {
                    let ri = (r - stroke).max(0);
                    d2 >= ri * ri
                }
            } else {
                dx < stroke || dy < stroke
            };
            if inside_corner {
                blend_pixel(&mut dst[(py * size + px) as usize], col);
            }
        }
    }
}

fn draw_arc_ring(
    dst: &mut [u32],
    size: i32,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    top_half: bool,
    col: ArgbColor,
) {
    let half_t = thickness * 0.5;
    for py in 0..size {
        if top_half && (py as f32) > cy + 1.0 {
            continue;
        }
        for px in 0..size {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let err = (dist - radius).abs();
            if err <= half_t + 0.6 {
                let alpha_f = ((half_t + 0.6 - err).clamp(0.0, 1.0)) * (col.a as f32);
                blend_pixel(&mut dst[(py * size + px) as usize], col.with_alpha(alpha_f as u8));
            }
        }
    }
}
