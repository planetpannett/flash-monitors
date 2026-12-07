//! Flash Monitors Setup – installs, updates and uninstalls Flash Monitors.
//!
//!   FlashMonitors-Setup-x.y.z.exe            the install wizard
//!   FlashMonitors-Setup-x.y.z.exe --silent   install/update with the usual choices, no window
//!   ... --silent --launch                    the same, then start Flash Monitors (used by the
//!                                            app's "Check for updates")
//!   uninstall.exe --uninstall [--silent]     (Apps & features runs this) the uninstall wizard
//!   FlashMonitorsSetup.exe --pack <FlashMonitors.exe> <out.exe>
//!                                            build-installer.bat: packs the app into the setup
//!
//! FlashMonitors.exe travels inside the setup exe (appended to the end of it), so the setup is
//! one file. It installs for the current user only – no admin prompt.
#![windows_subsystem = "windows"]

mod install;
mod shell;
mod wizard;

#[path = "../ui/theme.rs"]
#[allow(dead_code)]
mod theme;

use install::{Found, Payload, Plan, Progress, Reporter};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use wizard::{Mode, Wizard};

const SETUP_MUTEX: &str = "Local\\FlashMonitors.Setup";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a.eq_ignore_ascii_case(flag));
    let value_of =
        |flag: &str| args.iter().position(|a| a.eq_ignore_ascii_case(flag)).and_then(|i| args.get(i + 1)).cloned();

    if let Some(i) = args.iter().position(|a| a == "--pack") {
        std::process::exit(pack(&args[i + 1..]));
    }

    let silent = has("--silent") || has("/S") || has("/VERYSILENT");

    if has("--uninstall") {
        match value_of("--dir") {
            Some(dir) => uninstall(PathBuf::from(dir), silent),
            None => relaunch_uninstaller_from_temp(silent),
        }
        return;
    }

    install(silent, has("--launch"));
}

fn pack(args: &[String]) -> i32 {
    shell::attach_console();
    let (Some(app), Some(out)) = (args.first(), args.get(1)) else {
        eprintln!("usage: FlashMonitorsSetup.exe --pack <FlashMonitors.exe> <output setup.exe>");
        return 2;
    };
    match install::pack(PathBuf::from(app).as_path(), PathBuf::from(out).as_path()) {
        Ok(bytes) => {
            println!("Packed {app} into {out} ({:.1} MB)", bytes as f64 / 1_048_576.0);
            0
        }
        Err(e) => {
            eprintln!("Packing failed: {e}");
            1
        }
    }
}

fn window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(wizard::LOGO).ok()?.to_rgba8();
    let (w, h) = (img.width(), img.height());
    Some(egui::IconData { rgba: img.into_raw(), width: w, height: h })
}

fn open_window(title: &str, make: impl FnOnce(&eframe::CreationContext<'_>) -> Wizard + 'static) {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([720.0, 500.0])
        .with_resizable(false)
        .with_maximize_button(false);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    if let Err(e) = eframe::run_native(title, options, Box::new(move |cc| Ok(Box::new(make(cc))))) {
        shell::message_box(title, &format!("The setup window couldn't open:\n\n{e}"));
    }
}

fn install(silent: bool, launch: bool) {
    if shell::already_running(SETUP_MUTEX) {
        if !silent {
            shell::message_box(wizard::INSTALL_TITLE, "Flash Monitors Setup is already open.");
        }
        return;
    }
    let payload = match Payload::load() {
        Ok(p) => p.map(Arc::new),
        Err(e) => {
            if !silent {
                shell::message_box(wizard::INSTALL_TITLE, &format!("Setup couldn't read itself:\n\n{e}"));
            }
            return;
        }
    };
    let found = Found::detect();

    if silent {
        // updates without asking: same folder, same shortcuts, same startup choice
        let Some(payload) = payload else { std::process::exit(2) };
        let dir = found.previous_location().unwrap_or_else(install::default_dir);
        let app_dir = dir.clone();
        let plan = Plan {
            start_menu: true,
            desktop: !found.anything() || install::desktop_shortcut_exists(),
            startup: found.startup_setting(&dir).unwrap_or(true),
            dir,
            found,
            payload,
        };
        let progress = Arc::new(Mutex::new(Progress::new(&install::INSTALL_STEPS)));
        install::run_install(plan, Reporter { progress: progress.clone(), ctx: None, pace: false });
        let error = progress.lock().map(|p| p.error.clone()).unwrap_or_else(|_| Some("unknown error".into()));
        if launch {
            match &error {
                None => {
                    let _ = std::process::Command::new(app_dir.join(install::APP_EXE)).current_dir(&app_dir).spawn();
                }
                Some(e) => {
                    shell::message_box(wizard::INSTALL_TITLE, &format!("The update couldn't be installed:\n\n{e}"))
                }
            }
        }
        std::process::exit(if error.is_some() { 1 } else { 0 });
    }

    open_window(wizard::INSTALL_TITLE, move |cc| Wizard::new(cc, Mode::Install, found, payload, PathBuf::new()));
}

/// uninstall.exe lives in the folder it removes, so it hands over to a copy of itself in %TEMP%.
fn relaunch_uninstaller_from_temp(silent: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let temp = std::env::temp_dir().join(format!("FlashMonitors-Uninstall-{}.exe", std::process::id()));
    let mut cmd = match std::fs::copy(&exe, &temp) {
        Ok(_) => std::process::Command::new(&temp),
        Err(_) => std::process::Command::new(&exe), // run in place; uninstall.exe stays behind
    };
    cmd.arg("--uninstall").arg("--dir").arg(&dir);
    if silent {
        cmd.arg("--silent");
    }
    if cmd.spawn().is_err() {
        uninstall(dir, silent);
    }
}

fn uninstall(dir: PathBuf, silent: bool) {
    let cleanup_self = || {
        if let Ok(me) = std::env::current_exe() {
            let name = me.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if name.starts_with("FlashMonitors-Uninstall-") {
                shell::delete_after_exit(&me);
            }
        }
    };
    if shell::already_running(SETUP_MUTEX) {
        if !silent {
            shell::message_box(wizard::UNINSTALL_TITLE, "Flash Monitors Setup is already open.");
        }
        cleanup_self();
        return;
    }

    if silent {
        let progress = Arc::new(Mutex::new(Progress::new(&install::UNINSTALL_STEPS)));
        install::run_uninstall(dir, false, Reporter { progress, ctx: None, pace: false });
    } else {
        let found = Found::default();
        open_window(wizard::UNINSTALL_TITLE, move |cc| Wizard::new(cc, Mode::Uninstall, found, None, dir));
    }
    cleanup_self();
}
