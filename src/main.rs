//! Flash Monitors – plays fullscreen games on any monitor by switching the primary display when
//! a game starts (and the iCUE profile, if you like), and switching back when it closes.
//!
//! FlashMonitors.exe runs as two programs:
//!   * the background part (no arguments / --startup): tray icon, game watching, monitor and
//!     iCUE switching. It has no window, so nothing graphical runs while you play;
//!   * the settings window (--ui): only runs while it's open; closing it ends it.
//! They share settings.json; the background part reloads it whenever it changes.
#![windows_subsystem = "windows"]

mod audio;
mod background;
mod backup;
mod displays;
mod dnd;
mod icons;
mod icue;
mod launch;
mod log;
mod paths;
mod procs;
mod scanner;
mod settings;
mod steam;
mod system;
mod ui;
mod update;
mod watcher;
mod win;

fn main() {
    // settings.json, icon-cache and the log live next to the exe (or in %APPDATA% if that
    // folder can't be written to, e.g. Program Files)
    let _ = std::env::set_current_dir(system::data_dir());
    // first run of a fresh install: bring over settings from the copy that ran before
    system::import_old_settings();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ui_mode = args.iter().any(|a| a == "--ui");
    let log_enabled = settings::try_load().map(|s| s.crash_log_enabled()).unwrap_or(true);
    log::setup(if ui_mode { "Settings" } else { "Core" }, log_enabled);
    system::set_app_id();

    let result = std::panic::catch_unwind(|| {
        let settings = displays::migrate();

        if let Some(i) = args.iter().position(|a| a == "--launch-game") {
            if let Some(game) = args.get(i + 1) {
                // anything after the game is the command to run (Steam's %command%)
                let rest: Vec<String> = args[i + 2..].to_vec();
                std::process::exit(launch::run(settings, game, &rest));
            }
        }

        if ui_mode {
            ui::run();
        } else {
            background::run(!args.iter().any(|a| a == "--startup"), settings);
        }
    });
    if let Err(e) = result {
        let msg = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "unknown error".into());
        win::message_box("Flash Monitors", &format!("Something went wrong:\n\n{msg}"));
    }
}
