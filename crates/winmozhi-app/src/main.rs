#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod orchestrator;
mod system;

slint::include_modules!();

use orchestrator::AppOrchestrator;
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, TrayIconBuilder, TrayIconEvent};
use winmozhi_core::{
    GoogleOnlineEngine, HybridTransliterationEngine, LocalPreferences, SqliteHistoryDatabase,
    TrieOfflineEngine,
};
use winmozhi_hooks::KeyboardHookService;
use winmozhi_popup::{PopupCommand, PopupController};

fn main() {
    system::install_panic_hook();

    let _ = slint::BackendSelector::new()
        .backend_name("winit".into())
        .require_d3d()
        .select();

    // Load preferences & initialize backend services
    let initial_prefs = LocalPreferences::load();
    let prefs = Arc::new(RwLock::new(initial_prefs.clone()));

    let history_db = Arc::new(
        SqliteHistoryDatabase::open_default().expect("Failed to open Winmozhi history database"),
    );
    let offline_engine = Arc::new(TrieOfflineEngine::new());
    let online_engine = Arc::new(GoogleOnlineEngine::new());
    let hybrid_engine = Arc::new(HybridTransliterationEngine::new(
        Arc::clone(&offline_engine),
        online_engine,
        Arc::clone(&history_db),
    ));

    // Background-load top 2,000 starter words from embedded OfflineCorpus.db
    let offline_bg = Arc::clone(&offline_engine);
    thread::spawn(move || {
        offline_bg.load_starter_dictionary();
    });

    // Build Slint Settings UI
    let ui = SettingsWindow::new().expect("Failed to initialize Slint Settings window");
    let ui_weak_wake = ui.as_weak();

    // Single-instance check (if already running, wakes existing instance & exits)
    let Some(_instance_guard) = system::SingleInstanceGuard::acquire_or_wake_existing(move || {
        let weak = ui_weak_wake.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(win) = weak.upgrade() {
                let _ = win.show();
                win.set_dark_mode(system::is_system_dark_mode());
                let mica = system::bring_slint_window_to_front(win.window());
                win.set_mica_supported(mica);
            }
        });
    }) else {
        return;
    };

    // Start Popup Window + Low-Level Keyboard Hook + Orchestrator
    let popup = Arc::new(PopupController::start(initial_prefs.clone()));
    let mut raw_hook = KeyboardHookService::new(initial_prefs.is_hook_enabled);
    raw_hook.start_hook();
    let hook = Arc::new(raw_hook);

    let ui_weak_hook = ui.as_weak();
    let _orchestrator = AppOrchestrator::start(
        hybrid_engine,
        Arc::clone(&history_db),
        Arc::clone(&hook),
        Arc::clone(&popup),
        Arc::clone(&prefs),
        move |enabled| {
            let weak = ui_weak_hook.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    win.set_is_enabled(enabled);
                }
            });
        },
    );

    // Populate initial UI state
    ui.set_dark_mode(system::is_system_dark_mode());
    ui.set_is_enabled(initial_prefs.is_hook_enabled);
    ui.set_run_at_startup(system::is_run_at_startup());
    ui.set_is_online_enabled(initial_prefs.is_online_engine_enabled);
    ui.set_is_fml_enabled(initial_prefs.is_fml_font_mode_enabled);
    ui.set_is_ml_enabled(initial_prefs.is_ml_font_mode_enabled);

    let (bg_r, bg_g, bg_b) = system::parse_rgb(&initial_prefs.popup_background_color, (0, 0, 0));
    ui.set_bg_r(bg_r);
    ui.set_bg_g(bg_g);
    ui.set_bg_b(bg_b);

    let (txt_r, txt_g, txt_b) = system::parse_rgb(&initial_prefs.popup_text_color, (255, 255, 255));
    ui.set_txt_r(txt_r);
    ui.set_txt_g(txt_g);
    ui.set_txt_b(txt_b);

    ui.set_popup_font_size(initial_prefs.popup_font_size as i32);
    ui.set_popup_opacity_pct((initial_prefs.popup_opacity * 100.0).round() as i32);

    // Wire UI callbacks
    {
        let weak = ui.as_weak();
        ui.on_drag_window_requested(move || {
            if let Some(w) = weak.upgrade() {
                system::drag_window(w.window());
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_minimize_requested(move || {
            if let Some(w) = weak.upgrade() {
                system::minimize_window(w.window());
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_close_requested_by_button(move || {
            if let Some(w) = weak.upgrade() {
                system::hide_window(w.window());
            }
        });
    }

    {
        let prefs = Arc::clone(&prefs);
        let hook = Arc::clone(&hook);
        ui.on_toggle_enabled(move |val| {
            hook.set_enabled(val);
            if let Ok(mut p) = prefs.write() {
                p.is_hook_enabled = val;
                let _ = p.save();
            }
        });
    }

    ui.on_toggle_startup(|val| {
        system::set_run_at_startup(val);
    });

    {
        let prefs = Arc::clone(&prefs);
        ui.on_toggle_online(move |val| {
            if let Ok(mut p) = prefs.write() {
                p.is_online_engine_enabled = val;
                let _ = p.save();
            }
        });
    }

    {
        let prefs = Arc::clone(&prefs);
        let weak = ui.as_weak();
        ui.on_toggle_fml(move |val| {
            if let Ok(mut p) = prefs.write() {
                p.is_fml_font_mode_enabled = val;
                if val && p.is_ml_font_mode_enabled {
                    p.is_ml_font_mode_enabled = false;
                    if let Some(w) = weak.upgrade() {
                        w.set_is_ml_enabled(false);
                    }
                }
                let _ = p.save();
            }
        });
    }

    {
        let prefs = Arc::clone(&prefs);
        let weak = ui.as_weak();
        ui.on_toggle_ml(move |val| {
            if let Ok(mut p) = prefs.write() {
                p.is_ml_font_mode_enabled = val;
                if val && p.is_fml_font_mode_enabled {
                    p.is_fml_font_mode_enabled = false;
                    if let Some(w) = weak.upgrade() {
                        w.set_is_fml_enabled(false);
                    }
                }
                let _ = p.save();
            }
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_open_color_picker(move |which| {
            if let Some(w) = weak.upgrade() {
                let (r, g, b) = if which == 1 {
                    (w.get_bg_r(), w.get_bg_g(), w.get_bg_b())
                } else {
                    (w.get_txt_r(), w.get_txt_g(), w.get_txt_b())
                };
                let (h, s, v) = system::rgb_to_hsv(r, g, b);
                let (hr, hg, hb) = system::hsv_to_rgb(h, 1.0, 1.0);
                w.set_picker_h(h);
                w.set_picker_s(s);
                w.set_picker_v(v);
                w.set_picker_hue_color(slint::Color::from_rgb_u8(hr as u8, hg as u8, hb as u8));
                w.set_active_picker(which);
            }
        });
    }

    {
        let prefs = Arc::clone(&prefs);
        let popup = Arc::clone(&popup);
        let weak = ui.as_weak();
        ui.on_picker_hsv_changed(move |which, h, s, v| {
            let (r, g, b) = system::hsv_to_rgb(h, s, v);
            let (hr, hg, hb) = system::hsv_to_rgb(h, 1.0, 1.0);
            if let Some(w) = weak.upgrade() {
                w.set_picker_hue_color(slint::Color::from_rgb_u8(hr as u8, hg as u8, hb as u8));
                if which == 1 {
                    w.set_bg_r(r);
                    w.set_bg_g(g);
                    w.set_bg_b(b);
                } else {
                    w.set_txt_r(r);
                    w.set_txt_g(g);
                    w.set_txt_b(b);
                }
            }
            if let Ok(mut p) = prefs.write() {
                let hex = system::rgb_to_hex(r, g, b);
                if which == 1 {
                    p.popup_background_color = hex;
                } else {
                    p.popup_text_color = hex;
                }
                let _ = p.save();
                popup.send(PopupCommand::UpdatePreferences(p.clone()));
            }
        });
    }

    {
        let prefs = Arc::clone(&prefs);
        let popup = Arc::clone(&popup);
        ui.on_font_size_changed(move |size| {
            if let Ok(mut p) = prefs.write() {
                p.popup_font_size = (size as u32).clamp(10, 32);
                let _ = p.save();
                popup.send(PopupCommand::UpdatePreferences(p.clone()));
            }
        });
    }

    {
        let prefs = Arc::clone(&prefs);
        let popup = Arc::clone(&popup);
        ui.on_opacity_changed(move |pct| {
            if let Ok(mut p) = prefs.write() {
                p.popup_opacity = (pct as f64 / 100.0).clamp(0.1, 1.0);
                let _ = p.save();
                popup.send(PopupCommand::UpdatePreferences(p.clone()));
            }
        });
    }

    {
        let db = Arc::clone(&history_db);
        let weak = ui.as_weak();
        let clear_timer = RcTimer::default();
        ui.on_clear_history_clicked(move || {
            let _ = db.clear_history();
            if let Some(w) = weak.upgrade() {
                w.set_history_status("History cleared successfully!".into());
                let w_timer = weak.clone();
                clear_timer.start_once(Duration::from_secs(3), move || {
                    if let Some(win) = w_timer.upgrade() {
                        win.set_history_status("".into());
                    }
                });
            }
        });
    }

    ui.on_open_website_clicked(|| {
        system::open_url("https://winmozhi.com");
    });

    // Hide Settings window to tray instead of exiting
    ui.window().on_close_requested(|| CloseRequestResponse::HideWindow);

    // Setup System Tray Icon + Menu
    let tray_menu = Menu::new();
    let item_open = MenuItem::new("Open Settings", true, None);
    let item_quit = MenuItem::new("Quit Winmozhi", true, None);
    let _ = tray_menu.append(&item_open);
    let _ = tray_menu.append(&PredefinedMenuItem::separator());
    let _ = tray_menu.append(&item_quit);

    let _tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip("Winmozhi Manglish Keyboard")
        .with_icon(system::load_tray_icon())
        .build()
        .expect("Failed to create tray icon");

    let ui_weak_tray = ui.as_weak();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } = event
        {
            let weak = ui_weak_tray.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    let _ = win.show();
                    win.set_dark_mode(system::is_system_dark_mode());
                    let mica = system::bring_slint_window_to_front(win.window());
                    win.set_mica_supported(mica);
                }
            });
        }
    }));

    let open_id = item_open.id().clone();
    let quit_id = item_quit.id().clone();
    let ui_weak_menu = ui.as_weak();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if event.id == open_id {
            let weak = ui_weak_menu.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    let _ = win.show();
                    win.set_dark_mode(system::is_system_dark_mode());
                    let mica = system::bring_slint_window_to_front(win.window());
                    win.set_mica_supported(mica);
                }
            });
        } else if event.id == quit_id {
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        }
    })));

    // Show Settings on launch + auto-open tutorial on first run
    let _ = ui.show();
    let mica = system::bring_slint_window_to_front(ui.window());
    ui.set_mica_supported(mica);
    if initial_prefs.is_first_run {
        if let Ok(mut p) = prefs.write() {
            p.is_first_run = false;
            let _ = p.save();
        }
        ui.set_show_guide(true);
    }

    slint::run_event_loop_until_quit().expect("Event loop failed");
}

#[derive(Default)]
struct RcTimer(std::rc::Rc<Timer>);

impl RcTimer {
    fn start_once(&self, duration: Duration, f: impl FnMut() + 'static) {
        self.0.start(TimerMode::SingleShot, duration, f);
    }
}