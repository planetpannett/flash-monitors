//! The background part: tray icon, game watching, monitor and iCUE switching. No window –
//! the settings window is a separate process that only runs while it's open.
use crate::displays;
use crate::icue::{ProfileFn, Switcher};
use crate::log::trace;
use crate::settings::Settings;
use crate::system;
use crate::watcher;
use crate::win::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const TRAY: &[u8] = include_bytes!("../tray.png");

fn tray_icon_image() -> Option<tray_icon::Icon> {
    let img = image::load_from_memory(TRAY).ok()?.to_rgba8();
    let (w, h) = (img.width(), img.height());
    tray_icon::Icon::from_rgba(img.into_raw(), w, h).ok()
}

struct TrayMenu {
    open: MenuId,
    quit: MenuId,
    monitors: HashMap<MenuId, String>,
}

fn build_menu(displays: &[displays::Display]) -> (Menu, TrayMenu) {
    let menu = Menu::new();
    let open = MenuItem::new("Open Flash Monitors", true, None);
    let sub = Submenu::new("Set primary monitor", true);
    let mut monitors = HashMap::new();
    for d in displays {
        let text = if d.is_primary { format!("{}  ✓", d.label()) } else { d.label() };
        let item = MenuItem::new(text, true, None);
        monitors.insert(item.id().clone(), d.key.clone());
        let _ = sub.append(&item);
    }
    if displays.is_empty() {
        let _ = sub.append(&MenuItem::new("No displays found", false, None));
    }
    let quit = MenuItem::new("Quit", true, None);
    let _ = menu.append(&open);
    let _ = menu.append(&sub);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit);
    let ids = TrayMenu { open: open.id().clone(), quit: quit.id().clone(), monitors };
    (menu, ids)
}

pub fn run(open_window: bool, initial: Settings) {
    if system::already_running(system::CORE_MUTEX) {
        system::open_settings(); // already running in the tray: just show the window
        return;
    }
    system::sync_startup_entry(initial.startup);

    let shared = Arc::new(RwLock::new(initial));
    let for_profiles = shared.clone();
    let get_profile: ProfileFn =
        Arc::new(move |which: &str| for_profiles.read().ok().and_then(|s| s.profile(which).cloned()));
    let switcher = Switcher::new(get_profile);
    {
        let s = shared.read().unwrap();
        if s.profile("game").is_some() || s.profile("desktop").is_some() {
            switcher.warm_up();
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    let watcher = watcher::spawn(shared.clone(), switcher.clone(), stop.clone());

    // ---- tray icon (needs a message loop on this thread), with a dark menu like the app
    system::dark_menus();
    let mut current = displays::current();
    let (tray_menu, mut menu) = build_menu(&current);
    let mut builder = TrayIconBuilder::new()
        .with_tooltip("Flash Monitors")
        .with_menu(Box::new(tray_menu))
        .with_menu_on_left_click(false);
    if let Some(icon) = tray_icon_image() {
        builder = builder.with_icon(icon);
    }
    let tray: Option<TrayIcon> = match builder.build() {
        Ok(t) => Some(t),
        Err(e) => {
            trace(&format!("couldn't create the tray icon: {e}"));
            None
        }
    };

    let mut ui_child: Option<std::process::Child> = None;
    if open_window {
        ui_child = system::open_settings();
    }

    let menu_rx = MenuEvent::receiver();
    let tray_rx = TrayIconEvent::receiver();
    let mut last_display_check = Instant::now();
    let mut quit = false;
    while !quit {
        unsafe {
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 200, QS_ALLINPUT);
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    quit = true;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Ok(ev) = menu_rx.try_recv() {
            if ev.id == menu.open {
                ui_child = system::open_settings().or(ui_child.take());
            } else if ev.id == menu.quit {
                quit = true;
            } else if let Some(key) = menu.monitors.get(&ev.id).cloned() {
                displays::set_monitor(Some(&key));
                last_display_check = Instant::now() - Duration::from_secs(10); // refresh the ✓ soon
            }
        }
        while let Ok(ev) = tray_rx.try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                ui_child = system::open_settings().or(ui_child.take());
            }
        }
        // keep "Set primary monitor" in step with connected displays
        if last_display_check.elapsed() >= Duration::from_secs(3) {
            last_display_check = Instant::now();
            let now = displays::current();
            if now != current {
                current = now;
                let (new_menu, ids) = build_menu(&current);
                menu = ids;
                if let Some(t) = &tray {
                    t.set_menu(Some(Box::new(new_menu)));
                }
            }
        }
    }

    trace("quitting");
    stop.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    watcher::write_status(None);
    switcher.stop();
    if let Some(mut c) = ui_child {
        if matches!(c.try_wait(), Ok(None)) {
            let _ = c.kill();
        }
    }
    drop(tray);
}
