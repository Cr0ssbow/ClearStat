use crate::app_state::AppState;
use hwmon_themes::{ArgbColor, ui_strings};
use std::mem::size_of;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    CreateSolidBrush, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FillRect,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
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

struct MetricIconSlot {
    id: u32,
    hicon: HICON,
    last_text: String,
    last_color: u32,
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
            metric_slots: Vec::with_capacity(3),
        };
        mgr.install_main_icon("PC Resource Monitor", ArgbColor::rgb(2, 132, 199));
        mgr
    }

    pub fn install_main_icon(&mut self, tooltip: &str, accent: ArgbColor) {
        let icon = load_embedded_tray_icon()
            .unwrap_or_else(|| render_badge_icon("PM", accent, ArgbColor::rgb(255, 255, 255)));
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
        let accent = state.theme().palette(state.settings.is_light_theme).accent_primary;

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

        // Sync up to 3 pinned live metric tray icons
        let desired = state.settings.tray_sensors.len().min(3);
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
            let node = tree.find_sensor(&pin.sensor_id);
            let val_num = node.and_then(|n| n.value.as_ref()).map(|v| v.current);
            let short_text = match val_num {
                Some(v) if v >= 1000.0 => format!("{:.0}", v / 1000.0),
                Some(v) => format!("{:.0}", v),
                None => "--".to_string(),
            };
            let full_tip = node
                .and_then(|n| n.value.as_ref().map(|v| format!("{}: {}", n.name(state.is_english), v.format_current(state.is_english))))
                .unwrap_or_else(|| pin.label.clone());

            let bg = parse_color_or(&pin.color_hex, accent);
            let color_key = bg.to_colorref();
            let id = METRIC_BASE_ID + i as u32;

            if let Some(slot) = self.metric_slots.get_mut(i) {
                if slot.last_text == short_text && slot.last_color == color_key {
                    continue;
                }
                let new_icon = render_metric_icon(&short_text, bg);
                let mut nid = make_nid(self.hwnd, id);
                nid.uFlags = NIF_ICON | NIF_TIP;
                nid.hIcon = new_icon;
                write_wide(&mut nid.szTip, &full_tip);
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                    let _ = DestroyIcon(slot.hicon);
                }
                slot.hicon = new_icon;
                slot.last_text = short_text;
                slot.last_color = color_key;
            } else {
                let icon = render_metric_icon(&short_text, bg);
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
                    last_text: short_text,
                    last_color: color_key,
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

/// Renders a clean 32x32 badge icon for the main tray entry.
fn render_badge_icon(text: &str, bg: ArgbColor, fg: ArgbColor) -> HICON {
    render_32x32_text_icon(text, bg, fg, 15)
}

/// Renders a crisp 32x32 live numeric icon (e.g. `42`, `99`) in the system tray.
fn render_metric_icon(text: &str, color: ArgbColor) -> HICON {
    let bg = ArgbColor::rgb(15, 23, 42);
    render_32x32_text_icon(text, bg, color, if text.len() >= 3 { 14 } else { 19 })
}

fn render_32x32_text_icon(text: &str, bg: ArgbColor, fg: ArgbColor, font_px: i32) -> HICON {
    const SIZE: i32 = 32;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE,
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
        let Ok(color_bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return HICON::default();
        };
        let mut mask_bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(mask_bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut mask_bits, None, 0) else {
            let _ = DeleteObject(color_bmp.into());
            let _ = DeleteDC(dc);
            return HICON::default();
        };

        let old_bmp = SelectObject(dc, color_bmp.into());
        let brush = CreateSolidBrush(COLORREF(bg.to_colorref()));
        let rc = RECT {
            left: 0,
            top: 0,
            right: SIZE,
            bottom: SIZE,
        };
        let _ = FillRect(dc, &rc, brush);
        let _ = DeleteObject(brush.into());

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
            FONT_QUALITY(5), // CLEARTYPE_QUALITY
            0,
            w!("Segoe UI"),
        );
        let old_font = SelectObject(dc, font.into());
        let _ = SetBkMode(dc, TRANSPARENT);
        let _ = SetTextColor(dc, COLORREF(fg.to_colorref()));

        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut text_rc = rc;
        let _ = DrawTextW(
            dc,
            &mut wide,
            &mut text_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let _ = SelectObject(dc, old_font);
        let _ = DeleteObject(font.into());
        let _ = SelectObject(dc, old_bmp);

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
