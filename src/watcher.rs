//! Watches for tracked games starting, switches the primary monitor (and iCUE profile), and
//! switches back to the desktop monitor once no tracked game is running any more.
//!
//! Games are recognised by exe name, and games added from a scan also by install folder (so
//! launcher stubs, or a game whose exe was guessed wrongly, still trigger the switch). The
//! settings window is a separate program; settings.json is reloaded whenever it changes.
use crate::audio;
use crate::displays;
use crate::dnd;
use crate::icue::Switcher;
use crate::log::trace;
use crate::paths;
use crate::procs::{self, Proc};
use crate::settings::{self, AudioDevice, Game, Settings};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(250);
const SUSPEND_FOR: Duration = Duration::from_millis(2500);
/// How long a game stays paused after its monitor was switched.
const SETTLE: Duration = Duration::from_millis(700);
const DEBOUNCE: Duration = Duration::from_secs(2);
/// If the watcher hasn't come round its loop for this long, the log says what it was doing.
const STUCK_AFTER: Duration = Duration::from_secs(20);

// ------------------------------------------------------------------ watchdog

static STARTED: OnceLock<Instant> = OnceLock::new();
/// When the watcher last came round its loop (ms since STARTED).
static BEAT: AtomicU64 = AtomicU64::new(0);
/// What the watcher is doing right now, for the "stuck" message.
static STEP: Mutex<&'static str> = Mutex::new("starting");

fn now_ms() -> u64 {
    STARTED.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn step(what: &'static str) {
    if let Ok(mut s) = STEP.lock() {
        *s = what;
    }
}

fn beat() {
    BEAT.store(now_ms(), Ordering::Relaxed);
    step("waiting");
}

/// Logs when the watcher stops responding (and when it recovers), so a freeze shows up in
/// the log with what it was doing.
fn spawn_watchdog(stop: Arc<AtomicBool>) {
    let _ = thread::Builder::new().name("Watchdog".into()).spawn(move || {
        let mut reported = false;
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(5));
            let idle = now_ms().saturating_sub(BEAT.load(Ordering::Relaxed));
            if idle >= STUCK_AFTER.as_millis() as u64 {
                if !reported {
                    reported = true;
                    let what = STEP.lock().map(|s| *s).unwrap_or("?");
                    trace(&format!("game watcher hasn't responded for {} s (while: {what})", idle / 1000));
                }
            } else if reported {
                reported = false;
                trace("game watcher is responding again");
            }
        }
    });
}

// ------------------------------------------------------------------ sound output

/// Sound switches run on their own thread, so a slow or stuck sound device can never hold up
/// the monitor switch or noticing that a game has closed.
enum SoundReq {
    /// switch to this device; remember the current default first if `restore`
    Game { device: AudioDevice, restore: bool },
    /// switch back: to what was the default before (if `restore`), else to `device`
    Desktop { device: Option<AudioDevice>, restore: bool },
}

fn spawn_sound() -> mpsc::Sender<SoundReq> {
    let (tx, rx) = mpsc::channel::<SoundReq>();
    let _ = thread::Builder::new().name("Sound".into()).spawn(move || {
        let mut prev: Option<String> = None;
        for req in rx {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match req {
                SoundReq::Game { device, restore } => {
                    trace(&format!("sound output: switching to {}", device.name));
                    prev = if restore { audio::default_id() } else { None };
                    audio::switch_to(&device.id, &device.name);
                }
                SoundReq::Desktop { device, restore } => {
                    let before = prev.take();
                    if restore {
                        if let Some(id) = before {
                            let name = audio::name_of(&id).unwrap_or_else(|| "the previous device".into());
                            trace(&format!("sound output: switching back to {name}"));
                            audio::switch_to(&id, &name);
                        }
                    } else if let Some(d) = device {
                        trace(&format!("sound output: switching back to {}", d.name));
                        audio::switch_to(&d.id, &d.name);
                    }
                }
            }));
            if r.is_err() {
                trace("sound output: recovered from an error");
            }
        }
    });
    tx
}

// ------------------------------------------------------------------ pausing a game

/// A game paused while its monitor is switched. It's resumed once, by whichever comes first:
/// `resume_after`, or a timer in case the switch gets stuck. A note of it is kept in a file, so
/// if Flash Monitors is closed in between, the game is resumed the next time it starts.
struct Paused {
    pid: u32,
    done: Arc<AtomicBool>,
}

fn paused_file() -> std::path::PathBuf {
    std::env::temp_dir().join("FlashMonitors-paused.txt")
}

fn resume_once(pid: u32, done: &AtomicBool) {
    if !done.swap(true, Ordering::SeqCst) {
        procs::resume(pid);
        let _ = std::fs::remove_file(paused_file());
    }
}

impl Paused {
    fn pause(pid: u32, name: &str) -> Option<Paused> {
        let started = procs::started_at(pid)?;
        // the note first: a pause nobody knows about could never be undone
        if std::fs::write(paused_file(), format!("{pid} {started}")).is_err() {
            trace(&format!("not pausing {name}: couldn't keep a note of it"));
            return None;
        }
        if !procs::suspend(pid) {
            let _ = std::fs::remove_file(paused_file());
            return None;
        }
        let p = Paused { pid, done: Arc::new(AtomicBool::new(false)) };
        let done = p.done.clone();
        let timer = thread::Builder::new().name("Resume".into()).spawn(move || {
            thread::sleep(SUSPEND_FOR);
            resume_once(pid, &done);
        });
        if timer.is_err() {
            resume_once(pid, &p.done);
        }
        Some(p)
    }

    fn resume_after(self, wait: Duration) {
        if wait.is_zero() {
            return resume_once(self.pid, &self.done);
        }
        // (if this thread can't start, the timer resumes it)
        let _ = thread::Builder::new().name("Resume soon".into()).spawn(move || {
            thread::sleep(wait);
            resume_once(self.pid, &self.done);
        });
    }
}

/// Resume a game left paused because Flash Monitors was closed at that very moment.
fn resume_left_over() {
    let Ok(text) = std::fs::read_to_string(paused_file()) else { return };
    let _ = std::fs::remove_file(paused_file());
    let mut p = text.split_whitespace();
    let (Some(pid), Some(started)) = (p.next().and_then(|v| v.parse::<u32>().ok()), p.next().and_then(|v| v.parse::<u64>().ok())) else {
        return;
    };
    // the same process, not a newer one that got its number
    if procs::started_at(pid) == Some(started) && procs::resume(pid) {
        trace("resumed a game that was left paused");
    }
}

/// Lookup tables for "which game does this process belong to".
pub struct Tables {
    by_name: HashMap<String, usize>,
    folders: Vec<(String, usize)>, // most specific folder first
}

impl Tables {
    pub fn new(games: &[Game]) -> Self {
        let mut by_name = HashMap::new();
        for (i, g) in games.iter().enumerate() {
            if !g.process_name.is_empty() {
                by_name.entry(g.process_name.to_lowercase()).or_insert(i);
            }
        }
        let mut folders: Vec<(String, usize)> = games
            .iter()
            .enumerate()
            .filter_map(|(i, g)| g.folder.as_deref().filter(|f| !f.is_empty()).map(|f| (paths::folder_prefix(f), i)))
            .collect();
        folders.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        Tables { by_name, folders }
    }

    pub fn needs_paths(&self) -> bool {
        !self.folders.is_empty()
    }

    /// Index of the game a process belongs to: by exe name first, then by install folder.
    pub fn game_for(&self, name: &str, exe_path: Option<&str>) -> Option<usize> {
        if let Some(&i) = self.by_name.get(&name.to_lowercase()) {
            return Some(i);
        }
        let p = paths::norm(exe_path?);
        self.folders.iter().find(|(prefix, _)| p.starts_with(prefix.as_str())).map(|(_, i)| *i)
    }
}

/// Process exe paths, looked up once per process.
#[derive(Default)]
pub struct PathCache(HashMap<u32, Option<String>>);

impl PathCache {
    pub fn get(&mut self, pid: u32) -> Option<String> {
        self.0.entry(pid).or_insert_with(|| procs::image_path(pid)).clone()
    }
    pub fn retain(&mut self, alive: &HashSet<u32>) {
        self.0.retain(|pid, _| alive.contains(pid));
    }
}

/// Paths (ids) of the given games that currently have a process running.
pub fn running_game_paths(games: &[Game], procs: &[Proc], cache: &mut PathCache) -> HashSet<String> {
    let tables = Tables::new(games);
    let mut running = HashSet::new();
    for p in procs {
        let path = if tables.needs_paths() { cache.get(p.pid) } else { None };
        if let Some(i) = tables.game_for(&p.name, path.as_deref()) {
            running.insert(games[i].path.clone());
        }
    }
    running
}

struct State {
    settings: Arc<RwLock<Settings>>,
    switcher: Switcher,
    games: Vec<Game>,
    tables: Tables,
    active: Vec<Game>, // games we switched for, most recent last
    last_switch: Option<Instant>,
    pending_restore: Option<String>, // desktop display we couldn't switch back to (disconnected)
    sound: mpsc::Sender<SoundReq>,
    mtime: Option<std::time::SystemTime>,
    paths: PathCache,
    /// Do Not Disturb was switched on for the games: what to put back when they close
    dnd_before: Option<u32>,
}

impl State {
    fn reload_if_changed(&mut self) {
        let m = settings::mtime();
        if m == self.mtime {
            return;
        }
        let Ok(new) = settings::try_load() else { return }; // half-written: try again shortly
        self.mtime = m;
        crate::log::set_enabled(new.crash_log_enabled());
        trace("settings changed - reloading");
        if new.profile("game").is_some() || new.profile("desktop").is_some() {
            self.switcher.warm_up();
        }
        self.games = new.games.clone();
        self.tables = Tables::new(&self.games);
        // pick up monitor changes for games that are running now
        let by_path: HashMap<&str, &Game> = self.games.iter().map(|g| (g.path.as_str(), g)).collect();
        self.active = self.active.iter().filter_map(|g| by_path.get(g.path.as_str()).map(|g| (*g).clone())).collect();
        if let Ok(mut s) = self.settings.write() {
            *s = new;
        }
    }

    /// Tell the window which game is running and which monitor it's on (or that none is).
    fn publish_status(&self) {
        let status = self.active.last().map(|g| {
            let label = self
                .settings
                .read()
                .ok()
                .and_then(|s| displays::label_for_key(&displays::current(), &s, g.monitor.as_deref()))
                .unwrap_or_else(|| "its monitor".into());
            (g.name.clone(), label)
        });
        write_status(status);
    }

    /// First game started: switch the sound output (on the Sound thread).
    fn game_audio(&self) {
        let Some(s) = self.settings.read().ok().map(|s| s.clone()) else { return };
        let restore = s.restore_previous_audio();
        let Some(device) = s.game_audio.filter(|d| !d.id.is_empty()) else { return };
        let _ = self.sound.send(SoundReq::Game { device, restore });
    }

    /// Last game closed: switch the sound output back (on the Sound thread).
    fn desktop_audio(&self) {
        let Some(s) = self.settings.read().ok().map(|s| s.clone()) else { return };
        let restore = s.restore_previous_audio();
        let device = s.desktop_audio.filter(|d| !d.id.is_empty());
        if restore || device.is_some() {
            let _ = self.sound.send(SoundReq::Desktop { device, restore });
        }
    }

    /// First game started: Do Not Disturb on, if switched on in Settings.
    fn begin_dnd(&mut self) {
        let on = self.settings.read().map(|s| s.dnd_enabled()).unwrap_or(false);
        if on && self.dnd_before.is_none() {
            self.dnd_before = dnd::begin();
        }
    }

    /// Last game closed (or Flash Monitors is stopping): put Do Not Disturb back.
    fn end_dnd(&mut self) {
        if let Some(before) = self.dnd_before.take() {
            dnd::end(before);
        }
    }

    fn desktop_monitor(&self) -> Option<String> {
        self.settings.read().ok().and_then(|s| s.default_monitor.clone())
    }

    fn on_game_started(&mut self, game: Game, pid: u32) {
        trace(&format!("process started for game: {} (pid {pid})", game.name));
        if self.active.iter().any(|g| g.path == game.path) {
            return; // already running (e.g. a launcher stub starting the real game)
        }
        // pause the game while the displays are reconfigured, so it starts on the new primary
        step("pausing the game");
        let paused = Paused::pause(pid, &game.name);
        // the game's own monitor, else the "game monitor" from Settings
        let monitor = game
            .monitor
            .clone()
            .filter(|m| !m.is_empty())
            .or_else(|| self.settings.read().ok().and_then(|s| s.game_monitor.clone()));
        self.active.push(game);
        self.pending_restore = None; // a new game takes over

        // monitor first: it matters most, and the game is paused for it
        step("switching the monitor");
        let switched =
            self.last_switch.map(|t| t.elapsed() > DEBOUNCE).unwrap_or(true) && displays::set_monitor(monitor.as_deref());
        if switched {
            self.last_switch = Some(Instant::now());
        }
        if let Some(p) = paused {
            // a moment for Windows to finish moving the main display; none if nothing moved
            p.resume_after(if switched { SETTLE } else { Duration::ZERO });
        }
        if self.active.len() == 1 {
            step("switching the iCUE profile");
            self.switcher.switch("game");
            self.game_audio();
            step("switching on do not disturb");
            self.begin_dnd();
        }
        step("updating the status");
        self.publish_status();
    }

    fn check_active_games(&mut self, procs: &[Proc]) {
        if self.active.is_empty() {
            return;
        }
        let running = running_game_paths(&self.active, procs, &mut self.paths);
        let still: Vec<Game> = self.active.iter().filter(|g| running.contains(&g.path)).cloned().collect();
        if still.len() == self.active.len() {
            return;
        }
        let names: Vec<&str> = still.iter().map(|g| g.name.as_str()).collect();
        trace(&format!("game(s) closed; still running: {names:?}"));
        step("switching back");
        self.active = still;
        if let Some(last) = self.active.last() {
            let m = last.monitor.clone();
            displays::set_monitor(m.as_deref()); // go to the most recent game's monitor
        } else {
            self.switcher.switch("desktop");
            self.restore_desktop();
            self.desktop_audio();
            self.end_dnd();
        }
        self.publish_status();
    }

    fn restore_desktop(&mut self) {
        let target = self.desktop_monitor();
        if displays::find(&displays::current(), target.as_deref()).is_none() {
            if target.is_some() {
                trace("desktop monitor not connected: switching back when it reconnects");
            }
            self.pending_restore = target; // not connected right now: switch back when it returns
            return;
        }
        displays::set_monitor(target.as_deref());
        self.pending_restore = None;
    }

    fn retry_pending_restore(&mut self) {
        if self.pending_restore.is_none() || !self.active.is_empty() {
            return;
        }
        let target = self.pending_restore.clone();
        if displays::find(&displays::current(), target.as_deref()).is_some() {
            trace("desktop monitor reconnected: switching back");
            displays::set_monitor(target.as_deref());
            self.pending_restore = None;
        }
    }
}

// ------------------------------------------------------------------ status for the window

/// Where the background part tells the window what's running (a small file in %TEMP%).
fn status_file() -> std::path::PathBuf {
    std::env::temp_dir().join("FlashMonitors-status.json")
}

/// Save the running game and its monitor's label; None = no game running.
pub fn write_status(status: Option<(String, String)>) {
    let v = match status {
        Some((game, monitor)) => serde_json::json!({ "game": game, "monitor": monitor }),
        None => serde_json::json!({}),
    };
    let _ = std::fs::write(status_file(), v.to_string());
}

/// The running game and its monitor's label, if a game is running.
pub fn read_status() -> Option<(String, String)> {
    let text = std::fs::read_to_string(status_file()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some((v.get("game")?.as_str()?.to_string(), v.get("monitor")?.as_str()?.to_string()))
}

pub fn spawn(settings: Arc<RwLock<Settings>>, switcher: Switcher, stop: Arc<AtomicBool>) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("GameWatcher".into())
        .spawn(move || {
            write_status(None); // nothing running yet
            resume_left_over();
            beat();
            spawn_watchdog(stop.clone());
            let games = settings.read().map(|s| s.games.clone()).unwrap_or_default();
            let mut st = State {
                tables: Tables::new(&games),
                games,
                settings,
                switcher,
                active: Vec::new(),
                last_switch: None,
                pending_restore: None,
                sound: spawn_sound(),
                mtime: settings::mtime(),
                paths: PathCache::default(),
                dnd_before: None,
            };
            // processes already running when we start are not "new"
            let mut known: HashSet<u32> = procs::snapshot().iter().map(|p| p.pid).collect();
            let mut last_slow = Instant::now();
            let mut last_restore_check = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                beat();
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    step("checking processes");
                    let procs = procs::snapshot();
                    let alive: HashSet<u32> = procs.iter().map(|p| p.pid).collect();
                    for p in procs.iter().filter(|p| !known.contains(&p.pid)) {
                        let path = if st.tables.needs_paths() { st.paths.get(p.pid) } else { None };
                        if let Some(i) = st.tables.game_for(&p.name, path.as_deref()) {
                            let game = st.games[i].clone();
                            st.on_game_started(game, p.pid);
                        }
                    }
                    st.paths.retain(&alive);
                    known = alive;

                    if last_slow.elapsed() >= Duration::from_secs(1) {
                        last_slow = Instant::now();
                        step("reloading settings");
                        st.reload_if_changed();
                    }
                    step("checking running games");
                    st.check_active_games(&procs);
                    if last_restore_check.elapsed() >= Duration::from_secs(2) {
                        last_restore_check = Instant::now();
                        step("checking the desktop monitor");
                        st.retry_pending_restore();
                    }
                }));
                if result.is_err() {
                    trace("game watcher: recovered from an error");
                }
                thread::sleep(POLL);
            }
            st.end_dnd(); // don't leave notifications off if Flash Monitors closes mid-game
        })
        .expect("couldn't start the game watcher")
}
