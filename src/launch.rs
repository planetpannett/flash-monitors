//! --launch-game <name or path> [command…]
//!
//! Switch to the game's monitor, run it, wait for it (and anything from its folder) to exit,
//! then switch back. Anything after the game is run instead of the game's own exe – e.g.
//! Steam launch options:  "C:\…\FlashMonitors.exe" --launch-game "Cyberpunk 2077" %command%
use crate::displays;
use crate::icue::{ProfileFn, Switcher};
use crate::paths;
use crate::settings::Settings;
use crate::watcher::{running_game_paths, PathCache};
use crate::win::message_box;
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

pub fn run(settings: Settings, game_arg: &str, command: &[String]) -> i32 {
    let games = &settings.games;
    let (game, path) = if std::path::Path::new(game_arg).exists() {
        let exe = paths::file_name(game_arg).to_lowercase();
        (games.iter().find(|g| g.process_name.to_lowercase() == exe).cloned(), game_arg.to_string())
    } else {
        match games.iter().find(|g| g.name == game_arg) {
            Some(g) => (Some(g.clone()), g.path.clone()),
            None => {
                message_box("Flash Monitors", &format!("No game called \"{game_arg}\" in your list."));
                return 1;
            }
        }
    };

    let profiles = settings.clone();
    let get_profile: ProfileFn = Arc::new(move |which: &str| profiles.profile(which).cloned());
    let switcher = Switcher::new(get_profile);

    if let Some(g) = &game {
        if displays::set_monitor(g.monitor.as_deref()) {
            sleep(Duration::from_secs(2));
        }
        switcher.switch("game");
    }

    let status = if let Some((program, args)) = command.split_first() {
        std::process::Command::new(program).args(args).status()
    } else {
        std::process::Command::new(&path).current_dir(paths::parent(&path)).status()
    };
    if let Err(e) = status {
        message_box("Flash Monitors", &format!("Couldn't start the game:\n\n{e}"));
    }

    // Some games are launched via a stub that exits immediately: wait for the real process too
    if let Some(g) = &game {
        let one = [g.clone()];
        let mut cache = PathCache::default();
        loop {
            let procs = crate::procs::snapshot();
            if running_game_paths(&one, &procs, &mut cache).is_empty() {
                break;
            }
            sleep(Duration::from_secs(2));
        }
    }

    switcher.switch("desktop");
    displays::set_monitor(settings.default_monitor.as_deref());
    sleep(Duration::from_secs(3)); // let the iCUE switch finish before exiting
    switcher.stop();
    0
}
