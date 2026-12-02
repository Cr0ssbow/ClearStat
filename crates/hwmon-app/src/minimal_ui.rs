use crate::app_state::AppState;
use hwmon_core::{SensorGroup, SensorNode};
use hwmon_themes::{THEMES, tr, ui_strings};
use std::collections::HashMap;
use std::mem::size_of;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    CreatePen, CreateSolidBrush, DIB_RGB_COLORS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION,
    FONT_QUALITY, FillRect, HBRUSH, HFONT, InvalidateRect, LineTo, MoveToEx, PS_SOLID, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    HTREEITEM, LIST_VIEW_ITEM_FLAGS, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH, LVCFMT_LEFT, LVCFMT_RIGHT,
    LVCOLUMNW, LVIF_PARAM, LVIF_TEXT, LVITEMW, LVM_DELETEALLITEMS, LVM_INSERTCOLUMNW,
    LVM_INSERTITEMW, LVM_SETBKCOLOR, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMTEXTW,
    LVM_SETTEXTBKCOLOR, LVM_SETTEXTCOLOR, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT,
    LVS_EX_GRIDLINES, LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, NM_CUSTOMDRAW, NMCUSTOMDRAW,
    NMLISTVIEW, NMLVCUSTOMDRAW, NMTREEVIEWW, TVE_EXPAND, TVI_LAST, TVI_ROOT, TVIF_PARAM, TVIF_TEXT,
    TVINSERTSTRUCTW, TVIS_EXPANDED, TVM_EXPAND, TVM_INSERTITEMW, TVM_SETBKCOLOR, TVM_SETTEXTCOLOR,
    TVS_HASBUTTONS, TVS_HASLINES, TVS_LINESATROOT, TVS_SHOWSELALWAYS, WC_LISTVIEWW, WC_TREEVIEWW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CBS_DROPDOWNLIST, CreateWindowExW, DestroyWindow, GetClientRect, HMENU,
    MoveWindow, SendMessageW, WM_SETFONT, WS_BORDER, WS_CHILD, WS_CLIPCHILDREN, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, PWSTR, w};

const TVM_DELETEALLITEMS: u32 = 0x1101;

const IDC_BTN_SWITCH_GLASS: u16 = 2001;
const IDC_COMBO_THEME: u16 = 2002;
const IDC_BTN_POLARITY: u16 = 2003;
const IDC_BTN_POLL: u16 = 2004;
const IDC_BTN_LANG: u16 = 2005;
const IDC_BTN_RESET: u16 = 2006;
const IDC_BTN_TRAY: u16 = 2007;
const IDC_TREE: u16 = 2010;
const IDC_LIST: u16 = 2011;

const CB_ADDSTRING: u32 = 0x0143;
const CB_SETCURSEL: u32 = 0x014E;
const CB_GETCURSEL: u32 = 0x0147;
const CBN_SELCHANGE: u16 = 1;
const BN_CLICKED: u16 = 0;

const CDDS_PREPAINT: u32 = 0x0000_0001;
const CDDS_ITEM: u32 = 0x0001_0000;
const CDDS_ITEMPREPAINT: u32 = CDDS_ITEM | CDDS_PREPAINT;
const CDRF_NEWFONT: isize = 0x0000_0002;
const CDRF_NOTIFYITEMDRAW: isize = 0x0000_0020;

const TVN_SELCHANGEDW: u32 = (-451i32) as u32;
const LVN_ITEMCHANGED: u32 = (-101i32) as u32;
const LVIF_STATE: u32 = 0x0008;
const LVIS_SELECTED: u32 = 0x0002;

#[derive(Clone, PartialEq, Eq)]
struct CachedRow {
    sensor_id: String,
    name: String,
    cur: String,
    min: String,
    max: String,
}

pub struct MinimalNativeUi {
    parent: HWND,
    hinstance: HINSTANCE,
    font: Option<HFONT>,
    bg_brush: Option<HBRUSH>,
    btn_glass: Option<HWND>,
    combo_theme: Option<HWND>,
    btn_polarity: Option<HWND>,
    btn_poll: Option<HWND>,
    btn_lang: Option<HWND>,
    btn_reset: Option<HWND>,
    btn_tray: Option<HWND>,
    tree: Option<HWND>,
    list: Option<HWND>,
    tree_group_ids: Vec<String>,
    selected_group_id: Option<String>,
    cached_rows: Vec<CachedRow>,
    last_theme_key: (String, bool, bool),
}

impl MinimalNativeUi {
    pub fn new(parent: HWND, hinstance: HINSTANCE) -> Self {
        Self {
            parent,
            hinstance,
            font: None,
            bg_brush: None,
            btn_glass: None,
            combo_theme: None,
            btn_polarity: None,
            btn_poll: None,
            btn_lang: None,
            btn_reset: None,
            btn_tray: None,
            tree: None,
            list: None,
            tree_group_ids: Vec::new(),
            selected_group_id: None,
            cached_rows: Vec::new(),
            last_theme_key: (String::new(), false, false),
        }
    }

    pub fn is_mounted(&self) -> bool {
        self.tree.is_some()
    }

    pub fn mount(&mut self, state: &AppState) {
        if self.is_mounted() {
            return;
        }
        unsafe {
            let font = CreateFontW(
                -15,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                FONT_CHARSET(0),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                FONT_QUALITY(5),
                0,
                w!("Segoe UI"),
            );
            self.font = Some(font);

            self.btn_glass = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("Liquid Glass"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_PUSHBUTTON as u32),
                8, 8, 108, 28,
                Some(self.parent),
                Some(HMENU(IDC_BTN_SWITCH_GLASS as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            self.combo_theme = CreateWindowExW(
                Default::default(),
                w!("COMBOBOX"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
                122, 8, 185, 280,
                Some(self.parent),
                Some(HMENU(IDC_COMBO_THEME as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            self.btn_polarity = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("Dark"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                313, 8, 82, 28,
                Some(self.parent),
                Some(HMENU(IDC_BTN_POLARITY as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            self.btn_poll = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("1000 ms"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                401, 8, 80, 28,
                Some(self.parent),
                Some(HMENU(IDC_BTN_POLL as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            self.btn_lang = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("Lang"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                487, 8, 105, 28,
                Some(self.parent),
                Some(HMENU(IDC_BTN_LANG as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            self.btn_reset = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("Reset"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                598, 8, 110, 28,
                Some(self.parent),
                Some(HMENU(IDC_BTN_RESET as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            self.btn_tray = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("Tray"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                714, 8, 84, 28,
                Some(self.parent),
                Some(HMENU(IDC_BTN_TRAY as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            let tree_style = WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT | TVS_SHOWSELALWAYS,
                );
            self.tree = CreateWindowExW(
                Default::default(),
                WC_TREEVIEWW,
                w!(""),
                tree_style,
                8, 44, 270, 500,
                Some(self.parent),
                Some(HMENU(IDC_TREE as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            let list_style = WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_TABSTOP
                | WS_CLIPCHILDREN
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
                );
            self.list = CreateWindowExW(
                Default::default(),
                WC_LISTVIEWW,
                w!(""),
                list_style,
                286, 44, 600, 500,
                Some(self.parent),
                Some(HMENU(IDC_LIST as usize as *mut _)),
                Some(self.hinstance),
                None,
            ).ok();

            for hwnd_opt in [
                self.btn_glass,
                self.combo_theme,
                self.btn_polarity,
                self.btn_poll,
                self.btn_lang,
                self.btn_reset,
                self.btn_tray,
                self.tree,
                self.list,
            ] {
                if let Some(h) = hwnd_opt {
                    let _ = SendMessageW(h, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
                }
            }

            if let Some(list) = self.list {
                let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_GRIDLINES;
                let _ = SendMessageW(
                    list,
                    LVM_SETEXTENDEDLISTVIEWSTYLE,
                    Some(WPARAM(ex as usize)),
                    Some(LPARAM(ex as isize)),
                );
                self.init_columns(list, state.is_english);
            }
        }

        self.populate_theme_combo(state);
        self.apply_theme_and_labels(state);
        self.layout();
        self.sync_tree(state);
        self.sync_list_diff(state);
    }

    pub fn unmount(&mut self) {
        for hwnd_opt in [
            self.btn_glass.take(),
            self.combo_theme.take(),
            self.btn_polarity.take(),
            self.btn_poll.take(),
            self.btn_lang.take(),
            self.btn_reset.take(),
            self.btn_tray.take(),
            self.tree.take(),
            self.list.take(),
        ] {
            if let Some(h) = hwnd_opt {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
        }
        if let Some(f) = self.font.take() {
            unsafe {
                let _ = DeleteObject(f.into());
            }
        }
        if let Some(b) = self.bg_brush.take() {
            unsafe {
                let _ = DeleteObject(b.into());
            }
        }
        self.cached_rows.clear();
        self.tree_group_ids.clear();
        self.last_theme_key = (String::new(), false, false);
    }

    pub fn layout(&self) {
        if !self.is_mounted() {
            return;
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.parent, &mut rc);
        }
        let w = (rc.right - rc.left).max(600);
        let h = (rc.bottom - rc.top).max(400);
        let top_h = 44;
        let spark_h = 74;
        let body_h = (h - top_h - spark_h - 16).max(160);
        let tree_w = (w / 3).clamp(240, 340);
        let list_x = tree_w + 14;
        let list_w = (w - list_x - 8).max(240);

        unsafe {
            if let Some(t) = self.tree {
                let _ = MoveWindow(t, 8, top_h, tree_w, body_h, true);
            }
            if let Some(l) = self.list {
                let _ = MoveWindow(l, list_x, top_h, list_w, body_h, true);
            }
            let _ = InvalidateRect(Some(self.parent), None, true);
        }
    }

    pub fn apply_theme_and_labels(&mut self, state: &AppState) {
        if !self.is_mounted() {
            return;
        }
        let key = (
            state.settings.theme_id.clone(),
            state.settings.is_light_theme,
            state.is_english,
        );
        let pal = state.resolved_palette();
        let s = ui_strings(state.is_english);

        if key != self.last_theme_key {
            self.last_theme_key = key;
            if let Some(old) = self.bg_brush.take() {
                unsafe {
                    let _ = DeleteObject(old.into());
                }
            }
            let bg_color = pal.window_bg_top;
            let list_bg = bg_color.blend_over_opaque(pal.glass_card_mid);
            let fg_color = pal.primary_text;

            unsafe {
                self.bg_brush = Some(CreateSolidBrush(COLORREF(bg_color.to_colorref())));
                if let Some(t) = self.tree {
                    let _ = SendMessageW(t, TVM_SETBKCOLOR, None, Some(LPARAM(list_bg.to_colorref() as isize)));
                    let _ = SendMessageW(t, TVM_SETTEXTCOLOR, None, Some(LPARAM(fg_color.to_colorref() as isize)));
                }
                if let Some(l) = self.list {
                    let _ = SendMessageW(l, LVM_SETBKCOLOR, None, Some(LPARAM(list_bg.to_colorref() as isize)));
                    let _ = SendMessageW(l, LVM_SETTEXTBKCOLOR, None, Some(LPARAM(list_bg.to_colorref() as isize)));
                    let _ = SendMessageW(l, LVM_SETTEXTCOLOR, None, Some(LPARAM(fg_color.to_colorref() as isize)));
                    self.update_column_headers(l, state.is_english);
                }
            }
            self.populate_theme_combo(state);
            self.sync_tree(state);
            self.cached_rows.clear();
        }

        set_window_text(self.btn_polarity, if state.settings.is_light_theme { s.theme_polarity_light } else { s.theme_polarity_dark });
        set_window_text(self.btn_poll, &format!("{} ms", state.settings.poll_interval_ms));
        set_window_text(self.btn_lang, state.settings.language.display_label(state.is_english));
        set_window_text(self.btn_reset, s.reset_minmax);
        set_window_text(self.btn_tray, s.hide_to_tray);
    }

    pub fn refresh(&mut self, state: &AppState) {
        if !self.is_mounted() {
            return;
        }
        self.apply_theme_and_labels(state);
        self.sync_list_diff(state);
        // Redraw bottom sparkline strip only
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.parent, &mut rc);
            rc.top = (rc.bottom - 84).max(0);
            let _ = InvalidateRect(Some(self.parent), Some(&rc), false);
        }
    }

    pub fn bg_brush(&self) -> Option<HBRUSH> {
        self.bg_brush
    }

    pub fn paint_sparkline(&self, hdc: windows::Win32::Graphics::Gdi::HDC, state: &AppState) {
        if !self.is_mounted() {
            return;
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.parent, &mut rc);
        }
        let strip_top = (rc.bottom - 82).max(48);
        let strip_rc = RECT {
            left: 8,
            top: strip_top,
            right: (rc.right - 8).max(200),
            bottom: (rc.bottom - 8).max(strip_top + 20),
        };
        let w = (strip_rc.right - strip_rc.left).max(100);
        let h = (strip_rc.bottom - strip_rc.top).max(24);
        let pal = state.resolved_palette();
        let card_bg = pal.window_bg_top.blend_over_opaque(pal.glass_card_mid);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        unsafe {
            let mem_dc = CreateCompatibleDC(Some(hdc));
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(mem_dc);
                return;
            };
            let old_bmp = SelectObject(mem_dc, bmp.into());
            let bg_brush = CreateSolidBrush(COLORREF(card_bg.to_colorref()));
            let local_rc = RECT { left: 0, top: 0, right: w, bottom: h };
            let _ = FillRect(mem_dc, &local_rc, bg_brush);
            let _ = DeleteObject(bg_brush.into());

            if let Some(node) = state.telemetry.tree().find_sensor(&state.selected_sensor_id) {
                if let Some(font) = self.font {
                    let old_f = SelectObject(mem_dc, font.into());
                    let _ = SetBkMode(mem_dc, TRANSPARENT);
                    let _ = SetTextColor(mem_dc, COLORREF(pal.primary_text.to_colorref()));
                    let title = match &node.value {
                        Some(v) => format!(
                            "{}: {}  (Min {} / Max {})",
                            node.name(state.is_english),
                            v.format_current(state.is_english),
                            v.format_min(state.is_english),
                            v.format_max(state.is_english),
                        ),
                        None => node.name(state.is_english).to_string(),
                    };
                    let mut wide: Vec<u16> = title.encode_utf16().collect();
                    let mut text_rc = RECT { left: 10, top: 4, right: w - 10, bottom: 24 };
                    let _ = DrawTextW(mem_dc, &mut wide, &mut text_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                    let _ = SelectObject(mem_dc, old_f);
                }

                if node.history.len() >= 2 {
                    let mut min_v = f32::MAX;
                    let mut max_v = f32::MIN;
                    for &val in &node.history {
                        if val < min_v { min_v = val; }
                        if val > max_v { max_v = val; }
                    }
                    let span = (max_v - min_v).max(1.0);
                    let pen = CreatePen(PS_SOLID, 2, COLORREF(pal.accent_primary.to_colorref()));
                    let old_pen = SelectObject(mem_dc, pen.into());
                    let chart_top = 26.0f32;
                    let chart_h = (h - 32).max(10) as f32;
                    let chart_w = (w - 20).max(20) as f32;
                    let n = node.history.len();
                    for (idx, &val) in node.history.iter().enumerate() {
                        let px = 10 + ((idx as f32 / (n - 1) as f32) * chart_w) as i32;
                        let norm = ((val - min_v) / span).clamp(0.0, 1.0);
                        let py = (chart_top + chart_h * (1.0 - norm)) as i32;
                        if idx == 0 {
                            let _ = MoveToEx(mem_dc, px, py, None);
                        } else {
                            let _ = LineTo(mem_dc, px, py);
                        }
                    }
                    let _ = SelectObject(mem_dc, old_pen);
                    let _ = DeleteObject(pen.into());
                }
            }

            let _ = windows::Win32::Graphics::Gdi::BitBlt(
                hdc,
                strip_rc.left,
                strip_rc.top,
                w,
                h,
                Some(mem_dc),
                0,
                0,
                windows::Win32::Graphics::Gdi::SRCCOPY,
            );
            let _ = SelectObject(mem_dc, old_bmp);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem_dc);
        }
    }

    pub fn handle_command(&mut self, wparam: WPARAM, state: &mut AppState) -> Option<UiActionResult> {
        let id = (wparam.0 & 0xFFFF) as u16;
        let notif = ((wparam.0 >> 16) & 0xFFFF) as u16;
        match (id, notif) {
            (IDC_BTN_SWITCH_GLASS, BN_CLICKED) => return Some(UiActionResult::SwitchToGlass),
            (IDC_BTN_POLARITY, BN_CLICKED) => return Some(UiActionResult::TogglePolarity),
            (IDC_BTN_POLL, BN_CLICKED) => return Some(UiActionResult::CyclePoll),
            (IDC_BTN_LANG, BN_CLICKED) => return Some(UiActionResult::CycleLang),
            (IDC_BTN_RESET, BN_CLICKED) => return Some(UiActionResult::ResetMinMax),
            (IDC_BTN_TRAY, BN_CLICKED) => return Some(UiActionResult::HideToTray),
            (IDC_COMBO_THEME, CBN_SELCHANGE) => {
                if let Some(combo) = self.combo_theme {
                    let sel = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None).0 };
                    if sel >= 0 {
                        let idx = sel as usize;
                        if idx < state.settings.custom_themes.len() {
                            state.settings.theme_id = state.settings.custom_themes[idx].id.clone();
                            state.save();
                            self.apply_theme_and_labels(state);
                            return Some(UiActionResult::Redraw);
                        } else if let Some(b_idx) = idx.checked_sub(state.settings.custom_themes.len())
                            && b_idx < THEMES.len()
                        {
                            state.settings.theme_id = THEMES[b_idx].id.to_string();
                            state.save();
                            self.apply_theme_and_labels(state);
                            return Some(UiActionResult::Redraw);
                        }
                    }
                }
            }
            _ => {}
        }
        None
    }

    pub fn handle_notify(&mut self, lparam: LPARAM, state: &mut AppState) -> Option<LRESULT> {
        if lparam.0 == 0 {
            return None;
        }
        let nmhdr = unsafe { &*(lparam.0 as *const windows::Win32::UI::Controls::NMHDR) };
        if Some(nmhdr.hwndFrom) == self.tree && nmhdr.code == TVN_SELCHANGEDW {
            let nmtv = unsafe { &*(lparam.0 as *const NMTREEVIEWW) };
            let idx = nmtv.itemNew.lParam.0 as isize;
            if idx < 0 {
                self.selected_group_id = None;
            } else if let Some(gid) = self.tree_group_ids.get(idx as usize) {
                self.selected_group_id = Some(gid.clone());
            }
            self.cached_rows.clear();
            self.sync_list_diff(state);
            return Some(LRESULT(0));
        }

        if Some(nmhdr.hwndFrom) == self.list && nmhdr.code == LVN_ITEMCHANGED {
            let nmlv = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
            if (nmlv.uChanged & LIST_VIEW_ITEM_FLAGS(LVIF_STATE)) != LIST_VIEW_ITEM_FLAGS(0)
                && (nmlv.uNewState & LVIS_SELECTED) != 0
            {
                if let Some(row) = self.cached_rows.get(nmlv.iItem as usize) {
                    if !row.sensor_id.starts_with("__grp__") {
                        state.selected_sensor_id = row.sensor_id.clone();
                        self.refresh(state);
                    }
                }
            }
            return Some(LRESULT(0));
        }

        if Some(nmhdr.hwndFrom) == self.list && nmhdr.code == NM_CUSTOMDRAW {
            let cd = unsafe { &mut *(lparam.0 as *mut NMLVCUSTOMDRAW) };
            let pal = state.resolved_palette();
            let base_bg = pal.window_bg_top.blend_over_opaque(pal.glass_card_mid);
            match cd.nmcd.dwDrawStage.0 {
                CDDS_PREPAINT => return Some(LRESULT(CDRF_NOTIFYITEMDRAW)),
                CDDS_ITEMPREPAINT => {
                    let row_idx = cd.nmcd.dwItemSpec;
                    let is_header = self
                        .cached_rows
                        .get(row_idx)
                        .map(|r| r.sensor_id.starts_with("__grp__"))
                        .unwrap_or(false);
                    if is_header {
                        cd.clrText = COLORREF(pal.accent_primary.to_colorref());
                        cd.clrTextBk = COLORREF(base_bg.blend_over_opaque(pal.grid_header_bg).to_colorref());
                    } else if row_idx % 2 == 1 {
                        cd.clrText = COLORREF(pal.primary_text.to_colorref());
                        cd.clrTextBk = COLORREF(base_bg.blend_over_opaque(pal.grid_alt_row).to_colorref());
                    } else {
                        cd.clrText = COLORREF(pal.primary_text.to_colorref());
                        cd.clrTextBk = COLORREF(base_bg.to_colorref());
                    }
                    let _ = std::mem::size_of::<NMCUSTOMDRAW>();
                    return Some(LRESULT(CDRF_NEWFONT));
                }
                _ => {}
            }
        }
        None
    }

    fn populate_theme_combo(&self, state: &AppState) {
        let Some(combo) = self.combo_theme else {
            return;
        };
        unsafe {
            let _ = SendMessageW(combo, 0x014B /* CB_RESETCONTENT */, None, None);
            let mut active_idx = 0usize;
            let mut cur_i = 0usize;
            for ct in &state.settings.custom_themes {
                if ct.id == state.settings.theme_id {
                    active_idx = cur_i;
                }
                let wide: Vec<u16> = format!("★ {}", ct.name).encode_utf16().chain(std::iter::once(0)).collect();
                let _ = SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(wide.as_ptr() as isize)));
                cur_i += 1;
            }
            for t in THEMES.iter() {
                if t.id == state.settings.theme_id {
                    active_idx = cur_i;
                }
                let wide: Vec<u16> = t.name(state.is_english).encode_utf16().chain(std::iter::once(0)).collect();
                let _ = SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(wide.as_ptr() as isize)));
                cur_i += 1;
            }
            let _ = SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(active_idx)), None);
        }
    }

    fn init_columns(&self, list: HWND, is_english: bool) {
        let s = ui_strings(is_english);
        let cols = [
            (s.col_sensor, 310, LVCFMT_LEFT),
            (s.col_current, 130, LVCFMT_RIGHT),
            (s.col_min, 120, LVCFMT_RIGHT),
            (s.col_max, 120, LVCFMT_RIGHT),
        ];
        for (i, (title, width, fmt)) in cols.iter().enumerate() {
            let mut wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let col = LVCOLUMNW {
                mask: LVCF_TEXT | LVCF_WIDTH | LVCF_FMT,
                fmt: *fmt,
                cx: *width,
                pszText: PWSTR(wide.as_mut_ptr()),
                ..Default::default()
            };
            unsafe {
                let _ = SendMessageW(list, LVM_INSERTCOLUMNW, Some(WPARAM(i)), Some(LPARAM(&col as *const _ as isize)));
            }
        }
    }

    fn update_column_headers(&self, list: HWND, is_english: bool) {
        let s = ui_strings(is_english);
        let titles = [s.col_sensor, s.col_current, s.col_min, s.col_max];
        for (i, title) in titles.iter().enumerate() {
            let mut wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let col = LVCOLUMNW {
                mask: LVCF_TEXT,
                pszText: PWSTR(wide.as_mut_ptr()),
                ..Default::default()
            };
            unsafe {
                // LVM_SETCOLUMNW = 0x1060
                let _ = SendMessageW(list, 0x1060, Some(WPARAM(i)), Some(LPARAM(&col as *const _ as isize)));
            }
        }
    }

    fn sync_tree(&mut self, state: &AppState) {
        let Some(tree_hwnd) = self.tree else {
            return;
        };
        unsafe {
            let _ = SendMessageW(tree_hwnd, TVM_DELETEALLITEMS, None, None);
        }
        self.tree_group_ids.clear();

        let all_label = tr(state.is_english, "Все датчики", "All Sensors");
        let root_item = insert_tree_node(tree_hwnd, TVI_ROOT, all_label, -1, true);
        for g in &state.telemetry.tree().roots {
            self.insert_group_recursive(tree_hwnd, root_item, g, state.is_english);
        }
        unsafe {
            let _ = SendMessageW(tree_hwnd, TVM_EXPAND, Some(WPARAM(TVE_EXPAND.0 as usize)), Some(LPARAM(root_item.0)));
        }
    }

    fn insert_group_recursive(&mut self, tree: HWND, parent: HTREEITEM, g: &SensorGroup, is_english: bool) {
        let idx = self.tree_group_ids.len() as isize;
        self.tree_group_ids.push(g.id.clone());
        let item = insert_tree_node(tree, parent, g.name(is_english), idx, true);
        for c in &g.children {
            self.insert_group_recursive(tree, item, c, is_english);
        }
    }

    /// Updates ONLY changed ListView cells to keep CPU usage near zero.
    fn sync_list_diff(&mut self, state: &AppState) {
        let Some(list) = self.list else {
            return;
        };
        let mut desired = Vec::with_capacity(64);
        let tree = state.telemetry.tree();
        for root in &tree.roots {
            collect_rows_for_selection(root, self.selected_group_id.as_deref(), state.is_english, &mut desired);
        }

        if desired.len() != self.cached_rows.len()
            || desired
                .iter()
                .zip(self.cached_rows.iter())
                .any(|(a, b)| a.sensor_id != b.sensor_id)
        {
            unsafe {
                let _ = SendMessageW(list, LVM_DELETEALLITEMS, None, None);
            }
            for (idx, row) in desired.iter().enumerate() {
                insert_list_row(list, idx as i32, row);
            }
            self.cached_rows = desired;
            return;
        }

        // Same row structure: update ONLY changed cells!
        for (idx, (new_r, old_r)) in desired.iter().zip(self.cached_rows.iter_mut()).enumerate() {
            if new_r.name != old_r.name {
                set_list_cell(list, idx as i32, 0, &new_r.name);
                old_r.name = new_r.name.clone();
            }
            if new_r.cur != old_r.cur {
                set_list_cell(list, idx as i32, 1, &new_r.cur);
                old_r.cur = new_r.cur.clone();
            }
            if new_r.min != old_r.min {
                set_list_cell(list, idx as i32, 2, &new_r.min);
                old_r.min = new_r.min.clone();
            }
            if new_r.max != old_r.max {
                set_list_cell(list, idx as i32, 3, &new_r.max);
                old_r.max = new_r.max.clone();
            }
        }
        let _ = HashMap::<(), ()>::new;
    }
}

pub enum UiActionResult {
    SwitchToGlass,
    TogglePolarity,
    CyclePoll,
    CycleLang,
    ResetMinMax,
    HideToTray,
    Redraw,
}

fn collect_rows_for_selection(
    g: &SensorGroup,
    selected_id: Option<&str>,
    is_english: bool,
    out: &mut Vec<CachedRow>,
) {
    let matches = selected_id.map(|id| id == g.id).unwrap_or(true);
    if matches {
        out.push(CachedRow {
            sensor_id: format!("__grp__{}", g.id),
            name: format!("[{}]", g.name(is_english)),
            cur: String::new(),
            min: String::new(),
            max: String::new(),
        });
        for s in &g.sensors {
            out.push(node_to_row(s, is_english));
        }
        for c in &g.children {
            collect_rows_for_selection(c, None, is_english, out);
        }
    } else {
        for c in &g.children {
            collect_rows_for_selection(c, selected_id, is_english, out);
        }
    }
}

fn node_to_row(s: &SensorNode, is_english: bool) -> CachedRow {
    if let Some(v) = &s.value {
        CachedRow {
            sensor_id: s.id.clone(),
            name: format!("  {}", s.name(is_english)),
            cur: v.format_current(is_english),
            min: v.format_min(is_english),
            max: v.format_max(is_english),
        }
    } else {
        CachedRow {
            sensor_id: s.id.clone(),
            name: format!("  {}", s.name(is_english)),
            cur: s.text_value.clone().unwrap_or_default(),
            min: String::new(),
            max: String::new(),
        }
    }
}

fn insert_tree_node(tree: HWND, parent: HTREEITEM, text: &str, param: isize, expand: bool) -> HTREEITEM {
    let mut wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let mut tvis = TVINSERTSTRUCTW::default();
    tvis.hParent = parent;
    tvis.hInsertAfter = TVI_LAST;
    tvis.Anonymous.item.mask = TVIF_TEXT | TVIF_PARAM;
    tvis.Anonymous.item.pszText = PWSTR(wide.as_mut_ptr());
    tvis.Anonymous.item.lParam = LPARAM(param);
    if expand {
        tvis.Anonymous.item.state = TVIS_EXPANDED;
        tvis.Anonymous.item.stateMask = TVIS_EXPANDED;
    }
    let res = unsafe { SendMessageW(tree, TVM_INSERTITEMW, None, Some(LPARAM(&tvis as *const _ as isize))) };
    HTREEITEM(res.0)
}

fn insert_list_row(list: HWND, idx: i32, row: &CachedRow) {
    let mut wide: Vec<u16> = row.name.encode_utf16().chain(std::iter::once(0)).collect();
    let item = LVITEMW {
        mask: LVIF_TEXT | LVIF_PARAM,
        iItem: idx,
        iSubItem: 0,
        pszText: PWSTR(wide.as_mut_ptr()),
        lParam: LPARAM(idx as isize),
        ..Default::default()
    };
    unsafe {
        let _ = SendMessageW(list, LVM_INSERTITEMW, None, Some(LPARAM(&item as *const _ as isize)));
    }
    if !row.cur.is_empty() {
        set_list_cell(list, idx, 1, &row.cur);
    }
    if !row.min.is_empty() {
        set_list_cell(list, idx, 2, &row.min);
    }
    if !row.max.is_empty() {
        set_list_cell(list, idx as i32, 3, &row.max);
    }
}

fn set_list_cell(list: HWND, idx: i32, subitem: i32, text: &str) {
    let mut wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let item = LVITEMW {
        iSubItem: subitem,
        pszText: PWSTR(wide.as_mut_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = SendMessageW(list, LVM_SETITEMTEXTW, Some(WPARAM(idx as usize)), Some(LPARAM(&item as *const _ as isize)));
    }
}

fn set_window_text(hwnd: Option<HWND>, text: &str) {
    let Some(h) = hwnd else {
        return;
    };
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowTextW(h, PCWSTR(wide.as_ptr()));
    }
}
