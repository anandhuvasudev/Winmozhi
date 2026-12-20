pub mod layout;
pub mod renderer;

use crossbeam_channel::{unbounded, Receiver, Sender};
use layout::{compute_clamped_popup_rect, logical_popup_height_for_font, MonitorBounds};
use renderer::PopupRenderer;
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use winmozhi_core::LocalPreferences;
use winmozhi_hooks::{get_caret_position, get_cursor_position};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    CW_USEDEFAULT, GWLP_USERDATA, GWL_EXSTYLE, HWND_TOPMOST, LWA_ALPHA, MSG, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WM_APP, WM_DESTROY, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_QUIT, WM_SETTINGCHANGE, WM_THEMECHANGED, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{s, w};

const WM_APP_SYNC: u32 = WM_APP + 1;
const WM_APP_STOP: u32 = WM_APP + 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
const MA_NOACTIVATE: isize = 3;
// Keep resources warm during normal typing and short pauses.
const IDLE_RELEASE_TIMER: usize = 1;
const IDLE_RELEASE_MS: u32 = 60_000;


#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attribute: u32,
    data: *mut std::ffi::c_void,
    size_of_data: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PopupCommand {
    Show {
        epoch: u64,
        generation: u64,
        manglish: String,
        suggestions: Vec<String>,
        selected_index: usize,
    },
    Hide,
    UpdatePreferences(LocalPreferences),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopupEvent {
    ItemClicked { index: usize, word: String, epoch: u64, generation: u64 },
}

pub struct PopupController {
    hwnd: Arc<AtomicIsize>,
    cmd_tx: Sender<PopupCommand>,
    event_rx: Receiver<PopupEvent>,
    thread_handle: Option<JoinHandle<()>>,
}

impl PopupController {
    pub fn start(initial_prefs: LocalPreferences) -> Self {
        let (cmd_tx, cmd_rx) = unbounded();
        let (event_tx, event_rx) = unbounded();
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let hwnd_clone = Arc::clone(&hwnd_slot);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();

        let handle = thread::Builder::new()
            .name("winmozhi-popup-ui".to_string())
            .spawn(move || {
                run_popup_window_loop(initial_prefs, cmd_rx, event_tx, hwnd_clone, ready_tx);
            })
            .expect("Failed to spawn popup UI thread");

        let _ = ready_rx.recv();

        Self {
            hwnd: hwnd_slot,
            cmd_tx,
            event_rx,
            thread_handle: Some(handle),
        }
    }

    pub fn send(&self, cmd: PopupCommand) {
        let _ = self.cmd_tx.send(cmd);
        let raw = self.hwnd.load(Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_SYNC, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn window_handle(&self) -> usize {
        self.hwnd.load(Ordering::Acquire) as usize
    }

    pub fn event_receiver(&self) -> &Receiver<PopupEvent> {
        &self.event_rx
    }

    pub fn shutdown(&mut self) {
        let raw = self.hwnd.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_STOP, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(h) = self.thread_handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for PopupController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct WindowState {
    hwnd: HWND,
    cmd_rx: Receiver<PopupCommand>,
    event_tx: Sender<PopupEvent>,
    renderer: PopupRenderer,
    prefs: LocalPreferences,
    dark_theme: bool,
    supports_acrylic: bool,
    backdrop_initialized: bool,
    epoch: u64,
    generation: u64,
    manglish: String,
    suggestions: Vec<String>,
    selected_index: usize,
    hover_index: Option<usize>,
    is_visible: bool,
    is_anchored: bool,
    anchor_x: i32,
    anchor_y: i32,
    scale_factor: f64,
    work_area: MonitorBounds,
    tracking_mouse: bool,
    hidden_since: Option<Instant>,
}

/// Read the Windows app theme, rather than the taskbar/system theme.
pub fn system_uses_dark_theme() -> bool {
    windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| key.get_u32("AppsUseLightTheme"))
        .map(|light| light == 0)
        .unwrap_or(false)
}

fn apply_backdrop_theme(hwnd: HWND, bg_hex: &str) {
    let c = layout::parse_hex_color(bg_hex, (0.11, 0.11, 0.11));
    let luma = 0.299 * c.r + 0.587 * c.g + 0.114 * c.b;
    let dark: i32 = if luma < 0.5 { 1 } else { 0 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Applies DWM Acrylic blur via SetWindowCompositionAttribute so translucency stays
/// active even though the popup uses WS_EX_NOACTIVATE.
fn apply_acrylic_backdrop(hwnd: HWND, prefs: &LocalPreferences) -> bool {
    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

    let c = layout::parse_hex_color(&prefs.popup_background_color, (0.11, 0.11, 0.11));
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    // Alpha must be 1..=245; 0 disables acrylic and 255 turns solid opaque
    let a = (prefs.popup_opacity.clamp(0.1, 0.96) * 255.0)
        .round()
        .clamp(1.0, 245.0) as u32;
    let gradient_color = (a << 24) | (b << 16) | (g << 8) | r;

    unsafe {
        let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else {
            return false;
        };
        let Some(proc_fn) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else {
            return false;
        };
        let set_wca: unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32 =
            std::mem::transmute(proc_fn);

        let mut policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: 2, // Use GradientColor as Acrylic tint
            gradient_color,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attribute: WCA_ACCENT_POLICY,
            data: (&mut policy as *mut AccentPolicy).cast(),
            size_of_data: std::mem::size_of::<AccentPolicy>(),
        };
        set_wca(hwnd, &mut data) != 0
    }
}

fn run_popup_window_loop(
    initial_prefs: LocalPreferences,
    cmd_rx: Receiver<PopupCommand>,
    event_tx: Sender<PopupEvent>,
    hwnd_slot: Arc<AtomicIsize>,
    ready_tx: std::sync::mpsc::Sender<()>,
) {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name = w!("WinmozhiPopupClass");

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(popup_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            w!("WinmozhiPopup"),
            WS_POPUP,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            190,
            120,
            None,
            None,
            Some(hinstance),
            None,
        )
        .expect("Failed to create popup HWND");

        let dark_theme = system_uses_dark_theme();
        let effective_prefs = initial_prefs.resolved_popup_colors(dark_theme);
        let renderer = PopupRenderer::new(false, effective_prefs)
            .expect("Failed to construct popup renderer");

        let state = Box::new(RefCell::new(WindowState {
            hwnd,
            cmd_rx,
            event_tx,
            renderer,
            prefs: initial_prefs,
            dark_theme,
            supports_acrylic: false,
            backdrop_initialized: false,
            epoch: 0,
            generation: 0,
            manglish: String::new(),
            suggestions: Vec::new(),
            selected_index: 0,
            hover_index: None,
            is_visible: false,
            is_anchored: false,
            anchor_x: 0,
            anchor_y: 0,
            scale_factor: 1.0,
            work_area: MonitorBounds {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            tracking_mouse: false,
            hidden_since: None,
        }));

        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        hwnd_slot.store(hwnd.0 as isize, Ordering::SeqCst);
        let _ = ready_tx.send(());

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_QUIT {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        hwnd_slot.store(0, Ordering::Release);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(hwnd);
        let _ = Box::from_raw(state_ptr);
    }
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_APP_STOP || msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    if msg == WM_MOUSEACTIVATE { return LRESULT(MA_NOACTIVATE); }
    if msg == WM_ERASEBKGND { return LRESULT(1); }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<WindowState> };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SetWindowPos/DWM/ShowWindow can synchronously re-enter this WndProc.
    // Do not construct a second mutable reference to the same state.
    let Ok(mut borrow) = (unsafe { &*ptr }).try_borrow_mut() else {
        // A nested sync must be delivered again after the outer operation.
        if msg == WM_APP_SYNC || msg == WM_SETTINGCHANGE || msg == WM_THEMECHANGED || msg == WM_TIMER {
            unsafe { let _ = PostMessageW(Some(hwnd), msg, wparam, lparam); }
            return LRESULT(0);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    let state = &mut *borrow;

    match msg {
        WM_APP_SYNC => {
            process_pending_commands(state);
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            refresh_theme(state);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
                if state.is_visible {
                    state.renderer.render(
                        hwnd,
                        &state.manglish,
                        &state.suggestions,
                        state.selected_index,
                        state.hover_index,
                    );
                }
                let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !state.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                state.tracking_mouse = true;
            }
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let new_hover = state
                .renderer
                .row_at_physical_y(y, state.suggestions.len().min(7));
            if new_hover != state.hover_index {
                state.hover_index = new_hover;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_mouse = false;
            if state.hover_index.is_some() {
                state.hover_index = None;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(idx) = state
                .renderer
                .row_at_physical_y(y, state.suggestions.len().min(7))
            {
                if state.is_visible {
                    let _ = state.event_tx.send(PopupEvent::ItemClicked {
                        index: idx, word: state.suggestions[idx].clone(),
                        epoch: state.epoch, generation: state.generation,
                    });
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == IDLE_RELEASE_TIMER => {
            if !state.is_visible && state.hidden_since.is_some_and(|t| {
                t.elapsed() >= Duration::from_millis(u64::from(IDLE_RELEASE_MS))
            }) {
                // Do not discard text formats or graphics factories: keep the fast path warm.
                state.renderer.release_hidden_surface();
                cancel_idle_release(state);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn process_pending_commands(state: &mut WindowState) {
    while let Ok(cmd) = state.cmd_rx.try_recv() {
        match cmd {
            PopupCommand::UpdatePreferences(prefs) => {
                let font_sz = prefs.popup_font_size;
                state.prefs = prefs;
                state.dark_theme = system_uses_dark_theme();
                apply_effective_preferences(state);
                if state.is_visible {
                    let logical_h = logical_popup_height_for_font(state.suggestions.len(), font_sz);
                    let scaled_w = (layout::LOGICAL_WIDTH as f64 * state.scale_factor).round() as i32;
                    let scaled_h = (logical_h as f64 * state.scale_factor).round() as i32;
                    unsafe {
                        let _ = SetWindowPos(
                            state.hwnd,
                            None,
                            0,
                            0,
                            scaled_w,
                            scaled_h,
                            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER,
                        );
                        let _ = InvalidateRect(Some(state.hwnd), None, false);
                    }
                    state.renderer.resize(scaled_w as u32, scaled_h as u32);
                }
            }
            PopupCommand::Hide => hide_popup(state),
            PopupCommand::Show {
                epoch,
                generation,
                manglish,
                suggestions,
                selected_index,
            } => {
                if suggestions.is_empty() {
                    hide_popup(state);
                    continue;
                }
                cancel_idle_release(state);
                ensure_backdrop(state);

                state.epoch = epoch;
                state.generation = generation;
                state.manglish = manglish;
                state.suggestions = suggestions;
                state.selected_index = selected_index.min(state.suggestions.len() - 1);

                let logical_h = logical_popup_height_for_font(
                    state.suggestions.len(),
                    state.renderer.font_size(),
                );

                if !state.is_anchored {
                    // Also refresh on the next popup, even if a theme broadcast was missed.
                    refresh_theme(state);
                    let (pt, is_mouse) = match get_caret_position() {
                        Some(p) => (p, false),
                        None => (
                            get_cursor_position().unwrap_or(winmozhi_hooks::CaretPoint {
                                x: 200,
                                y: 200,
                            }),
                            true,
                        ),
                    };

                    let (dpi, work) = query_monitor_metrics(pt.x, pt.y);
                    state.scale_factor = dpi as f64 / 96.0;
                    state.work_area = work;
                    state.renderer.set_dpi(dpi);

                    let rect = compute_clamped_popup_rect(
                        pt.x,
                        pt.y,
                        is_mouse,
                        state.scale_factor,
                        logical_h,
                        work,
                    );
                    state.anchor_x = rect.x;
                    state.anchor_y = rect.y;
                    state.is_anchored = true;

                    unsafe {
                        let _ = SetWindowPos(
                            state.hwnd,
                            Some(HWND_TOPMOST),
                            rect.x,
                            rect.y,
                            rect.width,
                            rect.height,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                    }
                    state.renderer.resize(rect.width as u32, rect.height as u32);
                    state.is_visible = true;
                } else {
                    // Already anchored for this word: resize height smoothly and keep within work area
                    let scaled_w = (layout::LOGICAL_WIDTH as f64 * state.scale_factor).round() as i32;
                    let scaled_h = (logical_h as f64 * state.scale_factor).round() as i32;
                    let mut flags = SWP_NOACTIVATE | SWP_NOZORDER;
                    let mut new_y = state.anchor_y;
                    if new_y + scaled_h > state.work_area.bottom {
                        new_y = (state.work_area.bottom - scaled_h).max(state.work_area.top);
                        state.anchor_y = new_y;
                    } else {
                        flags |= SWP_NOMOVE;
                    }
                    unsafe {
                        let _ = SetWindowPos(
                            state.hwnd,
                            None,
                            state.anchor_x,
                            new_y,
                            scaled_w,
                            scaled_h,
                            flags,
                        );
                    }
                    state.renderer.resize(scaled_w as u32, scaled_h as u32);
                }

                unsafe {
                    let _ = InvalidateRect(Some(state.hwnd), None, false);
                }
            }
        }
    }
}

fn hide_popup(state: &mut WindowState) {
    if state.is_visible {
        state.is_visible = false;
        unsafe {
            let _ = ShowWindow(state.hwnd, SW_HIDE);
            let id = SetTimer(Some(state.hwnd), IDLE_RELEASE_TIMER, IDLE_RELEASE_MS, None);
            state.hidden_since = (id != 0).then(Instant::now);
        }
    }
    state.is_anchored = false;
    state.hover_index = None;
    state.manglish.clear();
    state.suggestions.clear();
}

fn cancel_idle_release(state: &mut WindowState) {
    if state.hidden_since.take().is_some() {
        unsafe { let _ = KillTimer(Some(state.hwnd), IDLE_RELEASE_TIMER); }
    }
}

// The hidden HWND is required for messaging but does not need a DWM
// acrylic surface until the first actual suggestion popup.
fn ensure_backdrop(state: &mut WindowState) {
    if state.backdrop_initialized { return; }
    state.dark_theme = system_uses_dark_theme();
    let prefs = state.prefs.resolved_popup_colors(state.dark_theme);
    unsafe {
        let round = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(state.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const _ as *const _, std::mem::size_of::<i32>() as u32);
        let margins = MARGINS {
            cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(state.hwnd, &margins);
        apply_backdrop_theme(state.hwnd, &prefs.popup_background_color);
        state.supports_acrylic = apply_acrylic_backdrop(state.hwnd, &prefs);
        if !state.supports_acrylic {
            let ex = GetWindowLongPtrW(state.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(state.hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
            let alpha = (prefs.popup_opacity.clamp(0.1, 1.0) * 255.0) as u8;
            let _ = SetLayeredWindowAttributes(state.hwnd, COLORREF(0), alpha, LWA_ALPHA);
        }
    }
    state.renderer.set_acrylic_support(state.supports_acrylic);
    state.renderer.update_preferences(prefs);
    state.backdrop_initialized = true;
}

fn refresh_theme(state: &mut WindowState) {
    let dark = system_uses_dark_theme();
    if dark != state.dark_theme {
        state.dark_theme = dark;
        apply_effective_preferences(state);
    }
}

fn apply_effective_preferences(state: &mut WindowState) {
    let prefs = state.prefs.resolved_popup_colors(state.dark_theme);
    if !state.backdrop_initialized {
        state.renderer.update_preferences(prefs);
        return;
    }
    if state.supports_acrylic {
        apply_acrylic_backdrop(state.hwnd, &prefs);
    } else {
        let alpha = (prefs.popup_opacity.clamp(0.1, 1.0) * 255.0) as u8;
        unsafe {
            let _ = SetLayeredWindowAttributes(state.hwnd, COLORREF(0), alpha, LWA_ALPHA);
        }
    }
    apply_backdrop_theme(state.hwnd, &prefs.popup_background_color);
    state.renderer.update_preferences(prefs);
    if state.is_visible {
        unsafe { let _ = InvalidateRect(Some(state.hwnd), None, false); }
    }
}

fn query_monitor_metrics(x: i32, y: i32) -> (u32, MonitorBounds) {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (
                dpi_x.max(96),
                MonitorBounds {
                    left: mi.rcWork.left,
                    top: mi.rcWork.top,
                    right: mi.rcWork.right,
                    bottom: mi.rcWork.bottom,
                },
            )
        } else {
            (
                dpi_x.max(96),
                MonitorBounds {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::layout::*;

    #[test]
    fn hex_color_parses_6_and_8_digit_codes() {
        let c6 = parse_hex_color("#FF8000", (0.0, 0.0, 0.0));
        assert!((c6.r - 1.0).abs() < 0.01);
        assert!((c6.g - 0.502).abs() < 0.01);
        assert!((c6.b - 0.0).abs() < 0.01);
        assert!((c6.a - 1.0).abs() < 0.01);

        let c8 = parse_hex_color("#80FFFFFF", (0.0, 0.0, 0.0));
        assert!((c8.a - 0.502).abs() < 0.01);
    }

    #[test]
    fn popup_rect_clamps_to_monitor_work_area() {
        let work = MonitorBounds {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        // Near bottom-right corner at 150% DPI
        let rect = compute_clamped_popup_rect(1880, 1020, false, 1.5, 200.0, work);
        assert!(rect.x + rect.width <= work.right);
        assert!(rect.y + rect.height <= work.bottom);
        assert!(rect.y < 1020); // flipped above caret
    }

    #[test]
    fn row_hit_testing_accounts_for_header() {
        assert_eq!(hit_test_row(10.0, 5), None); // inside header
        assert_eq!(hit_test_row(35.0, 5), Some(0));
        assert_eq!(hit_test_row(72.0, 5), Some(1));
        assert_eq!(hit_test_row(500.0, 5), None); // past last item
    }
}
