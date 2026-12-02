#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod glass_ui;
mod minimal_ui;
mod tray;

use app_state::{AppState, UiAction, WM_APP_TELEMETRY_READY, to_core_subsystems};
use glass_ui::LiquidGlassUi;
use hwmon_core::PollInterval;
use hwmon_themes::{UiMode, WindowRect};
use minimal_ui::{MinimalNativeUi, UiActionResult};
use std::cell::RefCell;
use std::mem::size_of;
use tray::{
    IDM_TRAY_EXIT, IDM_TRAY_LANG, IDM_TRAY_POLARITY, IDM_TRAY_RESET_MINMAX, IDM_TRAY_SHOW,
    IDM_TRAY_SWITCH_UI, TrayManager, WM_TRAY_ICON,
};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, FillRect, PAINTSTRUCT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::{
    ICC_LISTVIEW_CLASSES, ICC_TREEVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW,
    DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetClientRect, GetMessageW,
    GetWindowRect, HICON, IDC_ARROW, IMAGE_ICON, IsIconic, KillTimer, LR_DEFAULTCOLOR, LoadCursorW,
    LoadImageW, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, SW_HIDE, SW_RESTORE, SW_SHOW,
    SetForegroundWindow, SetTimer, ShowWindow, TranslateMessage, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NOTIFY, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

const TIMER_ANIMATION: usize = 2;
const ANIM_INTERVAL_MS: u32 = 50; // ~20 FPS low-CPU ambient loop
const SIZE_MINIMIZED: usize = 1;

const WM_APP_APPLY_MODE: u32 = WM_APP + 20;
const WM_APP_HIDE_TRAY: u32 = WM_APP + 21;
const WM_APP_ACTIVATE_EXISTING: u32 = WM_APP + 25;
const WM_APP_IMPORT_THEME: u32 = WM_APP + 26;
const WM_APP_EXPORT_THEME: u32 = WM_APP + 27;
const WM_APP_PICK_BG_IMAGE: u32 = WM_APP + 28;

struct AppRuntime {
    hwnd: HWND,
    state: AppState,
    glass: Option<LiquidGlassUi>,
    minimal: MinimalNativeUi,
    tray: TrayManager,
    needs_tray_trim: bool,
}

impl AppRuntime {
    fn ensure_glass(&mut self) -> Option<&mut LiquidGlassUi> {
        if self.glass.is_none() {
            self.glass = LiquidGlassUi::new(self.hwnd).ok();
        }
        self.glass.as_mut()
    }
}

thread_local! {
    static APP: RefCell<Option<AppRuntime>> = const { RefCell::new(None) };
}

/// Safely mutates `AppRuntime` via `try_borrow_mut` so synchronous Win32 re-entrant
/// notifications (`WM_NOTIFY`, `WM_SIZE`, `WM_ERASEBKGND`) never panic on `RefCell`.
fn with_app_mut<R>(f: impl FnOnce(&mut AppRuntime) -> R) -> Option<R> {
    APP.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return None;
        };
        borrow.as_mut().map(f)
    })
}

fn with_app<R>(f: impl FnOnce(&AppRuntime) -> R) -> Option<R> {
    APP.with(|cell| {
        let Ok(borrow) = cell.try_borrow() else {
            return None;
        };
        borrow.as_ref().map(f)
    })
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TREEVIEW_CLASSES | ICC_LISTVIEW_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
    }

    let class_name = w!("PcResourceMonitorMainWindow");

    // Single-instance guard: if already running, restore/focus the existing window and exit cleanly.
    let single_mutex = unsafe {
        CreateMutexW(
            None,
            false,
            w!("Local\\PcResourceMonitor_SingleInstance_Mutex_v1"),
        )
        .ok()
    };
    if unsafe { GetLastError() == ERROR_ALREADY_EXISTS } {
        if let Ok(existing) = unsafe { FindWindowW(class_name, PCWSTR::null()) }
            && !existing.0.is_null()
        {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(
                    Some(existing),
                    WM_APP_ACTIVATE_EXISTING,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        if let Some(m) = single_mutex {
            unsafe {
                let _ = CloseHandle(m);
            }
        }
        unsafe {
            CoUninitialize();
        }
        return;
    }

    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };

    let app_icon = unsafe {
        LoadImageW(
            Some(hinstance.into()),
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            32,
            32,
            LR_DEFAULTCOLOR,
        )
        .ok()
        .map(|h| HICON(h.0))
        .unwrap_or_default()
    };
    let app_icon_sm = unsafe {
        LoadImageW(
            Some(hinstance.into()),
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            16,
            16,
            LR_DEFAULTCOLOR,
        )
        .ok()
        .map(|h| HICON(h.0))
        .unwrap_or(app_icon)
    };

    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        hIcon: app_icon,
        hIconSm: app_icon_sm,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }

    let start_minimized = std::env::args().any(|a| a == "--minimized" || a == "--tray");
    let mut state = AppState::new();
    let (wx, wy, ww, wh) = if let Some(r) = state.settings.window_rect {
        (r.x, r.y, r.width, r.height)
    } else {
        (CW_USEDEFAULT, CW_USEDEFAULT, 1140, 740)
    };

    let init_style = if start_minimized {
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN
    } else {
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE
    };

    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            class_name,
            w!("PC Resource Monitor"),
            init_style,
            wx,
            wy,
            ww,
            wh,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .expect("CreateWindowExW failed");

    let is_glass = state.settings.ui_mode == UiMode::LiquidGlass;
    sync_window_chrome(hwnd, &state);
    let glass = if is_glass && !start_minimized {
        LiquidGlassUi::new(hwnd).ok()
    } else {
        None
    };
    let mut minimal = MinimalNativeUi::new(hwnd, hinstance.into());
    let mut tray = TrayManager::new(hwnd);

    if start_minimized {
        state.is_hidden_to_tray = true;
    } else if state.settings.ui_mode == UiMode::Minimal {
        minimal.mount(&state);
    }
    tray.update(&state);
    state.start_background_telemetry(hwnd);

    let anim_on = is_glass && !start_minimized && state.settings.weather_animation_enabled;

    APP.with(|cell| {
        *cell.borrow_mut() = Some(AppRuntime {
            hwnd,
            state,
            glass,
            minimal,
            tray,
            needs_tray_trim: false,
        });
    });

    unsafe {
        if anim_on {
            let _ = SetTimer(Some(hwnd), TIMER_ANIMATION, ANIM_INTERVAL_MS, None);
        }
        if !start_minimized {
            let _ = ShowWindow(hwnd, SW_SHOW);
        } else {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
    }
    if let Some(m) = single_mutex {
        unsafe {
            let _ = CloseHandle(m);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            with_app_mut(|app| {
                if wparam.0 == TIMER_ANIMATION
                    && !app.state.is_hidden_to_tray
                    && app.state.settings.ui_mode == UiMode::LiquidGlass
                    && app.state.settings.weather_animation_enabled
                    && !unsafe { IsIconic(hwnd).as_bool() }
                {
                    render_glass(app);
                }
            });
            LRESULT(0)
        }
        WM_APP_TELEMETRY_READY => {
            with_app_mut(|app| {
                if app.state.telemetry.pull_latest() {
                    app.tray.update(&app.state);
                    if app.state.is_hidden_to_tray {
                        if app.needs_tray_trim {
                            app.needs_tray_trim = false;
                            unsafe {
                                let _ = SetProcessWorkingSetSize(
                                    GetCurrentProcess(),
                                    usize::MAX,
                                    usize::MAX,
                                );
                            }
                        }
                    } else if !unsafe { IsIconic(hwnd).as_bool() } {
                        match app.state.settings.ui_mode {
                            UiMode::Minimal => app.minimal.refresh(&app.state),
                            UiMode::LiquidGlass => {
                                if !app.state.settings.weather_animation_enabled {
                                    render_glass(app);
                                }
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_ACTIVATE_EXISTING => {
            with_app_mut(|app| {
                if app.state.is_hidden_to_tray {
                    restore_from_tray_inner(app);
                } else {
                    unsafe {
                        if IsIconic(hwnd).as_bool() {
                            let _ = ShowWindow(hwnd, SW_RESTORE);
                        } else {
                            let _ = ShowWindow(hwnd, SW_SHOW);
                        }
                        let _ = SetForegroundWindow(hwnd);
                    }
                    sync_anim_timer(app);
                    if app.state.settings.ui_mode == UiMode::LiquidGlass {
                        render_glass(app);
                    }
                }
            });
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            let handled = with_app(|app| {
                if app.state.settings.ui_mode == UiMode::LiquidGlass {
                    return true;
                }
                if let Some(brush) = app.minimal.bg_brush() {
                    let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
                    let mut rc = RECT::default();
                    unsafe {
                        let _ = GetClientRect(hwnd, &mut rc);
                        let _ = FillRect(hdc, &rc, brush);
                    }
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if handled {
                LRESULT(1)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_PAINT => {
            let is_glass = with_app(|a| a.state.settings.ui_mode == UiMode::LiquidGlass)
                .unwrap_or(false);
            if is_glass {
                let mut ps = PAINTSTRUCT::default();
                unsafe {
                    let _ = BeginPaint(hwnd, &mut ps);
                }
                with_app_mut(|app| {
                    if !app.state.is_hidden_to_tray {
                        render_glass(app);
                    }
                });
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
                LRESULT(0)
            } else {
                let mut ps = PAINTSTRUCT::default();
                let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
                with_app(|app| {
                    if let Some(brush) = app.minimal.bg_brush() {
                        let mut rc = RECT::default();
                        unsafe {
                            let _ = GetClientRect(hwnd, &mut rc);
                            let _ = FillRect(hdc, &rc, brush);
                        }
                    }
                    app.minimal.paint_sparkline(hdc, &app.state);
                });
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
                LRESULT(0)
            }
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_app_mut(|app| {
                if wparam.0 == SIZE_MINIMIZED && app.state.settings.minimize_to_tray {
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_APP_HIDE_TRAY, WPARAM(0), LPARAM(0));
                    }
                    return;
                }
                match app.state.settings.ui_mode {
                    UiMode::LiquidGlass => {
                        if !app.state.is_hidden_to_tray {
                            if let Some(g) = app.ensure_glass() {
                                g.resize(w, h);
                            }
                        }
                    }
                    UiMode::Minimal => app.minimal.layout(),
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (px, py) = client_coords_dips(hwnd, lparam);
            with_app_mut(|app| {
                if app.state.settings.ui_mode == UiMode::LiquidGlass {
                    let new_hov = app.state.hits.iter().rposition(|h| h.contains(px, py));
                    if new_hov != app.state.hovered_hit {
                        app.state.hovered_hit = new_hov;
                        if !app.state.settings.weather_animation_enabled {
                            render_glass(app);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (px, py) = client_coords_dips(hwnd, lparam);
            with_app_mut(|app| {
                if app.state.settings.ui_mode == UiMode::LiquidGlass {
                    if let Some(hit) = app.state.hits.iter().rev().find(|h| h.contains(px, py)).cloned() {
                        apply_action(app, hit.action);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_app_mut(|app| {
                if app.state.settings.ui_mode == UiMode::LiquidGlass {
                    let step = -(delta / 120.0) * 48.0;
                    app.state.scroll_y =
                        (app.state.scroll_y + step).clamp(0.0, app.state.max_scroll_y);
                    render_glass(app);
                }
            });
            LRESULT(0)
        }
        WM_APP_APPLY_MODE => {
            let mode = if wparam.0 == 0 {
                UiMode::Minimal
            } else {
                UiMode::LiquidGlass
            };
            with_app_mut(|app| {
                if app.state.settings.ui_mode != mode {
                    app.state.settings.ui_mode = mode;
                    app.state.save();
                }
                switch_ui_mode_inner(app, mode);
            });
            LRESULT(0)
        }
        WM_APP_HIDE_TRAY => {
            with_app_mut(|app| {
                hide_to_tray_inner(app);
            });
            LRESULT(0)
        }
        WM_APP_IMPORT_THEME => {
            let is_en = with_app(|a| a.state.is_english).unwrap_or(false);
            let title = hwmon_themes::tr(is_en, "Импортировать тему", "Import Theme");
            let filter: Vec<u16> = "Theme JSON (*.json;*.hwmontheme)\0*.json;*.hwmontheme\0All Files (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();
            if let Some(path) = open_file_dialog_w(hwnd, title, &filter)
                && let Ok(raw) = std::fs::read_to_string(&path)
            {
                with_app_mut(|app| {
                    if app.state.import_custom_theme_json(&raw).is_ok() {
                        sync_window_chrome(app.hwnd, &app.state);
                        if app.state.settings.ui_mode == UiMode::LiquidGlass && !app.state.is_hidden_to_tray {
                            render_glass(app);
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_APP_EXPORT_THEME => {
            let payload = with_app_mut(|app| {
                let target_id = app.state.pending_export_theme_id.take();
                let res = app.state.export_theme_json(target_id.as_deref());
                (app.state.is_english, res)
            });
            if let Some((is_en, Some((default_name, json)))) = payload {
                let title = hwmon_themes::tr(is_en, "Экспортировать тему", "Export Theme");
                let filter: Vec<u16> = "Theme JSON (*.hwmontheme.json;*.json)\0*.json\0All Files (*.*)\0*.*\0\0"
                    .encode_utf16()
                    .collect();
                if let Some(path) = save_file_dialog_w(hwnd, title, &filter, &default_name) {
                    let _ = std::fs::write(path, json);
                }
            }
            LRESULT(0)
        }
        WM_APP_PICK_BG_IMAGE => {
            let is_en = with_app(|a| a.state.is_english).unwrap_or(false);
            let title = hwmon_themes::tr(is_en, "Выбрать фоновое изображение", "Choose Background Image");
            let filter: Vec<u16> = "Images (*.png;*.jpg;*.jpeg;*.bmp;*.webp)\0*.png;*.jpg;*.jpeg;*.bmp;*.webp;*.gif\0All Files (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();
            if let Some(path) = open_file_dialog_w(hwnd, title, &filter) {
                with_app_mut(|app| {
                    app.state.set_background_image(Some(path));
                    if app.state.settings.ui_mode == UiMode::LiquidGlass && !app.state.is_hidden_to_tray {
                        render_glass(app);
                    }
                });
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u32;
            with_app_mut(|app| match id {
                IDM_TRAY_SHOW => restore_from_tray_inner(app),
                IDM_TRAY_SWITCH_UI => {
                    let next = if app.state.settings.ui_mode == UiMode::LiquidGlass {
                        UiMode::Minimal
                    } else {
                        UiMode::LiquidGlass
                    };
                    apply_action(app, UiAction::SetUiMode(next));
                }
                IDM_TRAY_POLARITY => apply_action(app, UiAction::TogglePolarity),
                IDM_TRAY_LANG => apply_action(app, UiAction::CycleLanguage),
                IDM_TRAY_RESET_MINMAX => apply_action(app, UiAction::ResetMinMax),
                IDM_TRAY_EXIT => {
                    save_window_rect(app);
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                _ => {
                    if app.state.settings.ui_mode == UiMode::Minimal {
                        if let Some(res) = app.minimal.handle_command(wparam, &mut app.state) {
                            match res {
                                UiActionResult::SwitchToGlass => {
                                    apply_action(app, UiAction::SetUiMode(UiMode::LiquidGlass))
                                }
                                UiActionResult::TogglePolarity => {
                                    apply_action(app, UiAction::TogglePolarity)
                                }
                                UiActionResult::CyclePoll => {
                                    let next = match app.state.settings.poll_interval_ms {
                                        500 => 1000,
                                        1000 => 2000,
                                        _ => 500,
                                    };
                                    apply_action(app, UiAction::SetPollInterval(next));
                                }
                                UiActionResult::CycleLang => {
                                    apply_action(app, UiAction::CycleLanguage)
                                }
                                UiActionResult::ResetMinMax => {
                                    apply_action(app, UiAction::ResetMinMax)
                                }
                                UiActionResult::HideToTray => {
                                    unsafe {
                                        let _ = PostMessageW(
                                            Some(hwnd),
                                            WM_APP_HIDE_TRAY,
                                            WPARAM(0),
                                            LPARAM(0),
                                        );
                                    }
                                }
                                UiActionResult::Redraw => app.minimal.refresh(&app.state),
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_NOTIFY => {
            let handled = with_app_mut(|app| {
                if app.state.settings.ui_mode == UiMode::Minimal {
                    app.minimal.handle_notify(lparam, &mut app.state)
                } else {
                    None
                }
            })
            .flatten();
            handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
        WM_TRAY_ICON => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            match mouse_msg {
                WM_LBUTTONDBLCLK => {
                    with_app_mut(|app| restore_from_tray_inner(app));
                }
                0x0205 /* WM_RBUTTONUP */ => {
                    // Build menu while holding borrow, then release borrow BEFORE modal TrackPopupMenu!
                    let menu_opt = with_app(|app| app.tray.build_context_menu(&app.state)).flatten();
                    if let Some(menu) = menu_opt {
                        TrayManager::track_and_destroy_menu(hwnd, menu);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let should_hide = with_app_mut(|app| {
                save_window_rect(app);
                if app.state.settings.minimize_to_tray {
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_APP_HIDE_TRAY, WPARAM(0), LPARAM(0));
                    }
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if should_hide {
                LRESULT(0)
            } else {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
        }
        WM_DESTROY => {
            APP.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut() {
                    if let Some(mut app) = borrow.take() {
                        save_window_rect(&mut app);
                        app.minimal.unmount();
                        app.glass = None;
                    }
                }
            });
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ANIMATION);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn client_coords_dips(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    let px = (lparam.0 & 0xFFFF) as i16 as f32;
    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
    let scale = if dpi > 0.0 { 96.0 / dpi } else { 1.0 };
    (px * scale, py * scale)
}

fn apply_action(app: &mut AppRuntime, action: UiAction) {
    match action {
        UiAction::ToggleSidebar => app.state.sidebar_collapsed = !app.state.sidebar_collapsed,
        UiAction::SelectPage(p) => {
            app.state.active_page = p;
            app.state.scroll_y = 0.0;
        }
        UiAction::SelectTheme(id) => {
            app.state.settings.theme_id = id;
            app.state.save();
            sync_window_chrome(app.hwnd, &app.state);
        }
        UiAction::TogglePolarity => {
            app.state.settings.is_light_theme = !app.state.settings.is_light_theme;
            app.state.save();
            sync_window_chrome(app.hwnd, &app.state);
        }
        UiAction::ToggleWeatherAnim => {
            app.state.settings.weather_animation_enabled =
                !app.state.settings.weather_animation_enabled;
            app.state.save();
            sync_anim_timer(app);
        }
        UiAction::CycleLanguage => {
            let next = app.state.settings.language.cycle();
            app.state.set_language(next);
        }
        UiAction::SetLanguage(pref) => app.state.set_language(pref),
        UiAction::SetUiMode(mode) => {
            if app.state.settings.ui_mode != mode {
                let mode_arg = match mode {
                    UiMode::Minimal => 0,
                    UiMode::LiquidGlass => 1,
                };
                // Defer actual child-window creation/destruction out of active WM_COMMAND / WM_LBUTTONDOWN.
                unsafe {
                    let _ = PostMessageW(
                        Some(app.hwnd),
                        WM_APP_APPLY_MODE,
                        WPARAM(mode_arg),
                        LPARAM(0),
                    );
                }
                return;
            }
        }
        UiAction::SetPollInterval(ms) => {
            app.state.settings.poll_interval_ms = ms;
            app.state
                .telemetry
                .set_poll_interval(PollInterval::from_ms(ms));
            app.state.save();
        }
        UiAction::ToggleMinimizeToTray => {
            app.state.settings.minimize_to_tray = !app.state.settings.minimize_to_tray;
            app.state.save();
        }
        UiAction::ToggleSubsystem(key) => {
            let s = &mut app.state.settings.subsystems;
            match key {
                "cpu" => s.cpu = !s.cpu,
                "memory" => s.memory = !s.memory,
                "gpu" => s.gpu = !s.gpu,
                "storage" => s.storage = !s.storage,
                "network" => s.network = !s.network,
                "battery" => s.battery = !s.battery,
                _ => {}
            }
            let flags = to_core_subsystems(s);
            app.state.telemetry.set_subsystems(flags);
            app.state.save();
        }
        UiAction::ToggleTrayPin(id) => {
            app.state.toggle_tray_pin(&id);
            app.tray.update(&app.state);
        }
        UiAction::ResetMinMax => {
            app.state.telemetry.reset_all_min_max();
        }
        UiAction::HideToTray => {
            unsafe {
                let _ = PostMessageW(Some(app.hwnd), WM_APP_HIDE_TRAY, WPARAM(0), LPARAM(0));
            }
            return;
        }
        UiAction::SelectSensor(id) => {
            if let Some(gid) = id.strip_prefix("__toggle__") {
                app.state.toggle_group_collapse(gid);
            } else {
                app.state.selected_sensor_id = id;
            }
        }
        UiAction::ToggleOverviewEditor => {
            app.state.overview_edit_mode = !app.state.overview_edit_mode;
        }
        UiAction::ToggleOverviewParam(key) => {
            app.state.toggle_overview_param(key);
        }
        UiAction::ToggleOverviewCustomSensor(id) => {
            app.state.toggle_overview_custom_sensor(&id);
        }
        UiAction::ResetOverviewDefaults => {
            app.state.reset_overview_defaults();
        }
        UiAction::SetPeripheralTransport(dev_id, mode) => {
            app.state.set_peripheral_transport(&dev_id, mode);
            app.tray.update(&app.state);
        }
        UiAction::RefreshPeripherals => {
            app.state.telemetry.force_refresh_peripherals();
            app.tray.update(&app.state);
        }
        UiAction::CreateCustomTheme => {
            let _ = app.state.create_custom_theme();
            sync_window_chrome(app.hwnd, &app.state);
        }
        UiAction::DeleteCustomTheme(id) => {
            app.state.delete_custom_theme(&id);
            sync_window_chrome(app.hwnd, &app.state);
        }
        UiAction::ToggleThemeEditor(id) => {
            if app.state.theme_editor_id.as_deref() == Some(id.as_str()) {
                app.state.theme_editor_id = None;
            } else {
                app.state.theme_editor_id = Some(id);
            }
        }
        UiAction::ImportThemeDialog => {
            unsafe {
                let _ = PostMessageW(Some(app.hwnd), WM_APP_IMPORT_THEME, WPARAM(0), LPARAM(0));
            }
            return;
        }
        UiAction::ExportThemeDialog(id) => {
            app.state.pending_export_theme_id = id;
            unsafe {
                let _ = PostMessageW(Some(app.hwnd), WM_APP_EXPORT_THEME, WPARAM(0), LPARAM(0));
            }
            return;
        }
        UiAction::PickBackgroundImageDialog => {
            unsafe {
                let _ = PostMessageW(Some(app.hwnd), WM_APP_PICK_BG_IMAGE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        UiAction::ClearBackgroundImage => {
            app.state.set_background_image(None);
        }
        UiAction::SetBackgroundOpacity(pct) => {
            app.state.set_background_opacity(pct);
        }
        UiAction::SetCustomThemeAccent(id, hex) => {
            app.state.update_custom_theme(&id, |ct| {
                ct.accent_primary = hex;
            });
            sync_window_chrome(app.hwnd, &app.state);
        }
        UiAction::SetCustomThemeBg(id, hex) => {
            let is_light = hwmon_themes::parse_hex_color(&hex)
                .map(|c| (0.299 * c.r as f32 + 0.587 * c.g as f32 + 0.114 * c.b as f32) > 140.0)
                .unwrap_or(app.state.settings.is_light_theme);
            app.state.settings.is_light_theme = is_light;
            app.state.update_custom_theme(&id, |ct| {
                ct.background_color = hex;
                ct.is_light = is_light;
            });
            sync_window_chrome(app.hwnd, &app.state);
        }
        UiAction::SetCustomThemeWeather(id, effect) => {
            app.state.set_custom_weather(&id, effect);
        }
        UiAction::SetCustomThemeOpacity(id, op) => {
            app.state.update_custom_theme(&id, |ct| {
                ct.card_opacity = op;
            });
        }
        UiAction::CycleCustomThemeName(id) => {
            app.state.cycle_custom_theme_name(&id);
        }
        UiAction::ToggleStartup => {
            app.state.toggle_windows_startup();
        }
        UiAction::SetSensorsStarredTab(starred) => {
            app.state.sensors_starred_only = starred;
            app.state.scroll_y = 0.0;
        }
    }

    if !app.state.is_hidden_to_tray {
        match app.state.settings.ui_mode {
            UiMode::LiquidGlass => render_glass(app),
            UiMode::Minimal => app.minimal.refresh(&app.state),
        }
    }
}

fn render_glass(app: &mut AppRuntime) {
    let mut glass = app.glass.take();
    if glass.is_none() {
        glass = LiquidGlassUi::new(app.hwnd).ok();
    }
    if let Some(g) = &mut glass {
        g.render(&mut app.state);
    }
    app.glass = glass;
}

fn sync_window_chrome(hwnd: HWND, state: &AppState) {
    let dark_mode: i32 = if state.settings.is_light_theme { 0 } else { 1 };
    let pal = state.resolved_palette();
    let caption_col = COLORREF(pal.window_bg_top.to_colorref());
    let text_col = COLORREF(pal.primary_text.to_colorref());
    let border_col = COLORREF(pal.control_border.to_colorref());

    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_mode as *const i32 as *const _,
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            &caption_col as *const COLORREF as *const _,
            size_of::<COLORREF>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            &text_col as *const COLORREF as *const _,
            size_of::<COLORREF>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_col as *const COLORREF as *const _,
            size_of::<COLORREF>() as u32,
        );
    }
}

fn open_file_dialog_w(hwnd: HWND, title: &str, filter_utf16: &[u16]) -> Option<String> {
    let mut path_buf = [0u16; 1024];
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter_utf16.as_ptr()),
        lpstrFile: windows::core::PWSTR(path_buf.as_mut_ptr()),
        nMaxFile: path_buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut ofn).as_bool() } {
        let end = path_buf.iter().position(|&c| c == 0).unwrap_or(path_buf.len());
        Some(String::from_utf16_lossy(&path_buf[..end]))
    } else {
        None
    }
}

fn save_file_dialog_w(
    hwnd: HWND,
    title: &str,
    filter_utf16: &[u16],
    default_name: &str,
) -> Option<String> {
    let mut path_buf = [0u16; 1024];
    for (i, ch) in default_name.encode_utf16().take(path_buf.len() - 1).enumerate() {
        path_buf[i] = ch;
    }
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let def_ext = w!("json");
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter_utf16.as_ptr()),
        lpstrFile: windows::core::PWSTR(path_buf.as_mut_ptr()),
        nMaxFile: path_buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        lpstrDefExt: def_ext,
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut ofn).as_bool() } {
        let end = path_buf.iter().position(|&c| c == 0).unwrap_or(path_buf.len());
        Some(String::from_utf16_lossy(&path_buf[..end]))
    } else {
        None
    }
}

fn sync_anim_timer(app: &AppRuntime) {
    let want = !app.state.is_hidden_to_tray
        && app.state.settings.ui_mode == UiMode::LiquidGlass
        && app.state.settings.weather_animation_enabled;
    unsafe {
        if want {
            let _ = SetTimer(Some(app.hwnd), TIMER_ANIMATION, ANIM_INTERVAL_MS, None);
        } else {
            let _ = KillTimer(Some(app.hwnd), TIMER_ANIMATION);
        }
    }
}

fn switch_ui_mode_inner(app: &mut AppRuntime, mode: UiMode) {
    match mode {
        UiMode::Minimal => {
            unsafe {
                let _ = KillTimer(Some(app.hwnd), TIMER_ANIMATION);
            }
            app.glass = None;
            if !app.state.is_hidden_to_tray {
                app.minimal.mount(&app.state);
            }
        }
        UiMode::LiquidGlass => {
            app.minimal.unmount();
            if !app.state.is_hidden_to_tray {
                sync_anim_timer(app);
                render_glass(app);
            }
        }
    }
}

fn hide_to_tray_inner(app: &mut AppRuntime) {
    app.state.is_hidden_to_tray = true;
    app.needs_tray_trim = true;
    unsafe {
        let _ = KillTimer(Some(app.hwnd), TIMER_ANIMATION);
        let _ = ShowWindow(app.hwnd, SW_HIDE);
    }
    app.glass = None;
    app.minimal.unmount();
    app.state.telemetry.set_background_tray_mode(true);
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

fn restore_from_tray_inner(app: &mut AppRuntime) {
    app.state.is_hidden_to_tray = false;
    app.needs_tray_trim = false;
    app.state.telemetry.set_background_tray_mode(false);
    unsafe {
        let _ = ShowWindow(app.hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(app.hwnd);
    }
    sync_window_chrome(app.hwnd, &app.state);
    match app.state.settings.ui_mode {
        UiMode::Minimal => app.minimal.mount(&app.state),
        UiMode::LiquidGlass => {
            sync_anim_timer(app);
            render_glass(app);
        }
    }
}

fn save_window_rect(app: &mut AppRuntime) {
    if app.state.is_hidden_to_tray {
        return;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(app.hwnd, &mut rc) }.is_ok() {
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w >= 400 && h >= 300 {
            app.state.settings.window_rect = Some(WindowRect {
                x: rc.left,
                y: rc.top,
                width: w,
                height: h,
            });
            app.state.save();
        }
    }
}
