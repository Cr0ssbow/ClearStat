#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod glass_ui;
mod minimal_ui;
mod tray;

use app_state::{AppState, UiAction, to_core_subsystems};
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
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, FillRect, PAINTSTRUCT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::Controls::{
    ICC_LISTVIEW_CLASSES, ICC_TREEVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GetClientRect, GetMessageW, GetWindowRect, HICON, IDC_ARROW, IMAGE_ICON,
    IsIconic, KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadImageW, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, SetTimer,
    ShowWindow, TranslateMessage, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_ERASEBKGND,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NOTIFY, WM_PAINT, WM_SIZE,
    WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

const TIMER_TELEMETRY: usize = 1;
const TIMER_ANIMATION: usize = 2;
const ANIM_INTERVAL_MS: u32 = 33; // ~30 FPS
const SIZE_MINIMIZED: usize = 1;

const WM_APP_APPLY_MODE: u32 = WM_APP + 20;
const WM_APP_HIDE_TRAY: u32 = WM_APP + 21;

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

    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let class_name = w!("PcResourceMonitorMainWindow");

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
    let glass = if is_glass && !start_minimized {
        LiquidGlassUi::new(hwnd).ok()
    } else {
        None
    };
    let mut minimal = MinimalNativeUi::new(hwnd, hinstance.into());
    let mut tray = TrayManager::new(hwnd);

    if start_minimized {
        state.is_hidden_to_tray = true;
        state.telemetry.set_background_tray_mode(true);
    } else if state.settings.ui_mode == UiMode::Minimal {
        minimal.mount(&state);
    }
    tray.update(&state);

    let poll_ms = state.settings.poll_interval_ms as u32;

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
        let _ = SetTimer(Some(hwnd), TIMER_TELEMETRY, poll_ms, None);
        if is_glass && !start_minimized {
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
                if wparam.0 == TIMER_TELEMETRY {
                    let _ = app.state.telemetry.poll_now();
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
                    } else {
                        match app.state.settings.ui_mode {
                            UiMode::Minimal => app.minimal.refresh(&app.state),
                            UiMode::LiquidGlass => {
                                if !app.state.settings.weather_animation_enabled {
                                    render_glass(app);
                                }
                            }
                        }
                    }
                } else if wparam.0 == TIMER_ANIMATION {
                    if !app.state.is_hidden_to_tray
                        && app.state.settings.ui_mode == UiMode::LiquidGlass
                        && !unsafe { IsIconic(hwnd).as_bool() }
                    {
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
                let _ = KillTimer(Some(hwnd), TIMER_TELEMETRY);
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
        }
        UiAction::TogglePolarity => {
            app.state.settings.is_light_theme = !app.state.settings.is_light_theme;
            app.state.save();
        }
        UiAction::ToggleWeatherAnim => {
            app.state.settings.weather_animation_enabled =
                !app.state.settings.weather_animation_enabled;
            app.state.save();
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
            unsafe {
                let _ = SetTimer(Some(app.hwnd), TIMER_TELEMETRY, ms as u32, None);
            }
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
            app.state.telemetry.tree_mut().reset_all_min_max();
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
                unsafe {
                    let _ = SetTimer(Some(app.hwnd), TIMER_ANIMATION, ANIM_INTERVAL_MS, None);
                }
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
    match app.state.settings.ui_mode {
        UiMode::Minimal => app.minimal.mount(&app.state),
        UiMode::LiquidGlass => {
            unsafe {
                let _ = SetTimer(Some(app.hwnd), TIMER_ANIMATION, ANIM_INTERVAL_MS, None);
            }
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
