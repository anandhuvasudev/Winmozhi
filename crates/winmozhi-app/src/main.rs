#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod orchestrator;
mod system;
mod notices;

use orchestrator::AppOrchestrator;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, PostMessageW};
use windows_reactor::*;
use winmozhi_core::{
    FstOfflineEngine, GoogleOnlineEngine, HybridTransliterationEngine, LearnedStore,
    LocalPreferences,
    models::{AUTO_POPUP_COLOR, is_auto_popup_color},
};
use winmozhi_hooks::KeyboardHookService;
use winmozhi_popup::{PopupCommand, PopupController};

static APP_LOGO_BYTES: &[u8] = include_bytes!("../../../assets/AppLogo.png");

thread_local! {
    static UI_APP_SENDER: RefCell<Option<LocalSender<AppMsg>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn bridge_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        system::WM_APP_WAKE_SETTINGS => {
            UI_APP_SENDER.with(|cell| {
                if let Some(sender) = cell.borrow().as_ref() {
                    let _ = sender.send(AppMsg::ShowSettings);
                }
            });
            LRESULT(0)
        }
        system::WM_APP_HOOK_TOGGLED => {
            let enabled = wparam.0 != 0;
            UI_APP_SENDER.with(|cell| {
                if let Some(sender) = cell.borrow().as_ref() {
                    let _ = sender.send(AppMsg::HookToggled(enabled));
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct AppServices {
    prefs: Arc<RwLock<LocalPreferences>>,
    history_db: Arc<LearnedStore>,
    hook: Arc<KeyboardHookService>,
    popup: Arc<PopupController>,
    _orchestrator: Arc<AppOrchestrator>,
    icon_path: PathBuf,
    bridge_hwnd: Arc<AtomicIsize>,
    quit_requested: AtomicBool,
}

#[derive(Clone)]
enum AppMsg {
    ShowSettings,
    CheckUpdates,
    SupportProject,
    HookToggled(bool),
    Quit,
}

struct WinmozhiApp {
    services: Arc<AppServices>,
    _bridge_window: system::UiBridgeWindow,
    is_enabled: bool,
}

impl Application for WinmozhiApp {
    type Input = Arc<AppServices>;
    type Message = AppMsg;

    fn create(services: &Self::Input, context: &ApplicationContext<Self>) -> Self {
        let bridge_window = system::UiBridgeWindow::create(bridge_wnd_proc);
        services
            .bridge_hwnd
            .store(bridge_window.hwnd.0 as isize, Ordering::SeqCst);

        UI_APP_SENDER.with(|cell| {
            *cell.borrow_mut() = Some(context.sender());
        });

        let is_enabled = services
            .prefs
            .read()
            .map(|p| p.is_hook_enabled)
            .unwrap_or(true);

        // Normal launches still open settings. Startup can stay in the tray.
        if !std::env::args_os().any(|arg| arg == "--background") {
            context.show_window("settings");
        }

        Self {
            services: Arc::clone(services),
            _bridge_window: bridge_window,
            is_enabled,
        }
    }

    fn update(&mut self, message: AppMsg, context: &ApplicationContext<Self>) {
        match message {
            AppMsg::ShowSettings => context.show_window("settings"),
            AppMsg::CheckUpdates => notices::open_store(),
            AppMsg::SupportProject => notices::show_support(),
            AppMsg::HookToggled(val) => self.is_enabled = val,
            AppMsg::Quit => {
                self.services.quit_requested.store(true, Ordering::Release);
                context.exit();
            }
        }
    }

    fn view(&self, _: &Self::Input, context: &ApplicationViewContext<Self>) -> ApplicationView {
        let tray_menu = Menu::new(
            [
                MenuItem::Item {
                    key: Key::from("open"),
                    label: "Open Settings".into(),
                    enabled: true,
                },
                MenuItem::Item {
                    key: Key::from("updates"),
                    label: "What’s new / Check for updates (Microsoft Store)".into(),
                    enabled: true,
                },
                MenuItem::Item {
                    key: Key::from("support"),
                    label: "Please donate to support Winmozhi".into(),
                    enabled: true,
                },
                MenuItem::Separator {
                    key: Key::from("sep"),
                },
                MenuItem::Item {
                    key: Key::from("quit"),
                    label: "Quit Winmozhi".into(),
                    enabled: true,
                },
            ],
            context.callback(|key: Key| {
                if key == Key::from("quit") {
                    AppMsg::Quit
                } else if key == Key::from("updates") {
                    AppMsg::CheckUpdates
                } else if key == Key::from("support") {
                    AppMsg::SupportProject
                } else {
                    AppMsg::ShowSettings
                }
            }),
        );

        let tray = NotifyIcon::new(&self.services.icon_path)
            .tooltip("Winmozhi Manglish Keyboard")
            .on_activate(context.callback(|_: ScreenPoint| AppMsg::ShowSettings))
            .menu(tray_menu);

        let settings_input = SettingsInput {
            services: Arc::clone(&self.services),
            hook_enabled: self.is_enabled,
        };

        ApplicationView::new()
            .window::<SettingsWindow>("settings", settings_input)
            .notify_icon("tray", tray)
    }
}

#[derive(Clone)]
struct SettingsInput {
    services: Arc<AppServices>,
    hook_enabled: bool,
}

impl PartialEq for SettingsInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.services, &other.services) && self.hook_enabled == other.hook_enabled
    }
}

#[derive(Clone)]
enum WinMsg {
    ToggleEnabled(bool),
    ToggleStartup(bool),
    ToggleOnline(bool),
    ToggleFml(bool),
    ToggleMl(bool),
    ResetBgColor,
    ResetTxtColor,
    BgColorChanged(Color),
    TxtColorChanged(Color),
    FontSizeChanged(f64),
    OpacityChanged(f64),
    FlushPrefs,
    LockWindowFrame,
    ClearHistory,
    ClearHistoryBanner,
    OpenGuide,
    CloseGuide,
    OpenWebsite,
    OpenSupport,
}

struct SettingsWindow {
    services: Arc<AppServices>,
    metrics: system::WindowMetrics,
    icon_str: String,
    run_at_startup: bool,
    is_online: bool,
    is_fml: bool,
    is_ml: bool,
    bg_auto: bool,
    txt_auto: bool,
    bg_color: Color,
    txt_color: Color,
    font_size: u32,
    opacity: f64,
    history_status: String,
    show_guide: bool,
    lock_attempts: u8,
    _lock_timer: Option<ComponentTimer>,
    _save_timer: Option<ComponentTimer>,
    _clear_timer: Option<ComponentTimer>,
}

impl Component for SettingsWindow {
    type Input = SettingsInput;
    type Message = WinMsg;

    fn create(input: &Self::Input, context: &ComponentContext<Self>) -> Self {
        let prefs = input.services.prefs.read().unwrap().clone();
        let effective = prefs.resolved_popup_colors(winmozhi_popup::system_uses_dark_theme());
        let (br, bg, bb) = system::parse_color_hex(&effective.popup_background_color, (0, 0, 0));
        let (tr, tg, tb) = system::parse_color_hex(&effective.popup_text_color, (255, 255, 255));
        let show_guide = if prefs.is_first_run {
            if let Ok(mut p) = input.services.prefs.write() {
                p.is_first_run = false;
                let _ = p.save();
            }
            true
        } else {
            false
        };

        Self {
            services: Arc::clone(&input.services),
            metrics: system::compute_settings_window_metrics(),
            icon_str: input.services.icon_path.to_string_lossy().into_owned(),
            run_at_startup: system::is_run_at_startup(),
            is_online: prefs.is_online_engine_enabled,
            is_fml: prefs.is_fml_font_mode_enabled,
            is_ml: prefs.is_ml_font_mode_enabled,
            bg_auto: is_auto_popup_color(&prefs.popup_background_color),
            txt_auto: is_auto_popup_color(&prefs.popup_text_color),
            bg_color: Color::argb(255, br, bg, bb),
            txt_color: Color::argb(255, tr, tg, tb),
            font_size: prefs.popup_font_size,
            opacity: prefs.popup_opacity,
            history_status: String::new(),
            show_guide,
            lock_attempts: 0,
            _lock_timer: Some(
                context.set_timeout(Duration::from_millis(20), WinMsg::LockWindowFrame),
            ),
            _save_timer: None,
            _clear_timer: None,
        }
    }

    fn update(&mut self, message: WinMsg, context: &ComponentContext<Self>) {
        match message {
            WinMsg::ToggleEnabled(val) => {
                self.services.hook.set_enabled(val);
                if let Ok(mut p) = self.services.prefs.write() {
                    p.is_hook_enabled = val;
                    let _ = p.save();
                }
                let raw = self.services.bridge_hwnd.load(Ordering::SeqCst);
                if raw != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(raw as *mut _)),
                            system::WM_APP_HOOK_TOGGLED,
                            WPARAM(usize::from(val)),
                            LPARAM(0),
                        );
                    }
                }
            }
            WinMsg::ToggleStartup(val) => {
                self.run_at_startup = val;
                system::set_run_at_startup(val);
            }
            WinMsg::ToggleOnline(val) => {
                self.is_online = val;
                if let Ok(mut p) = self.services.prefs.write() {
                    p.is_online_engine_enabled = val;
                    let _ = p.save();
                }
            }
            WinMsg::ToggleFml(val) => {
                self.is_fml = val;
                if val && self.is_ml {
                    self.is_ml = false;
                }
                if let Ok(mut p) = self.services.prefs.write() {
                    p.is_fml_font_mode_enabled = self.is_fml;
                    p.is_ml_font_mode_enabled = self.is_ml;
                    let _ = p.save();
                }
            }
            WinMsg::ToggleMl(val) => {
                self.is_ml = val;
                if val && self.is_fml {
                    self.is_fml = false;
                }
                if let Ok(mut p) = self.services.prefs.write() {
                    p.is_fml_font_mode_enabled = self.is_fml;
                    p.is_ml_font_mode_enabled = self.is_ml;
                    let _ = p.save();
                }
            }
            WinMsg::ResetBgColor => {
                self.bg_auto = true;
                if let Ok(mut p) = self.services.prefs.write() {
                    p.popup_background_color = AUTO_POPUP_COLOR.into();
                    self.services.popup.send(PopupCommand::UpdatePreferences(p.clone()));
                    let _ = p.save();
                }
            }
            WinMsg::ResetTxtColor => {
                self.txt_auto = true;
                if let Ok(mut p) = self.services.prefs.write() {
                    p.popup_text_color = AUTO_POPUP_COLOR.into();
                    self.services.popup.send(PopupCommand::UpdatePreferences(p.clone()));
                    let _ = p.save();
                }
            }
            WinMsg::BgColorChanged(c) => {
                let next = Color::argb(255, c.r, c.g, c.b);
                if next == self.bg_color {
                    return;
                }
                self.bg_auto = false;
                self.bg_color = next;
                if let Ok(mut p) = self.services.prefs.write() {
                    p.popup_background_color = system::color_to_hex(c.r, c.g, c.b);
                    self.services
                        .popup
                        .send(PopupCommand::UpdatePreferences(p.clone()));
                }
                self._save_timer =
                    Some(context.set_timeout(Duration::from_millis(300), WinMsg::FlushPrefs));
            }
            WinMsg::TxtColorChanged(c) => {
                let next = Color::argb(255, c.r, c.g, c.b);
                if next == self.txt_color {
                    return;
                }
                self.txt_auto = false;
                self.txt_color = next;
                if let Ok(mut p) = self.services.prefs.write() {
                    p.popup_text_color = system::color_to_hex(c.r, c.g, c.b);
                    self.services
                        .popup
                        .send(PopupCommand::UpdatePreferences(p.clone()));
                }
                self._save_timer =
                    Some(context.set_timeout(Duration::from_millis(300), WinMsg::FlushPrefs));
            }
            WinMsg::FontSizeChanged(val) => {
                let sz = (val.round() as u32).clamp(10, 32);
                if sz == self.font_size {
                    return;
                }
                self.font_size = sz;
                if let Ok(mut p) = self.services.prefs.write() {
                    p.popup_font_size = sz;
                    self.services
                        .popup
                        .send(PopupCommand::UpdatePreferences(p.clone()));
                }
                self._save_timer =
                    Some(context.set_timeout(Duration::from_millis(300), WinMsg::FlushPrefs));
            }
            WinMsg::OpacityChanged(val) => {
                let op = ((val * 100.0).round() / 100.0).clamp(0.1, 1.0);
                if (op - self.opacity).abs() < 0.005 {
                    return;
                }
                self.opacity = op;
                if let Ok(mut p) = self.services.prefs.write() {
                    p.popup_opacity = op;
                    self.services
                        .popup
                        .send(PopupCommand::UpdatePreferences(p.clone()));
                }
                self._save_timer =
                    Some(context.set_timeout(Duration::from_millis(300), WinMsg::FlushPrefs));
            }
            WinMsg::FlushPrefs => {
                self._save_timer = None;
                if let Ok(p) = self.services.prefs.read() {
                    let _ = p.save();
                }
            }
            WinMsg::LockWindowFrame => {
                if system::lock_and_center_settings_window() || self.lock_attempts >= 15 {
                    self._lock_timer = None;
                } else {
                    self.lock_attempts += 1;
                    self._lock_timer = Some(
                        context.set_timeout(Duration::from_millis(30), WinMsg::LockWindowFrame),
                    );
                }
            }
            WinMsg::ClearHistory => {
                self.services.history_db.clear_history();
                self.history_status = "History cleared successfully!".to_string();
                self._clear_timer =
                    Some(context.set_timeout(Duration::from_secs(3), WinMsg::ClearHistoryBanner));
            }
            WinMsg::ClearHistoryBanner => {
                self.history_status.clear();
                self._clear_timer = None;
            }
            WinMsg::OpenGuide => self.show_guide = true,
            WinMsg::CloseGuide => self.show_guide = false,
            WinMsg::OpenWebsite => system::open_url("https://winmozhi.com"),
            WinMsg::OpenSupport => system::open_url(notices::SUPPORT_URL),
        }
    }

    fn view(&self, input: &Self::Input, context: &mut ViewContext<Self>) -> View {
        let m = self.metrics;
        context.window_visuals(
            WindowVisuals::new()
                .backdrop(SystemBackdrop::Mica)
                .maximizable(false)
                .client_size(m.client_width, m.client_height)
                .icon(self.icon_str.as_str()),
        );

        let logo_size = if m.compact { 84.0 } else { 96.0 };
        let title_size = if m.compact { 36.0 } else { 42.0 };
        let section_gap = if m.compact { 14.0 } else { 18.0 };
        let row_pad = if m.compact { 11.0 } else { 12.0 };
        let slider_pad = if m.compact { 8.0 } else { 9.0 };

        // Header matching SettingsWindow.xaml
        let header = StackPanel::new()
            .spacing(4.0)
            .horizontal_alignment(HorizontalAlignment::Center)
            .margin(Thickness::new(0.0, 0.0, 0.0, 4.0))
            .children((
                Image::new()
                    .source_data(EncodedImage::from_static(APP_LOGO_BYTES))
                    .width(logo_size)
                    .height(logo_size)
                    .margin(Thickness::new(0.0, -8.0, 0.0, -10.0))
                    .horizontal_alignment(HorizontalAlignment::Center),
                StackPanel::new()
                    .spacing(-2.0)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .children((
                        TextBlock::new()
                            .text("Winmozhi")
                            .font_family("Segoe Script, Brush Script MT, cursive")
                            .font_size(title_size)
                            .font_weight(FontWeight::BOLD)
                            .horizontal_alignment(HorizontalAlignment::Center),
                        TextBlock::new()
                            .text("Manglish Keyboard Configuration")
                            .font_size(13.0)
                            .opacity(0.72)
                            .margin(Thickness::new(0.0, 4.0, 0.0, 0.0))
                            .horizontal_alignment(HorizontalAlignment::Center),
                    )),
            ));

        // 1. Application
        let app_section = section_panel(
            "Application",
            (
                card_row_pad(
                    row_pad,
                    "\u{E765}",
                    "Enable Globally",
                    "Turns transliteration on or off.",
                    ToggleSwitch::new()
                        .is_on(input.hook_enabled)
                        .on_toggled(context.callback(WinMsg::ToggleEnabled)),
                ),
                card_row_pad(
                    row_pad,
                    "\u{E7BA}",
                    "Start with Windows",
                    "Launch seamlessly in background on boot.",
                    ToggleSwitch::new()
                        .is_on(self.run_at_startup)
                        .on_toggled(context.callback(WinMsg::ToggleStartup)),
                ),
            ),
        );

        // 2. Engine & Output
        let engine_section = section_panel(
            "Engine & Output",
            (
                card_row_pad(
                    row_pad,
                    "\u{E753}",
                    "Enable Online Engine",
                    "Fetch accurate results from Google APIs.",
                    ToggleSwitch::new()
                        .is_on(self.is_online)
                        .on_toggled(context.callback(WinMsg::ToggleOnline)),
                ),
                card_row_pad(
                    row_pad,
                    "\u{E8D3}",
                    "FML Font Compatibility",
                    "Output mapped for FML legacy software.",
                    ToggleSwitch::new()
                        .is_on(self.is_fml)
                        .on_toggled(context.callback(WinMsg::ToggleFml)),
                ),
                card_row_pad(
                    row_pad,
                    "\u{E8D3}",
                    "ML Font Compatibility",
                    "Output mapped for ML legacy software.",
                    ToggleSwitch::new()
                        .is_on(self.is_ml)
                        .on_toggled(context.callback(WinMsg::ToggleMl)),
                ),
            ),
        );

        // 3. Personalize Popup
        let bg_picker = DropDownButton::new()
            .content(if self.bg_auto { "Auto" } else { "Edit" })
            .flyout_with(Flyout::rich(
                StackPanel::new().spacing(8.0).children((
                    ColorPicker::new()
                        .color(self.bg_color)
                        .is_alpha_enabled(false)
                        .on_color_changed(context.callback(WinMsg::BgColorChanged)),
                    Button::new()
                        .content("Use system theme")
                        .on_click(context.message(WinMsg::ResetBgColor)),
                )),
            ));

        let txt_picker = DropDownButton::new()
            .content(if self.txt_auto { "Auto" } else { "Edit" })
            .flyout_with(Flyout::rich(
                StackPanel::new().spacing(8.0).children((
                    ColorPicker::new()
                        .color(self.txt_color)
                        .is_alpha_enabled(false)
                        .on_color_changed(context.callback(WinMsg::TxtColorChanged)),
                    Button::new()
                        .content("Use system theme")
                        .on_click(context.message(WinMsg::ResetTxtColor)),
                )),
            ));

        let personalize_section = section_panel(
            "Personalize Popup",
            (
                card_row_pad(
                    row_pad,
                    "\u{E790}",
                    "Background Color",
                    "",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .children((color_swatch(if self.bg_auto { Color::argb(0, 0, 0, 0) } else { self.bg_color }), bg_picker)),
                ),
                card_row_pad(
                    row_pad,
                    "\u{E8D3}",
                    "Text Color",
                    "",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .children((color_swatch(if self.txt_auto { Color::argb(0, 0, 0, 0) } else { self.txt_color }), txt_picker)),
                ),
                card_row_pad(
                    slider_pad,
                    "\u{E8E9}",
                    "Text Scale",
                    "",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(12.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .children((
                            TextBlock::new()
                                .text(self.font_size.to_string())
                                .width(20.0)
                                .opacity(0.7)
                                .vertical_alignment(VerticalAlignment::Center),
                            Slider::new()
                                .minimum(10.0)
                                .maximum(32.0)
                                .step_frequency(1.0)
                                .width(100.0)
                                .value(self.font_size as f64)
                                .on_value_changed(context.callback(WinMsg::FontSizeChanged)),
                        )),
                ),
                card_row_pad(
                    slider_pad,
                    "\u{E7B3}",
                    "Panel Opacity",
                    "",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(12.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .children((
                            TextBlock::new()
                                .text(format!("{:.0}%", self.opacity * 100.0))
                                .width(40.0)
                                .opacity(0.7)
                                .vertical_alignment(VerticalAlignment::Center),
                            Slider::new()
                                .minimum(0.1)
                                .maximum(1.0)
                                .step_frequency(0.05)
                                .width(100.0)
                                .value(self.opacity)
                                .on_value_changed(context.callback(WinMsg::OpacityChanged)),
                        )),
                ),
            ),
        );

        // 4. Database
        let status_view: View = if self.history_status.is_empty() {
            TextBlock::new().text("").font_size(12.0).into()
        } else {
            TextBlock::new()
                .text(&self.history_status)
                .font_size(12.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .foreground(Brush::Solid(Color::argb(255, 16, 185, 129)))
                .margin(Thickness::new(0.0, 2.0, 0.0, 0.0))
                .into()
        };

        let db_section = section_panel(
            "Database",
            (Border::new()
                .background(ThemeBrush::CardBackground)
                .border_brush(ThemeBrush::CardStroke)
                .border_thickness(Thickness::new(1.0, 1.0, 1.0, 1.0))
                .corner_radius(CornerRadius::new(8.0, 8.0, 8.0, 8.0))
                .padding(Thickness::new(16.0, row_pad, 16.0, row_pad))
                .content(
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                        .children((
                            FontIcon::new()
                                .glyph("\u{E7AC}")
                                .font_size(18.0)
                                .opacity(0.7)
                                .vertical_alignment(VerticalAlignment::Center),
                            StackPanel::new()
                                .grid_column(1)
                                .vertical_alignment(VerticalAlignment::Center)
                                .margin(Thickness::new(20.0, 0.0, 12.0, 0.0))
                                .children((
                                    TextBlock::new()
                                        .text("Clear Learned Words")
                                        .font_weight(FontWeight::SEMI_BOLD),
                                    status_view,
                                )),
                            Button::new()
                                .grid_column(2)
                                .content("Clear data")
                                .vertical_alignment(VerticalAlignment::Center)
                                .on_click(context.message(WinMsg::ClearHistory)),
                        )),
                ),),
        );

        // 5. Help & About
        let help_section = section_panel(
            "Help & About",
            (
                card_row_pad(
                    row_pad,
                    "\u{E897}",
                    "How to Use Winmozhi",
                    "View the quick start guide and shortcuts.",
                    Button::new()
                        .content("View Guide")
                        .on_click(context.message(WinMsg::OpenGuide)),
                ),
                card_row_pad(
                    row_pad,
                    "\u{E12B}",
                    "Official Website",
                    "Visit us online for updates and support.",
                    HyperlinkButton::new()
                        .content("winmozhi.com")
                        .on_click(context.message(WinMsg::OpenWebsite)),
                ),
                card_row_pad(
                    row_pad,
                    "\u{E00B}",
                    "Support Winmozhi",
                    "Donations help cover the ongoing cost of maintaining this project.",
                    Button::new()
                        .content("Donate")
                        .on_click(context.message(WinMsg::OpenSupport)),
                ),
            ),
        );

        let footer = TextBlock::new()
            .text(concat!("v", env!("CARGO_PKG_VERSION"), " • Crafted with ❤️ for Malayalam"))
            .font_size(12.0)
            .opacity(0.45)
            .margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
            .horizontal_alignment(HorizontalAlignment::Center);

        let scroll = ScrollViewer::new().content(
            StackPanel::new()
                .width(m.content_width)
                .margin(Thickness::new(0.0, 14.0, 0.0, 24.0))
                .spacing(section_gap)
                .horizontal_alignment(HorizontalAlignment::Center)
                .children((
                    header,
                    app_section,
                    engine_section,
                    personalize_section,
                    db_section,
                    help_section,
                    footer,
                )),
        );

        // Guide modal
        let guide_content = StackPanel::new()
            .spacing(16.0)
            .margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
            .children((
                TextBlock::new()
                    .text("Getting Started")
                    .font_size(16.0)
                    .font_weight(FontWeight::SEMI_BOLD),
                guide_step("1", "Type anywhere in Manglish (e.g., 'njan')."),
                guide_step("2", "A popup will instantly appear with Malayalam suggestions."),
                guide_step("3", "Press Space or Enter to insert the highlighted word."),
                guide_step(
                    "4",
                    "Use the Up and Down arrow keys to choose alternative suggestions.",
                ),
                Border::new()
                    .height(1.0)
                    .background(ThemeBrush::CardStroke)
                    .margin(Thickness::new(0.0, 4.0, 0.0, 4.0)),
                TextBlock::new()
                    .text("Global Shortcut")
                    .font_size(16.0)
                    .font_weight(FontWeight::SEMI_BOLD),
                TextBlock::new()
                    .text("Press Ctrl + Shift + M at any time to temporarily pause or resume the transliteration engine across your entire system.")
                    .text_wrapping(TextWrapping::Wrap)
                    .opacity(0.75),
            ));

        let dialog = ContentDialog::new()
            .title("How to use Winmozhi")
            .close_button_text("Got it")
            .default_button(ContentDialogButton::Close)
            .is_open(self.show_guide)
            .on_closed(context.callback(|_| WinMsg::CloseGuide))
            .content(guide_content);

        let root = scroll.content_dialog(dialog);
        context.window_frame(system::SETTINGS_WINDOW_TITLE, root)
    }
}

fn section_panel(title: &str, cards: impl IntoViews) -> StackPanel {
    StackPanel::new().spacing(4.0).children((
        TextBlock::new()
            .text(title)
            .font_weight(FontWeight::SEMI_BOLD)
            .opacity(0.7)
            .margin(Thickness::new(2.0, 0.0, 0.0, 4.0)),
        StackPanel::new().spacing(6.0).children(cards),
    ))
}

fn card_row_pad(
    v_pad: f64,
    glyph: &str,
    title: &str,
    subtitle: &str,
    right_control: impl Into<View>,
) -> Border {
    let thickness = Thickness::new(1.0, 1.0, 1.0, 1.0);
    let radius = CornerRadius::new(8.0, 8.0, 8.0, 8.0);

    let text_col: View = if subtitle.is_empty() {
        StackPanel::new()
            .grid_column(1)
            .vertical_alignment(VerticalAlignment::Center)
            .margin(Thickness::new(20.0, 0.0, 12.0, 0.0))
            .children((TextBlock::new().text(title).font_weight(FontWeight::SEMI_BOLD),))
            .into()
    } else {
        StackPanel::new()
            .grid_column(1)
            .vertical_alignment(VerticalAlignment::Center)
            .margin(Thickness::new(20.0, 0.0, 12.0, 0.0))
            .children((
                TextBlock::new().text(title).font_weight(FontWeight::SEMI_BOLD),
                TextBlock::new()
                    .text(subtitle)
                    .font_size(12.0)
                    .opacity(0.7)
                    .text_wrapping(TextWrapping::Wrap)
                    .margin(Thickness::new(0.0, 2.0, 0.0, 0.0)),
            ))
            .into()
    };

    let right_view: View = StackPanel::new()
        .grid_column(2)
        .vertical_alignment(VerticalAlignment::Center)
        .children((right_control.into(),))
        .into();

    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(thickness)
        .corner_radius(radius)
        .padding(Thickness::new(16.0, v_pad, 16.0, v_pad))
        .content(
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .children((
                    FontIcon::new()
                        .glyph(glyph)
                        .font_size(18.0)
                        .opacity(0.7)
                        .vertical_alignment(VerticalAlignment::Center),
                    text_col,
                    right_view,
                )),
        )
}

fn color_swatch(color: Color) -> Border {
    Border::new()
        .width(24.0)
        .height(24.0)
        .corner_radius(CornerRadius::new(12.0, 12.0, 12.0, 12.0))
        .background(Brush::Solid(color))
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(Thickness::new(1.0, 1.0, 1.0, 1.0))
}

fn guide_step(num: &str, desc: &str) -> Grid {
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .children((
            Border::new()
                .width(24.0)
                .height(24.0)
                .corner_radius(CornerRadius::new(12.0, 12.0, 12.0, 12.0))
                .background(ThemeBrush::Accent)
                .content(
                    TextBlock::new()
                        .text(num)
                        .foreground(ThemeBrush::AccentText)
                        .font_size(12.0)
                        .font_weight(FontWeight::BOLD)
                        .horizontal_alignment(HorizontalAlignment::Center)
                        .vertical_alignment(VerticalAlignment::Center),
                ),
            TextBlock::new()
                .grid_column(1)
                .text(desc)
                .text_wrapping(TextWrapping::Wrap)
                .vertical_alignment(VerticalAlignment::Center)
                .margin(Thickness::new(16.0, 0.0, 0.0, 0.0))
                .opacity(0.75),
        ))
}

fn main() {
    system::install_panic_hook();
    // The Store-only child must not acquire the single-instance lock or initialize WinUI,
    // the hook, popup, or corpus. It exits after checking and notifying the user.
    if std::env::args_os().any(|arg| arg == notices::UPDATE_WORKER_ARG) {
        notices::run_helper_entry();
        return;
    }

    let bridge_hwnd = Arc::new(AtomicIsize::new(0));
    let Some(instance_guard) =
        system::SingleInstanceGuard::acquire_or_wake_existing(Arc::clone(&bridge_hwnd))
    else {
        return;
    };

    system::lifecycle_log(format_args!("start version={} arch={} background={}",
        env!("CARGO_PKG_VERSION"), std::env::consts::ARCH,
        std::env::args_os().any(|arg| arg == "--background")));
    let initial_prefs = LocalPreferences::load();
    let prefs = Arc::new(RwLock::new(initial_prefs.clone()));

    let icon_path = system::ensure_icon_file();
    let history_db = Arc::new(LearnedStore::open_default());
    let offline_engine = Arc::new(FstOfflineEngine::new());
    let online_engine = Arc::new(GoogleOnlineEngine::new());
    let hybrid_engine = Arc::new(HybridTransliterationEngine::new(
        Arc::clone(&offline_engine),
        online_engine,
        Arc::clone(&history_db),
    ));

    let popup = Arc::new(PopupController::start(initial_prefs.clone()));
    if popup.window_handle() == 0 {
        system::lifecycle_log(format_args!("popup window failed to initialize"));
        return;
    }
    let mut raw_hook = KeyboardHookService::new(initial_prefs.is_hook_enabled);
    raw_hook.set_popup_window(popup.window_handle());
    if !raw_hook.start_hook() {
        system::lifecycle_log(format_args!("keyboard hook failed to initialize"));
        return;
    }
    let hook = Arc::new(raw_hook);

    let bridge_for_hook = Arc::clone(&bridge_hwnd);
    let orchestrator = AppOrchestrator::start(
        hybrid_engine,
        Arc::clone(&history_db),
        Arc::clone(&hook),
        Arc::clone(&popup),
        Arc::clone(&prefs),
        move |enabled| {
            let raw = bridge_for_hook.load(Ordering::SeqCst);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(raw as *mut _)),
                        system::WM_APP_HOOK_TOGGLED,
                        WPARAM(usize::from(enabled)),
                        LPARAM(0),
                    );
                }
            }
        },
    );

    let services = Arc::new(AppServices {
        prefs,
        history_db,
        hook,
        popup,
        _orchestrator: orchestrator,
        icon_path,
        bridge_hwnd,
        quit_requested: AtomicBool::new(false),
    });

    // Keep instance_guard alive for the full lifetime of main()
    let _keep_guard = instance_guard;
    let _update_check = notices::StartupUpdateCheck::start();
    system::lifecycle_log(format_args!("starting WinUI application loop"));
    let outcome = App::run_application::<WinmozhiApp>(Arc::clone(&services));
    let requested = services.quit_requested.load(Ordering::Acquire);
    system::lifecycle_log(format_args!("WinUI loop returned: requested_quit={requested} result={outcome:?}"));
    // Only save on intentional quit; avoid overwriting recoverable preferences on a startup error.
    if requested { if let Ok(p) = services.prefs.read() { let _ = p.save(); } }
    // Shut down hook activity without changing the saved enabled preference.
    services.hook.set_enabled(false);
    services.popup.send(PopupCommand::Hide);
}
