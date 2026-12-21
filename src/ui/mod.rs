//! The Flash Monitors window (FlashMonitors.exe --ui). Only runs while it's open; everything it
//! changes is saved to settings.json, which the background part picks up within a second.
//!
//! The window has no Windows title bar: the header is the drag area (double-click it to
//! maximise) and minimise / maximise / close sit in the app's top-right corner.
mod icon_store;
mod monitors;
mod scan;
mod theme;

use crate::backup;
use crate::displays::{self, Display};
use crate::icons;
use crate::icue;
use crate::log::trace;
use crate::paths;
use crate::settings::{self, AudioDevice, Game, Profile, Settings};
use crate::system;
use crate::update;
use crate::win::message_box;
use egui::viewport::ResizeDirection;
use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, Id, Layout, Margin, Order, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2, ViewportCommand,
};
use icon_store::IconStore;
use scan::{ScanAction, ScanState};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use theme::{Icon, Kind, Pal, WindowButton};

const ICUE_OFF: &str = "Don't change";

/// Look for installed games that aren't in the list or hidden yet (in the background, a few
/// seconds after the window opens). Sends their folder keys.
fn start_new_games_check(ctx: &egui::Context) -> std::sync::mpsc::Receiver<Vec<String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let _ = std::thread::Builder::new().name("NewGames".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        let found = std::panic::catch_unwind(|| crate::scanner::scan_all(&|_: &str| {})).unwrap_or_default();
        let s = settings::load();
        let keys: Vec<String> = found
            .iter()
            .filter(|g| !scan::is_already_added(&s, &g.exe, &g.folder))
            .map(scan::key)
            .filter(|k| !s.hidden_games.contains(k))
            .collect();
        trace(&format!("new games check: {} found, {} not added yet", found.len(), keys.len()));
        let _ = tx.send(keys);
        ctx.request_repaint();
    });
    rx
}
const GITHUB_PAGE: &str = "https://github.com/planetpannett/flash-monitors";
const LOGO: &[u8] = include_bytes!("../../logo.png");
const DROPDOWN_W: f32 = 262.0;
const ALL_LAUNCHERS: &str = "All games";
const NOT_INSTALLED: &str = "Not installed";

/// The game list views: (settings value, label, icon), smallest first.
const THEMES: [(&str, &str); 3] = [("auto", "Auto"), ("light", "Light"), ("dark", "Dark")];

/// Is Windows set to light mode for apps? (Settings > Personalisation > Colours)
fn windows_uses_light_theme() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|v| v != 0)
        .unwrap_or(false)
}

const VIEWS: [(&str, &str, Icon); 4] = [
    ("compact", "Compact", Icon::ViewCompact),
    ("standard", "Standard", Icon::ViewStandard),
    ("large", "Large", Icon::ViewLarge),
    ("tiles", "Tiles", Icon::ViewTiles),
];

/// Sizes for a game row in the Compact, Standard and Large views.
#[derive(Clone, Copy)]
struct RowStyle {
    icon: f32,
    name: f32,
    sub: f32,
    dropdown_w: f32,
    remove: f32,
    pad_x: f32,
    pad_y: f32,
    radius: f32,
    gap: f32,
    spacing: f32,
    one_line: bool,
}

impl RowStyle {
    fn for_view(view: &str) -> Self {
        match view {
            "compact" => RowStyle {
                icon: 24.0,
                name: 13.0,
                sub: 11.5,
                dropdown_w: 220.0,
                remove: 30.0,
                pad_x: 8.0,
                pad_y: 6.0,
                radius: 9.0,
                gap: 10.0,
                spacing: 6.0,
                one_line: true,
            },
            "large" => RowStyle {
                icon: 60.0,
                name: 17.0,
                sub: 12.5,
                dropdown_w: DROPDOWN_W,
                remove: 40.0,
                pad_x: 14.0,
                pad_y: 14.0,
                radius: 14.0,
                gap: 16.0,
                spacing: 10.0,
                one_line: false,
            },
            _ => RowStyle {
                icon: 36.0,
                name: 14.0,
                sub: 11.5,
                dropdown_w: DROPDOWN_W,
                remove: 36.0,
                pad_x: 12.0,
                pad_y: 11.0,
                radius: 12.0,
                gap: 12.0,
                spacing: 8.0,
                one_line: false,
            },
        }
    }
}
const MANUAL: &str = "Added manually";

/// The launcher a game came from, or "Added manually".
fn launcher_of(g: &Game) -> String {
    g.source.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| MANUAL.to_string())
}
const SIDE: f32 = 22.0; // left/right page margin
const HEADER_H: f32 = 76.0;

pub fn run() {
    if system::already_running(system::UI_MUTEX) {
        system::focus_settings_window();
        return;
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(system::WINDOW_TITLE)
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size([820.0, 720.0])
        .with_min_inner_size([700.0, 480.0]);
    if let Ok(img) = image::load_from_memory(LOGO) {
        let img = img.to_rgba8();
        let (w, h) = (img.width(), img.height());
        viewport = viewport.with_icon(egui::IconData { rgba: img.into_raw(), width: w, height: h });
    }
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    if let Err(e) = eframe::run_native(system::WINDOW_TITLE, options, Box::new(|cc| Ok(Box::new(App::new(cc))))) {
        trace(&format!("settings window failed: {e}"));
        message_box("Flash Monitors", &format!("The window couldn't open:\n\n{e}"));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Games,
    Settings,
}

struct Rename {
    path: String,
    text: String,
    focused: bool,
}

enum Modal {
    Monitors,
    Scan(ScanState),
}

enum Action {
    SetTab(Tab),
    AddGame,
    OpenScan,
    OpenMonitors,
    CloseModal,
    StartRename(String, String),
    FinishRename(bool),
    Remove(String),
    SetMonitorFor(String, String),
    SetGameMonitor(String),
    SetDesktopMonitor(String),
    ApplyToAll,
    SetStartup(bool),
    SetCrashLog(bool),
    SaveSteamKey,
    RemoveSteamKey,
    RefreshSteamIcons,
    OpenSteamKeyPage,
    SetSteamArt(bool),
    RefreshAllIcons,
    SetSort(bool),
    SetView(&'static str),
    SetTheme(&'static str),
    SetGameAudio(Option<AudioDevice>),
    SetDesktopAudio(Option<AudioDevice>),
    SetRestoreAudio(bool),
    SetFilter(Option<String>),
    SetIcue(&'static str, Option<Profile>),
    MakePrimary(String),
    Scan(ScanAction),
    Window(WindowButton),
    StartCore,
    CheckUpdate,
    InstallUpdate(update::Release),
    OpenUrl(String),
    SetRefresh(String, u32),
    SetDnd(bool),
    SetCheckNewGames(bool),
    ReviewNewGames,
    DismissNewGames,
    RemoveMissingGames,
    OpenLogFolder,
    Backup,
    Restore,
}

struct App {
    pal: Pal,
    settings: Settings,
    mtime: Option<SystemTime>,
    displays: Vec<Display>,
    display_keys: Vec<String>,
    pending_keys: Option<Vec<String>>,
    refresh_displays_at: Option<Instant>,
    icue_ok: bool,
    icue_why: &'static str,
    icue_profiles: Vec<(String, String)>,
    tab: Tab,
    rename: Option<Rename>,
    icons: IconStore,
    /// the logo picture, and its texture at the current display scaling
    logo: Option<image::RgbaImage>,
    logo_tex: Option<(u32, egui::TextureHandle)>,
    modal: Option<Modal>,
    core_running: bool,
    rounded: bool,
    frames: u32,
    last_settings_check: Instant,
    last_display_check: Instant,
    last_core_check: Instant,
    last_playing_check: Instant,
    steam_key_input: String,
    steam_msg: Arc<Mutex<Option<String>>>,
    /// Is there custom Steam artwork on this PC (Steam's grid folder)?
    steam_art_available: bool,
    /// The game being played and the monitor it was switched to (from the background part)
    playing: Option<(String, String)>,
    /// plugged-in sound output devices (refreshed every few seconds)
    audio_devices: Vec<crate::audio::Device>,
    last_audio_check: Instant,
    /// Check for updates (filled in by a background thread)
    update: Arc<Mutex<update::State>>,
    /// Windows is set to light mode for apps (for the Auto theme)
    system_light: bool,
    last_theme_check: Instant,
    /// result of the last back up / restore, shown under that card
    backup_msg: Option<String>,
    /// refresh rates each display supports (by gdi name), read when the Monitors panel opens
    refresh_rates: std::collections::HashMap<String, Vec<u32>>,
    /// when a refresh rate was last changed (to ignore stray picks while screens re-sync)
    last_refresh_change: Option<Instant>,
    /// games in the list whose .exe is gone (by path), re-checked every few seconds
    missing_games: HashSet<String>,
    last_missing_check: Option<Instant>,
    /// background look for newly installed games, started when the window opens
    new_games_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    /// newly installed games found (folder keys), shown as a banner on the Games tab
    new_games: Vec<String>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        theme::install_fonts(ctx);
        let pal = Pal::new();
        theme::apply(ctx, &pal);
        let logo = image::load_from_memory(LOGO).ok().map(|img| img.to_rgba8());
        let (icue_ok, icue_why) = icue::status();
        let icue_profiles = if icue_ok { icue::list_profiles() } else { Vec::new() };
        let displays = displays::current();
        let app = App {
            pal,
            settings: settings::load(),
            mtime: settings::mtime(),
            display_keys: displays::keys(&displays),
            displays,
            pending_keys: None,
            refresh_displays_at: None,
            icue_ok,
            icue_why,
            icue_profiles,
            tab: Tab::Games,
            rename: None,
            icons: IconStore::new(ctx),
            logo,
            logo_tex: None,
            modal: None,
            core_running: system::core_running(),
            rounded: false,
            frames: 0,
            last_settings_check: Instant::now(),
            last_display_check: Instant::now(),
            last_core_check: Instant::now(),
            last_playing_check: Instant::now(),
            steam_key_input: String::new(),
            steam_msg: Arc::new(Mutex::new(None)),
            steam_art_available: crate::steam::has_grid_art(),
            playing: None,
            audio_devices: crate::audio::devices(),
            last_audio_check: Instant::now(),
            update: Arc::new(Mutex::new(update::State::Idle)),
            system_light: windows_uses_light_theme(),
            last_theme_check: Instant::now(),
            backup_msg: None,
            refresh_rates: std::collections::HashMap::new(),
            last_refresh_change: None,
            missing_games: HashSet::new(),
            last_missing_check: None,
            new_games_rx: None,
            new_games: Vec::new(),
        };
        let mut app = app;
        if app.settings.new_games_check_enabled() {
            app.new_games_rx = Some(start_new_games_check(ctx));
        }
        // pick up artwork changed in Steam Art Manager since last time (quietly)
        if app.settings.steam_art_enabled() {
            let ctx = ctx.clone();
            crate::steam::grid_update_in_background(false, move |_| ctx.request_repaint());
        }
        app
    }

    // ------------------------------------------------------------------ background checks

    fn tick(&mut self) {
        // the startup look for newly installed games has finished
        if let Some(rx) = &self.new_games_rx {
            if let Ok(keys) = rx.try_recv() {
                self.new_games_rx = None;
                let seen: HashSet<&String> = self.settings.seen_new_games.iter().collect();
                self.new_games = keys.into_iter().filter(|k| !seen.contains(k)).collect();
            }
        }
        // settings changed by the other process
        if self.last_settings_check.elapsed() >= Duration::from_secs(1) {
            self.last_settings_check = Instant::now();
            let m = settings::mtime();
            if m != self.mtime {
                if let Ok(s) = settings::try_load() {
                    self.settings = s;
                    self.mtime = m;
                }
            }
        }
        // which game is running (written by the background part), checked every second
        if self.last_playing_check.elapsed() >= Duration::from_millis(1000) {
            self.last_playing_check = Instant::now();
            self.playing = if self.core_running { crate::watcher::read_status() } else { None };
        }
        // sound devices plugged in / unplugged
        if self.last_audio_check.elapsed() >= Duration::from_secs(4) {
            self.last_audio_check = Instant::now();
            self.audio_devices = crate::audio::devices();
        }
        // a display was made primary from the Monitors panel
        if let Some(at) = self.refresh_displays_at {
            if Instant::now() >= at {
                self.refresh_displays_at = None;
                self.displays = displays::current();
                self.display_keys = displays::keys(&self.displays);
            }
        }
        // Every few seconds, check whether a monitor was connected/disconnected and refresh
        // the dropdowns. Saved choices are never changed by this. Switching a monitor's input
        // can fire several disconnects/reconnects in a row, so wait until they've settled.
        if self.last_display_check.elapsed() >= Duration::from_secs(3) {
            self.last_display_check = Instant::now();
            let now = displays::current();
            let keys = displays::keys(&now);
            if keys != self.display_keys {
                if self.pending_keys.as_ref() != Some(&keys) {
                    trace(&format!("displays changing: {} connected (waiting to settle)", keys.len()));
                    self.pending_keys = Some(keys);
                } else {
                    trace(&format!("displays changed: {} connected", keys.len()));
                    self.display_keys = keys;
                    self.pending_keys = None;
                    self.displays = now;
                    let mut s = settings::load();
                    if displays::remember(&mut s, &self.displays) {
                        settings::save(&s);
                        self.settings = s;
                        self.mtime = settings::mtime();
                    }
                }
            } else {
                self.pending_keys = None;
                self.displays = now;
            }
        }
        // is the background part (which does the switching) running?
        if self.last_core_check.elapsed() >= Duration::from_secs(3) {
            self.last_core_check = Instant::now();
            self.core_running = system::core_running();
        }
    }

    /// Load settings.json, change it, save it (so changes from the other process aren't lost).
    fn update_settings(&mut self, f: impl FnOnce(&mut Settings)) {
        let mut s = settings::load();
        f(&mut s);
        settings::save(&s);
        self.settings = s;
        self.mtime = settings::mtime();
    }

    fn label_for(&self, key: Option<&str>) -> String {
        displays::label_for_key(&self.displays, &self.settings, key).unwrap_or_else(|| "Not connected".into())
    }

    // ------------------------------------------------------------------ widgets

    /// A monitor dropdown. Returns the chosen display's key.
    fn monitor_dropdown(&self, ui: &mut Ui, id: Id, current: Option<&str>) -> Option<String> {
        self.monitor_dropdown_sized(ui, id, current, DROPDOWN_W, 36.0)
    }

    fn monitor_dropdown_sized(&self, ui: &mut Ui, id: Id, current: Option<&str>, w: f32, h: f32) -> Option<String> {
        let labels: Vec<String> = self.displays.iter().map(|d| d.label()).collect();
        let current_key = displays::find(&self.displays, current).map(|d| d.key.clone());
        let selected = self.displays.iter().position(|d| Some(&d.key) == current_key.as_ref());
        let picked = theme::dropdown_sized(
            ui,
            &self.pal,
            id,
            &self.label_for(current),
            Some(Icon::Monitor),
            &labels,
            selected,
            w,
            h,
            true,
        )?;
        self.displays.get(picked).map(|d| d.key.clone())
    }

    /// A sound output dropdown ("Don't change" + the plugged-in devices). Returns the choice.
    fn audio_dropdown(
        &self,
        ui: &mut Ui,
        id: &str,
        current: Option<&AudioDevice>,
        icon: Icon,
        enabled: bool,
    ) -> Option<Option<AudioDevice>> {
        let mut items = vec![ICUE_OFF.to_string()];
        items.extend(self.audio_devices.iter().map(|d| d.name.clone()));
        let (label, selected) = match current.filter(|d| !d.id.is_empty()) {
            None => (ICUE_OFF.to_string(), Some(0)),
            Some(d) => match self.audio_devices.iter().position(|x| x.id == d.id) {
                Some(i) => (self.audio_devices[i].name.clone(), Some(i + 1)),
                None => (format!("{} (Not connected)", d.name), None),
            },
        };
        let picked =
            theme::dropdown(ui, &self.pal, Id::new(id), &label, Some(icon), &items, selected, DROPDOWN_W, enabled)?;
        Some(if picked == 0 {
            None
        } else {
            self.audio_devices.get(picked - 1).map(|d| AudioDevice { id: d.id.clone(), name: d.name.clone() })
        })
    }

    fn icue_dropdown(&self, ui: &mut Ui, which: &'static str) -> Option<Option<Profile>> {
        let saved = self.settings.profile(which);
        let current = saved
            .filter(|p| self.icue_profiles.iter().any(|(n, _)| *n == p.name))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| ICUE_OFF.into());
        let mut items = vec![ICUE_OFF.to_string()];
        items.extend(self.icue_profiles.iter().map(|(n, _)| n.clone()));
        let selected = items.iter().position(|n| *n == current);
        let picked = theme::dropdown(
            ui,
            &self.pal,
            Id::new(("icue", which)),
            &current,
            None,
            &items,
            selected,
            DROPDOWN_W,
            self.icue_ok,
        )?;
        if picked == 0 {
            Some(None)
        } else {
            let (name, id) = self.icue_profiles.get(picked - 1)?;
            Some(Some(Profile { id: id.clone(), name: name.clone() }))
        }
    }

    // ------------------------------------------------------------------ layout

    /// Logo and name. The whole strip is the window's drag area.
    fn header(&mut self, ui: &mut Ui, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let pal = self.pal;
        let strip = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), HEADER_H));
        // registered before the header's contents, so anything clickable in it wins
        let drag = ui.interact(strip, Id::new("title-bar"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            actions.push(Action::Window(WindowButton::Maximise));
        }
        ui.horizontal(|ui| {
            ui.set_height(HEADER_H);
            ui.add_space(SIDE);
            if let Some(logo) = &self.logo {
                // made at exactly 40 points × the display scaling, so it stays sharp
                let px = (40.0 * ui.ctx().pixels_per_point()).round() as u32;
                let tex = match &self.logo_tex {
                    Some((p, t)) if *p == px => t.clone(),
                    _ => {
                        let t = icon_store::screen_texture(ui.ctx(), "logo", logo, px);
                        self.logo_tex = Some((px, t.clone()));
                        t
                    }
                };
                ui.add(egui::Image::new((tex.id(), vec2(40.0, 40.0))));
            }
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(17.0);
                ui.label(RichText::new("Flash Monitors").font(theme::bold(19.0)).color(pal.text));
                ui.label(
                    RichText::new("Play fullscreen games on any monitor").font(theme::font(12.0)).color(pal.muted),
                );
            });
        });
    }

    /// Games | Settings tabs, with the toolbar buttons on the right.
    fn tab_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let pal = self.pal;
        ui.horizontal(|ui| {
            ui.set_height(36.0);
            ui.add_space(SIDE);
            let opts = ["Games".to_string(), "Settings".to_string()];
            let n = self.settings.games.len();
            let badges = [Some(n), None];
            let sel = if self.tab == Tab::Games { 0 } else { 1 };
            if let Some(i) = theme::segmented(ui, &pal, &opts, &badges, sel) {
                actions.push(Action::SetTab(if i == 0 { Tab::Games } else { Tab::Settings }));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(SIDE);
                if theme::button(ui, &pal, "Add game", Some(Icon::Plus), Kind::Accent, None, 34.0, true)
                    .on_hover_text("Pick a game's .exe")
                    .clicked()
                {
                    actions.push(Action::AddGame);
                }
                if theme::button(ui, &pal, "Monitors", Some(Icon::Monitor), Kind::Outline, None, 34.0, true)
                    .on_hover_text("See which display is which")
                    .clicked()
                {
                    actions.push(Action::OpenMonitors);
                }
                if theme::button(ui, &pal, "Scan for games", Some(Icon::Search), Kind::Outline, None, 34.0, true)
                    .on_hover_text("Find games from Steam, Epic, GOG, EA, Ubisoft, Battle.net and Xbox")
                    .clicked()
                {
                    actions.push(Action::OpenScan);
                }
            });
        });
    }

    fn games_page(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let pal = self.pal;
        // games whose .exe is gone (uninstalled, or on a drive that isn't plugged in)
        if self.last_missing_check.map(|t| t.elapsed() >= Duration::from_secs(5)).unwrap_or(true) {
            self.last_missing_check = Some(Instant::now());
            self.missing_games = self
                .settings
                .games
                .iter()
                .filter(|g| !g.path.is_empty() && !std::path::Path::new(&g.path).is_file())
                .map(|g| g.path.clone())
                .collect();
        }
        let n_missing = self.missing_games.len();
        // "N new games found" from the check when the window opened
        if !self.new_games.is_empty() {
            let n = self.new_games.len();
            egui::Frame::none().inner_margin(Margin { left: SIDE, right: SIDE, top: 0.0, bottom: 8.0 }).show(
                ui,
                |ui| {
                    egui::Frame::none()
                        .fill(pal.link.gamma_multiply(0.12))
                        .rounding(10.0)
                        .inner_margin(Margin::symmetric(14.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.set_height(32.0);
                                let text = if n == 1 {
                                    "1 new game found in your launchers".to_string()
                                } else {
                                    format!("{n} new games found in your launchers")
                                };
                                ui.label(RichText::new(text).font(theme::bold(13.0)).color(pal.text));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if theme::button(ui, &pal, "Dismiss", None, Kind::Plain, None, 30.0, true).clicked()
                                    {
                                        actions.push(Action::DismissNewGames);
                                    }
                                    if theme::button(
                                        ui,
                                        &pal,
                                        "Review",
                                        Some(Icon::Search),
                                        Kind::Accent,
                                        None,
                                        30.0,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        actions.push(Action::ReviewNewGames);
                                    }
                                });
                            });
                        });
                },
            );
        }
        let by_name = self.settings.sort_by_name();
        let mut games = self.settings.games.clone();
        let total = games.len();
        let all_empty = games.is_empty();

        // launchers in the list, for the filter ("Added manually" for games added by hand)
        let mut launchers: Vec<String> = games.iter().map(launcher_of).collect();
        launchers.sort_by_key(|l| (l == MANUAL, l.to_lowercase()));
        launchers.dedup();
        let filter = self.settings.game_filter.clone().filter(|f| launchers.contains(f));
        if let Some(f) = &filter {
            games.retain(|g| launcher_of(g) == *f);
        }

        if by_name {
            games.sort_by_key(|g| g.name.to_lowercase());
        } else {
            games.reverse(); // the list is kept in the order games were added: newest first
        }
        if !all_empty {
            ui.horizontal(|ui| {
                ui.set_height(36.0);
                ui.add_space(SIDE);
                // launcher filter
                let mut items = vec![ALL_LAUNCHERS.to_string()];
                items.extend(launchers.iter().cloned());
                let sel = filter.as_ref().and_then(|f| items.iter().position(|i| i == f)).unwrap_or(0);
                let id = Id::new("game-filter");
                if let Some(i) =
                    theme::dropdown(ui, &pal, id, &items[sel], Some(Icon::Search), &items, Some(sel), 200.0, true)
                {
                    actions.push(Action::SetFilter(if i == 0 { None } else { Some(items[i].clone()) }));
                }
                if filter.is_some() {
                    ui.label(
                        RichText::new(format!("Showing {} of {total}", games.len()))
                            .font(theme::font(12.0))
                            .color(pal.muted),
                    );
                }
                if n_missing > 0 {
                    ui.add_space(4.0);
                    if theme::button(
                        ui,
                        &pal,
                        &format!("Remove missing ({n_missing})"),
                        Some(Icon::Cross),
                        Kind::Soft,
                        None,
                        30.0,
                        true,
                    )
                    .on_hover_text("Remove games that aren't installed any more")
                    .clicked()
                    {
                        actions.push(Action::RemoveMissingGames);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(SIDE);
                    let items = vec!["Name (A–Z)".to_string(), "Date added (newest first)".to_string()];
                    let sel = if by_name { 0 } else { 1 };
                    let id = Id::new("game-sort");
                    if let Some(i) = theme::dropdown(ui, &pal, id, &items[sel], None, &items, Some(sel), 210.0, true) {
                        actions.push(Action::SetSort(i == 0));
                    }
                    ui.label(RichText::new("Sort by").font(theme::font(12.0)).color(pal.muted));
                    ui.add_space(10.0);
                    // quick View switch (same as Settings → Appearance)
                    let sel = VIEWS.iter().position(|(v, _, _)| *v == self.settings.view()).unwrap_or(1);
                    let icons: Vec<(Icon, &str)> = VIEWS.iter().rev().map(|(_, label, icon)| (*icon, *label)).collect();
                    if let Some(i) = theme::icon_segmented(ui, &pal, &icons, VIEWS.len() - 1 - sel) {
                        actions.push(Action::SetView(VIEWS[VIEWS.len() - 1 - i].0));
                    }
                });
            });
            ui.add_space(8.0);
        }
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::none().inner_margin(Margin { left: SIDE, right: SIDE, top: 0.0, bottom: 16.0 }).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 8.0;
                    if all_empty {
                        theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 30.0)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical_centered(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.label(RichText::new("No games yet").font(theme::bold(15.0)).color(pal.text));
                                ui.label(
                                    RichText::new("Scan your launchers, or add a game's .exe, then pick its monitor.")
                                        .font(theme::font(12.0))
                                        .color(pal.muted),
                                );
                                ui.add_space(12.0);
                                ui.horizontal(|ui| {
                                    // centre the two buttons
                                    let w = 140.0 + 130.0 + 8.0;
                                    ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                                    if theme::button(
                                        ui,
                                        &pal,
                                        "Scan for games",
                                        Some(Icon::Search),
                                        Kind::Outline,
                                        Some(140.0),
                                        34.0,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        actions.push(Action::OpenScan);
                                    }
                                    if theme::button(
                                        ui,
                                        &pal,
                                        "Add game",
                                        Some(Icon::Plus),
                                        Kind::Accent,
                                        Some(130.0),
                                        34.0,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        actions.push(Action::AddGame);
                                    }
                                });
                            });
                        });
                        return;
                    }
                    match self.settings.view() {
                        "tiles" => self.game_tiles(ui, &games, actions),
                        view => {
                            let st = RowStyle::for_view(view);
                            ui.spacing_mut().item_spacing.y = st.spacing;
                            for g in &games {
                                self.game_row(ui, g, actions, st);
                            }
                        }
                    }
                },
            );
        });
    }

    /// The game's icon texture at `size` points.
    fn icon_for(&mut self, ctx: &egui::Context, g: &Game, size: f32) -> Option<egui::TextureHandle> {
        let art_id = if self.settings.steam_art_enabled() { g.steam_appid.or(g.steam_shortcut) } else { None };
        let steam_id = self.settings.steam_key().and(g.steam_appid);
        self.icons.get(ctx, &g.path, art_id, steam_id, size)
    }

    /// The game's name (double-click or pencil to rename), or the rename box while renaming.
    fn name_widget(&mut self, ui: &mut Ui, g: &Game, actions: &mut Vec<Action>, size: f32, width: f32, pencil: bool) {
        let pal = self.pal;
        let renaming = self.rename.as_ref().map(|r| r.path == g.path).unwrap_or(false);
        if renaming {
            let r = self.rename.as_mut().unwrap();
            let resp = ui.add(
                egui::TextEdit::singleline(&mut r.text)
                    .font(theme::bold(size))
                    .text_color(pal.text)
                    .desired_width(width.min(260.0)),
            );
            if !r.focused {
                resp.request_focus();
                r.focused = true;
            }
            if resp.lost_focus() {
                let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
                actions.push(Action::FinishRename(!cancelled));
            }
            return;
        }
        let name = theme::fit_text(ui, &g.name, &theme::bold(size), width - if pencil { 30.0 } else { 0.0 });
        let label = ui.add(
            egui::Label::new(RichText::new(name).font(theme::bold(size)).color(pal.text))
                .selectable(false)
                .sense(Sense::click()),
        );
        let label = if pencil { label } else { label.on_hover_text("Double-click to rename") };
        if label.double_clicked() {
            actions.push(Action::StartRename(g.path.clone(), g.name.clone()));
        }
        if pencil && theme::icon_button(ui, &pal, Icon::Pencil, 24.0, false, false).on_hover_text("Rename").clicked() {
            actions.push(Action::StartRename(g.path.clone(), g.name.clone()));
        }
    }

    /// One game as a row (Compact, Standard or Large view).
    fn game_row(&mut self, ui: &mut Ui, g: &Game, actions: &mut Vec<Action>, st: RowStyle) {
        let pal = self.pal;
        let margin = Margin { left: st.pad_x + 2.0, right: st.pad_x, top: st.pad_y, bottom: st.pad_y };
        theme::card(&pal, st.radius).inner_margin(margin).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = st.gap;
                let tex = self.icon_for(ui.ctx(), g, st.icon);
                theme::game_icon(ui, &pal, tex.as_ref(), &g.name, st.icon);
                let right_w = st.dropdown_w + st.remove + st.gap * 2.0;
                let text_w = (ui.available_width() - right_w).max(80.0);
                let missing = self.missing_games.contains(&g.path);
                let sub = match g.source.as_deref().filter(|s| !s.is_empty()) {
                    Some(src) => format!("{src}  ·  {}", g.process_name),
                    None => g.process_name.clone(),
                };
                let (sub, sub_colour) =
                    if missing { (format!("{NOT_INSTALLED}  ·  {sub}"), pal.danger_text) } else { (sub, pal.muted) };
                if st.one_line {
                    // name and launcher on one line
                    ui.allocate_ui_with_layout(vec2(text_w, st.remove), Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let name_w = (text_w * 0.62).max(60.0);
                        self.name_widget(ui, g, actions, st.name, name_w, false);
                        let rest = ui.available_width();
                        if rest > 40.0 {
                            let (src, colour) = if missing {
                                (NOT_INSTALLED.to_string(), pal.danger_text)
                            } else {
                                (
                                    g.source
                                        .clone()
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or_else(|| g.process_name.clone()),
                                    pal.muted,
                                )
                            };
                            let src = theme::fit_text(ui, &src, &theme::font(st.sub), rest);
                            ui.add(
                                egui::Label::new(RichText::new(src).font(theme::font(st.sub)).color(colour))
                                    .selectable(false),
                            );
                        }
                    });
                } else {
                    ui.allocate_ui_with_layout(vec2(text_w, st.icon + 6.0), Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = if st.icon > 50.0 { 4.0 } else { 0.0 };
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            self.name_widget(ui, g, actions, st.name, text_w, true);
                        });
                        let sub = theme::fit_text(ui, &sub, &theme::font(st.sub), text_w);
                        ui.add(
                            egui::Label::new(RichText::new(sub).font(theme::font(st.sub)).color(sub_colour))
                                .selectable(false),
                        );
                    });
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(ui, &pal, Icon::Cross, st.remove, true, true)
                        .on_hover_text("Remove game")
                        .clicked()
                    {
                        actions.push(Action::Remove(g.path.clone()));
                    }
                    let id = Id::new(("game-monitor", &g.path));
                    if let Some(key) =
                        self.monitor_dropdown_sized(ui, id, g.monitor.as_deref(), st.dropdown_w, st.remove)
                    {
                        actions.push(Action::SetMonitorFor(g.path.clone(), key));
                    }
                });
            });
        });
    }

    /// The games as a grid of tiles (Tiles view).
    fn game_tiles(&mut self, ui: &mut Ui, games: &[Game], actions: &mut Vec<Action>) {
        let pal = self.pal;
        let gap = 10.0;
        let avail = ui.available_width();
        let cols = ((avail + gap) / (210.0 + gap)).floor().max(2.0) as usize;
        let tile_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        for row in games.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for g in row {
                    ui.allocate_ui_with_layout(vec2(tile_w, 190.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(tile_w);
                        theme::card(&pal, 14.0).inner_margin(Margin::same(12.0)).show(ui, |ui| {
                            let inner = tile_w - 26.0;
                            ui.set_width(inner);
                            ui.spacing_mut().item_spacing.y = 6.0;
                            // icon on the left, ✕ on the right
                            ui.horizontal(|ui| {
                                ui.set_width(inner);
                                let tex = self.icon_for(ui.ctx(), g, 56.0);
                                theme::game_icon(ui, &pal, tex.as_ref(), &g.name, 56.0);
                                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                    if theme::icon_button(ui, &pal, Icon::Cross, 26.0, true, true)
                                        .on_hover_text("Remove game")
                                        .clicked()
                                    {
                                        actions.push(Action::Remove(g.path.clone()));
                                    }
                                });
                            });
                            ui.add_space(2.0);
                            self.name_widget(ui, g, actions, 13.5, inner, false);
                            let (src, colour) = if self.missing_games.contains(&g.path) {
                                (NOT_INSTALLED.to_string(), pal.danger_text)
                            } else {
                                (
                                    g.source.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| MANUAL.to_string()),
                                    pal.muted,
                                )
                            };
                            let src = theme::fit_text(ui, &src, &theme::font(11.0), inner);
                            ui.add(
                                egui::Label::new(RichText::new(src).font(theme::font(11.0)).color(colour))
                                    .selectable(false),
                            );
                            let id = Id::new(("game-monitor", &g.path));
                            if let Some(key) = self.monitor_dropdown_sized(ui, id, g.monitor.as_deref(), inner, 30.0) {
                                actions.push(Action::SetMonitorFor(g.path.clone(), key));
                            }
                        });
                    });
                }
            });
            ui.add_space(gap - 6.0);
        }
    }

    fn settings_page(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let pal = self.pal;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::none().inner_margin(Margin { left: SIDE, right: SIDE, top: 0.0, bottom: 16.0 }).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 8.0;

                    theme::section(ui, &pal, "GENERAL");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        setting_row(ui, &pal, "Launch at startup", "Starts minimised in the system tray", |ui| {
                            let on = self.settings.startup;
                            if theme::switch(ui, &pal, on).clicked() {
                                actions.push(Action::SetStartup(!on));
                            }
                        });
                        theme::separator(ui, &pal);
                        setting_row(
                            ui,
                            &pal,
                            "Do Not Disturb while gaming",
                            "Hides Windows notifications until the last game closes",
                            |ui| {
                                let on = self.settings.dnd_enabled();
                                if theme::switch(ui, &pal, on).clicked() {
                                    actions.push(Action::SetDnd(!on));
                                }
                            },
                        );
                        theme::separator(ui, &pal);
                        setting_row(
                            ui,
                            &pal,
                            "Look for new games",
                            "Checks your launchers for newly installed games when Flash Monitors opens",
                            |ui| {
                                let on = self.settings.new_games_check_enabled();
                                if theme::switch(ui, &pal, on).clicked() {
                                    actions.push(Action::SetCheckNewGames(!on));
                                }
                            },
                        );
                    });
                    ui.add_space(6.0);

                    theme::section(ui, &pal, "APPEARANCE");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        setting_row(ui, &pal, "Theme", "Auto follows Windows' light or dark mode", |ui| {
                            let labels: Vec<String> = THEMES.iter().rev().map(|(_, l)| l.to_string()).collect();
                            let mode = self.settings.theme_mode();
                            let sel = THEMES.iter().position(|(t, _)| *t == mode).unwrap_or(2);
                            // laid out right to left, so the list is reversed
                            if let Some(i) = theme::segmented(ui, &pal, &labels, &[], THEMES.len() - 1 - sel) {
                                actions.push(Action::SetTheme(THEMES[THEMES.len() - 1 - i].0));
                            }
                        });
                        theme::separator(ui, &pal);
                        setting_row(ui, &pal, "Game list view", "How big each game is shown on the Games tab", |ui| {
                            let labels: Vec<String> = VIEWS.iter().rev().map(|(_, l, _)| l.to_string()).collect();
                            let sel = VIEWS.iter().position(|(v, _, _)| *v == self.settings.view()).unwrap_or(1);
                            // laid out right to left, so the list is reversed
                            if let Some(i) = theme::segmented(ui, &pal, &labels, &[], VIEWS.len() - 1 - sel) {
                                actions.push(Action::SetView(VIEWS[VIEWS.len() - 1 - i].0));
                            }
                        });
                    });
                    ui.add_space(6.0);

                    theme::section(ui, &pal, "MONITORS");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        setting_row(ui, &pal, "Game monitor", "Newly added games open on this display", |ui| {
                            let id = Id::new("game-monitor-default");
                            if let Some(k) = self.monitor_dropdown(ui, id, self.settings.game_monitor.as_deref()) {
                                actions.push(Action::SetGameMonitor(k));
                            }
                            if theme::button(ui, &pal, "Apply to all", Some(Icon::Copy), Kind::Soft, None, 30.0, true)
                                .on_hover_text("Set every game in the list to this display")
                                .clicked()
                            {
                                actions.push(Action::ApplyToAll);
                            }
                        });
                        theme::separator(ui, &pal);
                        setting_row(ui, &pal, "Desktop monitor", "Primary display when no game is running", |ui| {
                            let id = Id::new("desktop-monitor");
                            if let Some(k) = self.monitor_dropdown(ui, id, self.settings.default_monitor.as_deref()) {
                                actions.push(Action::SetDesktopMonitor(k));
                            }
                        });
                    });
                    ui.add_space(6.0);

                    theme::section(ui, &pal, "SOUND");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let restore = self.settings.restore_previous_audio();
                        let none = self.audio_devices.is_empty();
                        let game_sub = if none {
                            "No sound devices found"
                        } else {
                            "Becomes the default sound device while a game is running"
                        };
                        setting_row(ui, &pal, "Game sound output", game_sub, |ui| {
                            let cur = self.settings.game_audio.clone();
                            if let Some(c) = self.audio_dropdown(ui, "audio-game", cur.as_ref(), Icon::Headset, !none) {
                                actions.push(Action::SetGameAudio(c));
                            }
                        });
                        theme::separator(ui, &pal);
                        let desk_sub = if restore {
                            "Not used – the previous device is restored instead"
                        } else {
                            "Switches back to this when the last game closes"
                        };
                        setting_row(ui, &pal, "Desktop sound output", desk_sub, |ui| {
                            let cur = self.settings.desktop_audio.clone();
                            let on = !restore && !none;
                            if let Some(c) = self.audio_dropdown(ui, "audio-desktop", cur.as_ref(), Icon::Speaker, on) {
                                actions.push(Action::SetDesktopAudio(c));
                            }
                        });
                        theme::separator(ui, &pal);
                        setting_row(
                            ui,
                            &pal,
                            "Restore the previous device",
                            "Instead, go back to whatever was the default before the game started",
                            |ui| {
                                if theme::switch(ui, &pal, restore).clicked() {
                                    actions.push(Action::SetRestoreAudio(!restore));
                                }
                            },
                        );
                    });
                    ui.add_space(6.0);

                    // iCUE profiles (through Corsair's Stream Deck plugin)
                    theme::section(ui, &pal, "iCUE LIGHTING");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let hint = if self.icue_ok { String::new() } else { format!(" – {}", self.icue_why) };
                        let rows = [
                            ("game", "iCUE game profile", "Switches to this while a game is running"),
                            ("desktop", "iCUE desktop profile", "Switches back to this when the last game closes"),
                        ];
                        for (i, (which, title, sub)) in rows.into_iter().enumerate() {
                            if i > 0 {
                                theme::separator(ui, &pal);
                            }
                            let subtitle = format!("{}{}", if self.icue_ok { sub } else { "Not available" }, hint);
                            setting_row(ui, &pal, title, &subtitle, |ui| {
                                if let Some(choice) = self.icue_dropdown(ui, which) {
                                    actions.push(Action::SetIcue(which, choice));
                                }
                            });
                        }
                    });
                    ui.add_space(6.0);

                    theme::section(ui, &pal, "STEAM");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let subtitle = if self.steam_art_available {
                            "Steam games, and games you've added to Steam, use their Steam icon – including custom ones from Steam Art Manager"
                        } else {
                            "No Steam artwork found on this PC"
                        };
                        setting_row(ui, &pal, "Use my Steam artwork", subtitle, |ui| {
                            let on = self.settings.steam_art_enabled();
                            ui.add_enabled_ui(self.steam_art_available || on, |ui| {
                                if theme::switch(ui, &pal, on).clicked() {
                                    actions.push(Action::SetSteamArt(!on));
                                }
                            });
                            ui.add_space(6.0);
                            let can = on || self.settings.steam_key().is_some();
                            if theme::button(ui, &pal, "Refresh", Some(Icon::Refresh), Kind::Outline, None, 34.0, can)
                                .on_hover_text("Re-sync every Steam game's icon now")
                                .clicked()
                            {
                                actions.push(Action::RefreshAllIcons);
                            }
                        });
                    });
                    ui.add_space(8.0);
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 13.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new("Steam API key").font(theme::bold(13.5)).color(pal.text));
                        ui.label(
                            RichText::new(
                                "Optional. Steam games then show Steam's own icons, refreshed each time you scan for games.",
                            )
                            .font(theme::font(11.5))
                            .color(pal.muted),
                        );
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            match self.settings.steam_key() {
                                Some(k) => {
                                    let chars: Vec<char> = k.chars().collect();
                                    let last: String = chars[chars.len().saturating_sub(4)..].iter().collect();
                                    let (r, _) = ui.allocate_exact_size(vec2(220.0, 36.0), Sense::hover());
                                    ui.painter().rect_filled(r, 9.0, pal.input);
                                    ui.painter().text(
                                        pos2(r.left() + 12.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        format!("••••••••••••{last}"),
                                        theme::font(13.0),
                                        pal.text_soft,
                                    );
                                    if theme::button(ui, &pal, "Refresh icons", None, Kind::Outline, None, 36.0, true)
                                        .on_hover_text("Fetch Steam icons now")
                                        .clicked()
                                    {
                                        actions.push(Action::RefreshSteamIcons);
                                    }
                                    if theme::button(ui, &pal, "Remove key", None, Kind::Link, None, 36.0, true)
                                        .clicked()
                                    {
                                        actions.push(Action::RemoveSteamKey);
                                    }
                                }
                                None => {
                                    let resp = ui.add_sized(
                                        vec2(260.0, 36.0),
                                        egui::TextEdit::singleline(&mut self.steam_key_input)
                                            .password(true)
                                            .hint_text("Paste your key")
                                            .font(theme::font(13.0)),
                                    );
                                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    let can_save = !self.steam_key_input.trim().is_empty();
                                    if theme::button(ui, &pal, "Save", None, Kind::Accent, Some(70.0), 36.0, can_save)
                                        .clicked()
                                        || (enter && can_save)
                                    {
                                        actions.push(Action::SaveSteamKey);
                                    }
                                    if theme::button(ui, &pal, "Get a key", None, Kind::Link, None, 36.0, true)
                                        .on_hover_text("steamcommunity.com/dev/apikey")
                                        .clicked()
                                    {
                                        actions.push(Action::OpenSteamKeyPage);
                                    }
                                }
                            }
                        });
                        if let Some(m) = self.steam_msg.lock().ok().and_then(|m| m.clone()) {
                            ui.add_space(6.0);
                            ui.label(RichText::new(m).font(theme::font(11.5)).color(pal.link));
                        }
                    });
                    ui.add_space(6.0);

                    theme::section(ui, &pal, "BACKUP & RESTORE");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        setting_row(ui, &pal, "Back up", "Saves your games, settings and icons to one .zip file", |ui| {
                            if theme::button(ui, &pal, "Back up…", Some(Icon::Download), Kind::Outline, None, 34.0, true)
                                .clicked()
                            {
                                actions.push(Action::Backup);
                            }
                        });
                        theme::separator(ui, &pal);
                        setting_row(
                            ui,
                            &pal,
                            "Restore",
                            "Loads a backup .zip – replaces your current games and settings",
                            |ui| {
                                if theme::button(ui, &pal, "Restore…", Some(Icon::Upload), Kind::Outline, None, 34.0, true)
                                    .clicked()
                                {
                                    actions.push(Action::Restore);
                                }
                            },
                        );
                    });
                    if let Some(m) = &self.backup_msg {
                        ui.label(RichText::new(m).font(theme::font(11.5)).color(pal.link));
                    }
                    ui.add_space(6.0);

                    theme::section(ui, &pal, "UPDATES");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let state = self.update.lock().map(|s| s.clone()).unwrap_or(update::State::Idle);
                        let v = update::VERSION;
                        let subtitle = match &state {
                            update::State::Idle => format!("You have version {v}. Looks on GitHub for a newer one"),
                            update::State::Checking => "Checking GitHub…".to_string(),
                            update::State::UpToDate => format!("You're up to date (version {v})"),
                            update::State::Available(r) => format!(
                                "Version {} is available (you have {v}). Your games and settings are kept",
                                r.version
                            ),
                            update::State::Downloading(got, total) => {
                                if *total > 0 {
                                    format!("Downloading the update… {}%", got * 100 / total)
                                } else {
                                    format!("Downloading the update… {:.1} MB", *got as f64 / 1_048_576.0)
                                }
                            }
                            update::State::Installing => {
                                "Installing – Flash Monitors will close and start again in a moment".to_string()
                            }
                            update::State::Failed(e) => format!("Couldn't update: {e}"),
                        };
                        setting_row(ui, &pal, "Check for updates", &subtitle, |ui| match &state {
                            update::State::Available(r) => {
                                if theme::button(ui, &pal, "Update now", None, Kind::Accent, None, 34.0, true).clicked() {
                                    actions.push(Action::InstallUpdate(r.clone()));
                                }
                                ui.add_space(4.0);
                                if theme::button(ui, &pal, "What's new", None, Kind::Link, None, 34.0, true)
                                    .on_hover_text(r.page.as_str())
                                    .clicked()
                                {
                                    actions.push(Action::OpenUrl(r.page.clone()));
                                }
                            }
                            update::State::Checking => {
                                theme::button(ui, &pal, "Checking…", Some(Icon::Refresh), Kind::Outline, None, 34.0, false);
                            }
                            update::State::Downloading(..) | update::State::Installing => {
                                theme::button(ui, &pal, "Updating…", None, Kind::Accent, None, 34.0, false);
                            }
                            _ => {
                                if theme::button(ui, &pal, "Check now", Some(Icon::Refresh), Kind::Outline, None, 34.0, true)
                                    .clicked()
                                {
                                    actions.push(Action::CheckUpdate);
                                }
                            }
                        });
                    });
                    ui.add_space(6.0);

                    theme::section(ui, &pal, "TROUBLESHOOTING");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        setting_row(
                            ui,
                            &pal,
                            "Crash log",
                            "Saves FlashMonitors-crash.log next to the app to help track down problems",
                            |ui| {
                                let on = self.settings.crash_log_enabled();
                                if theme::switch(ui, &pal, on).clicked() {
                                    actions.push(Action::SetCrashLog(!on));
                                }
                                if on {
                                    ui.add_space(4.0);
                                    if theme::button(
                                        ui,
                                        &pal,
                                        "Open file location",
                                        Some(Icon::Folder),
                                        Kind::Soft,
                                        None,
                                        30.0,
                                        true,
                                    )
                                    .on_hover_text("Show FlashMonitors-crash.log in File Explorer")
                                    .clicked()
                                    {
                                        actions.push(Action::OpenLogFolder);
                                    }
                                }
                            },
                        );
                    });
                    ui.add_space(6.0);

                    theme::section(ui, &pal, "ABOUT");
                    theme::card(&pal, 12.0).inner_margin(Margin::symmetric(16.0, 14.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            if let Some((_, tex)) = &self.logo_tex {
                                ui.add(egui::Image::new((tex.id(), vec2(40.0, 40.0))));
                            }
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(RichText::new("Flash Monitors").font(theme::bold(14.5)).color(pal.text));
                                ui.label(
                                    RichText::new(format!(
                                        "Version {} · Plays fullscreen games on any monitor",
                                        update::VERSION
                                    ))
                                    .font(theme::font(11.5))
                                    .color(pal.muted),
                                );
                                ui.label(RichText::new(GITHUB_PAGE.trim_start_matches("https://")).font(theme::font(11.5)).color(pal.muted));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if theme::button(ui, &pal, "View on GitHub", Some(Icon::External), Kind::Outline, None, 34.0, true)
                                    .on_hover_text(GITHUB_PAGE)
                                    .clicked()
                                {
                                    actions.push(Action::OpenUrl(GITHUB_PAGE.to_string()));
                                }
                            });
                        });
                    });
                },
            );
        });
    }

    /// "Watching for games" line along the bottom of the window.
    fn status_strip(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let pal = self.pal;
        let r = ui.max_rect();
        let playing = self.playing.as_ref().filter(|_| self.core_running);
        ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, pal.border));
        ui.horizontal(|ui| {
            ui.set_height(38.0);
            ui.add_space(SIDE);
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            let colour = if playing.is_some() {
                theme::PLAYING_RED
            } else if self.core_running {
                theme::OK_GREEN
            } else {
                pal.muted
            };
            ui.painter().circle_filled(dot.center(), 4.0, colour);
            if let Some((game, monitor)) = playing {
                let text = format!("Playing {game} · switched to {monitor}");
                let text = theme::fit_text(ui, &text, &theme::font(12.0), ui.available_width() - SIDE);
                ui.label(RichText::new(text).font(theme::font(12.0)).color(pal.muted));
            } else if self.core_running {
                let desktop = self.label_for(self.settings.default_monitor.as_deref());
                let text = format!("Watching for games · Desktop monitor: {desktop}");
                let text = theme::fit_text(ui, &text, &theme::font(12.0), ui.available_width() - SIDE);
                ui.label(RichText::new(text).font(theme::font(12.0)).color(pal.muted));
            } else {
                ui.label(
                    RichText::new("Not watching for games – the tray part isn't running")
                        .font(theme::font(12.0))
                        .color(pal.muted),
                );
                if theme::button(ui, &pal, "Start it", None, Kind::Link, None, 28.0, true).clicked() {
                    actions.push(Action::StartCore);
                }
            }
        });
    }

    // ------------------------------------------------------------------ modals

    fn modals(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let pal = self.pal;
        let Some(modal) = self.modal.as_mut() else { return };
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let outside = match modal {
            Modal::Monitors => {
                let displays = self.displays.clone();
                let rates = &self.refresh_rates;
                let (acts, outside) =
                    show_modal(ctx, &pal, "monitors", None, |ui| monitors::show(ui, &pal, &displays, rates));
                for a in acts {
                    actions.push(match a {
                        monitors::MonitorsAction::MakePrimary(k) => Action::MakePrimary(k),
                        monitors::MonitorsAction::SetRefresh(gdi, hz) => Action::SetRefresh(gdi, hz),
                        monitors::MonitorsAction::Close => Action::CloseModal,
                    });
                }
                outside
            }
            Modal::Scan(state) => {
                let target = displays::label_for_key(
                    &self.displays,
                    &self.settings,
                    self.settings.game_monitor_or_default().as_deref(),
                )
                .unwrap_or_else(|| "your game monitor".into());
                let settings = &self.settings;
                let icons = &mut self.icons;
                let (acts, outside) = show_modal(ctx, &pal, "scan", Some(vec2(600.0, 640.0)), |ui| {
                    state.show(ui, &pal, settings, &target, icons)
                });
                actions.extend(acts.into_iter().map(Action::Scan));
                outside
            }
        };
        if escape || outside {
            actions.push(Action::CloseModal);
        }
    }

    // ------------------------------------------------------------------ window frame

    /// Resizing from the window's edges (there's no Windows frame to grab).
    fn edge_resize(&self, ctx: &egui::Context, maximised: bool) {
        if maximised {
            return;
        }
        let (pos, pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed()));
        let Some(p) = pos else { return };
        let r = ctx.screen_rect();
        let m = 5.0;
        let (l, rt, t, b) = (p.x <= r.left() + m, p.x >= r.right() - m, p.y <= r.top() + 3.0, p.y >= r.bottom() - m);
        let dir = match (l, rt, t, b) {
            (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)),
            (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)),
            (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)),
            (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)),
            (true, _, _, _) => Some((ResizeDirection::West, CursorIcon::ResizeWest)),
            (_, true, _, _) => Some((ResizeDirection::East, CursorIcon::ResizeEast)),
            (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeNorth)),
            (_, _, _, true) => Some((ResizeDirection::South, CursorIcon::ResizeSouth)),
            _ => None,
        };
        if let Some((d, cursor)) = dir {
            ctx.set_cursor_icon(cursor);
            if pressed {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
            }
        }
    }

    // ------------------------------------------------------------------ actions

    /// Use the light or dark colours the Theme setting asks for (Auto follows Windows).
    fn sync_theme(&mut self, ctx: &egui::Context) {
        let mode = self.settings.theme_mode().to_string();
        if mode == "auto" && self.last_theme_check.elapsed() >= Duration::from_secs(2) {
            self.last_theme_check = Instant::now();
            self.system_light = windows_uses_light_theme();
        }
        let dark = match mode.as_str() {
            "light" => false,
            "auto" => !self.system_light,
            _ => true,
        };
        if dark != self.pal.dark {
            self.pal = Pal::for_mode(dark);
            theme::apply(ctx, &self.pal);
            ctx.request_repaint();
        }
        if mode == "auto" {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
    }

    /// The new-games banner was answered: don't offer these games again.
    fn mark_new_games_seen(&mut self) {
        let keys = std::mem::take(&mut self.new_games);
        if keys.is_empty() {
            return;
        }
        self.update_settings(|s| {
            for k in keys {
                if !s.seen_new_games.contains(&k) {
                    s.seen_new_games.push(k);
                }
            }
        });
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::SetTab(t) => self.tab = t,
            Action::AddGame => self.add_game(),
            Action::OpenScan => self.modal = Some(Modal::Scan(ScanState::start(ctx))),
            Action::OpenMonitors => {
                self.displays = displays::current();
                self.refresh_rates =
                    self.displays.iter().map(|d| (d.gdi.clone(), displays::refresh_rates(&d.gdi))).collect();
                self.modal = Some(Modal::Monitors);
            }
            Action::SetRefresh(gdi, hz) => {
                // a display change makes the screens re-sync for a moment: ignore any other
                // pick until that's over, so one click can only ever change one display
                if self.last_refresh_change.map(|t| t.elapsed() < Duration::from_secs(4)).unwrap_or(false) {
                    trace("refresh rate: ignored a second change made straight after the first");
                    return;
                }
                self.last_refresh_change = Some(Instant::now());
                ctx.memory_mut(|m| m.close_popup());
                if let Err(e) = displays::set_refresh(&gdi, hz) {
                    trace(&format!("refresh rate: {e}"));
                    message_box("Flash Monitors", &format!("The refresh rate couldn't be changed: {e}."));
                }
                self.displays = displays::current();
                self.display_keys = displays::keys(&self.displays);
            }
            Action::CloseModal => self.close_modal(),
            Action::StartRename(path, name) => self.rename = Some(Rename { path, text: name, focused: false }),
            Action::FinishRename(save) => {
                if let Some(r) = self.rename.take() {
                    let new_name = r.text.trim().to_string();
                    if save && !new_name.is_empty() {
                        self.update_settings(|s| {
                            if let Some(g) = s.games.iter_mut().find(|g| g.path == r.path) {
                                g.name = new_name;
                            }
                        });
                    }
                }
            }
            Action::Remove(path) => self.update_settings(|s| s.games.retain(|g| g.path != path)),
            Action::SetMonitorFor(path, key) => self.update_settings(|s| {
                if let Some(g) = s.games.iter_mut().find(|g| g.path == path) {
                    g.monitor = Some(key);
                }
            }),
            Action::SetGameMonitor(key) => self.update_settings(|s| s.game_monitor = Some(key)),
            Action::SetDesktopMonitor(key) => self.update_settings(|s| s.default_monitor = Some(key)),
            Action::ApplyToAll => {
                // use exactly what the Game monitor dropdown shows
                let key = displays::find(&self.displays, self.settings.game_monitor.as_deref()).map(|d| d.key.clone());
                match key {
                    None => message_box("Flash Monitors", "Choose a connected Game monitor first."),
                    Some(key) => self.update_settings(|s| {
                        s.game_monitor = Some(key.clone());
                        for g in &mut s.games {
                            g.monitor = Some(key.clone());
                        }
                    }),
                }
            }
            Action::SetStartup(on) => {
                self.update_settings(|s| s.startup = on);
                system::set_startup_entry(on);
            }
            Action::SaveSteamKey => {
                let key = self.steam_key_input.trim().to_string();
                self.steam_key_input.clear();
                self.update_settings(|s| s.steam_api_key = Some(key.clone()));
                self.icons.clear();
                self.fetch_steam_icons(ctx, key, false);
            }
            Action::RemoveSteamKey => {
                self.update_settings(|s| s.steam_api_key = None);
                if let Ok(mut m) = self.steam_msg.lock() {
                    *m = None;
                }
                self.icons.clear(); // back to the icons from the games' exes
            }
            Action::RefreshSteamIcons => {
                if let Some(key) = self.settings.steam_key().map(str::to_string) {
                    self.fetch_steam_icons(ctx, key, true);
                }
            }
            Action::SetSteamArt(on) => {
                self.update_settings(|s| s.use_steam_art = Some(on));
                self.icons.clear();
                if on {
                    if let Ok(mut m) = self.steam_msg.lock() {
                        *m = Some("Making icons from your Steam artwork…".into());
                    }
                    let shared = self.steam_msg.clone();
                    let ctx = ctx.clone();
                    crate::steam::grid_update_in_background(false, move |msg| {
                        if let Ok(mut m) = shared.lock() {
                            *m = if msg.is_empty() { None } else { Some(msg) };
                        }
                        ctx.request_repaint();
                    });
                } else {
                    self.steam_art_available = crate::steam::has_grid_art();
                }
            }
            Action::RefreshAllIcons => {
                if let Ok(mut m) = self.steam_msg.lock() {
                    *m = Some("Refreshing Steam icons…".into());
                }
                self.steam_art_available = crate::steam::has_grid_art();
                self.icons.clear();
                let shared = self.steam_msg.clone();
                let ctx2 = ctx.clone();
                let key = self.settings.steam_key().map(str::to_string);
                crate::steam::refresh_all_in_background(self.settings.steam_art_enabled(), key, move |msg| {
                    if let Ok(mut m) = shared.lock() {
                        *m = if msg.is_empty() { None } else { Some(msg) };
                    }
                    ctx2.request_repaint();
                });
            }
            Action::SetFilter(f) => self.update_settings(|s| s.game_filter = f),
            Action::SetView(v) => self.update_settings(|s| s.game_view = Some(v.to_string())),
            Action::SetTheme(t) => {
                self.update_settings(|s| s.theme = Some(t.to_string()));
                self.sync_theme(ctx);
            }
            Action::SetGameAudio(d) => self.update_settings(|s| s.game_audio = d),
            Action::SetDesktopAudio(d) => self.update_settings(|s| s.desktop_audio = d),
            Action::SetRestoreAudio(on) => self.update_settings(|s| s.audio_restore_previous = Some(on)),
            Action::SetSort(by_name) => {
                self.update_settings(|s| s.game_sort = Some(if by_name { "name" } else { "added" }.to_string()));
            }
            Action::CheckUpdate => {
                let ctx2 = ctx.clone();
                update::check_in_background(self.update.clone(), move || ctx2.request_repaint());
            }
            Action::InstallUpdate(rel) => {
                let ctx2 = ctx.clone();
                update::install_in_background(rel, self.update.clone(), move || ctx2.request_repaint());
            }
            Action::OpenUrl(url) => {
                if url.starts_with("https://") {
                    let _ = std::process::Command::new("explorer").arg(url).spawn();
                }
            }
            Action::SetDnd(on) => self.update_settings(|s| s.dnd_while_gaming = Some(on)),
            Action::SetCheckNewGames(on) => self.update_settings(|s| s.check_new_games = Some(on)),
            Action::ReviewNewGames => {
                self.mark_new_games_seen();
                self.modal = Some(Modal::Scan(ScanState::start(ctx)));
            }
            Action::DismissNewGames => self.mark_new_games_seen(),
            Action::RemoveMissingGames => {
                let missing: Vec<Game> =
                    self.settings.games.iter().filter(|g| self.missing_games.contains(&g.path)).cloned().collect();
                if missing.is_empty() {
                    return;
                }
                let mut names: Vec<String> = missing.iter().take(12).map(|g| format!("•  {}", g.name)).collect();
                if missing.len() > 12 {
                    names.push(format!("…and {} more", missing.len() - 12));
                }
                let ok = rfd::MessageDialog::new()
                    .set_title("Remove missing games")
                    .set_description(format!(
                        "Remove {} game(s) that aren't installed any more?\n\n{}\n\nIf a drive is just unplugged, choose No.",
                        missing.len(),
                        names.join("\n")
                    ))
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .set_level(rfd::MessageLevel::Warning)
                    .show();
                if ok == rfd::MessageDialogResult::Yes {
                    let paths: HashSet<String> = missing.into_iter().map(|g| g.path).collect();
                    trace(&format!("removing {} missing game(s)", paths.len()));
                    self.update_settings(|s| s.games.retain(|g| !paths.contains(&g.path)));
                    self.last_missing_check = None;
                }
            }
            Action::OpenLogFolder => {
                use std::os::windows::process::CommandExt;
                let path = crate::log::full_path();
                let mut cmd = std::process::Command::new("explorer");
                // Explorer wants /select,"path" exactly – Rust's own quoting would wrap the
                // whole argument and Explorer would open Documents instead
                if path.exists() {
                    cmd.raw_arg(format!("/select,\"{}\"", path.display()));
                } else if let Some(dir) = path.parent() {
                    cmd.raw_arg(format!("\"{}\"", dir.display()));
                }
                let _ = cmd.spawn();
            }
            Action::Backup => {
                let file = rfd::FileDialog::new()
                    .set_title("Back up Flash Monitors")
                    .set_file_name(backup::default_name())
                    .add_filter("Flash Monitors backup", &["zip"])
                    .save_file();
                if let Some(path) = file {
                    self.backup_msg = Some(match backup::create(&path) {
                        Ok(n) => format!("Backed up {n} game(s) to {}", path.display()),
                        Err(e) => format!("Couldn't back up: {e}"),
                    });
                }
            }
            Action::Restore => {
                let file = rfd::FileDialog::new()
                    .set_title("Restore Flash Monitors from a backup")
                    .add_filter("Flash Monitors backup", &["zip"])
                    .pick_file();
                if let Some(path) = file {
                    match backup::read(&path) {
                        Err(e) => self.backup_msg = Some(format!("Couldn't restore: {e}")),
                        Ok(c) => {
                            let ok = rfd::MessageDialog::new()
                                .set_title("Restore Flash Monitors")
                                .set_description(format!(
                                    "Replace your current games and settings with this backup?\n\nThe backup has {} game(s). This can't be undone.",
                                    c.settings.games.len()
                                ))
                                .set_buttons(rfd::MessageButtons::YesNo)
                                .set_level(rfd::MessageLevel::Warning)
                                .show();
                            if ok == rfd::MessageDialogResult::Yes {
                                match backup::restore(&c) {
                                    Ok(()) => {
                                        self.settings = settings::load();
                                        self.mtime = settings::mtime();
                                        self.icons.clear();
                                        system::set_startup_entry(self.settings.startup);
                                        self.sync_theme(ctx);
                                        self.backup_msg = Some(format!(
                                            "Restored {} game(s) from {}",
                                            self.settings.games.len(),
                                            path.display()
                                        ));
                                    }
                                    Err(e) => self.backup_msg = Some(format!("Couldn't restore: {e}")),
                                }
                            }
                        }
                    }
                }
            }
            Action::OpenSteamKeyPage => {
                let _ = std::process::Command::new("explorer").arg("https://steamcommunity.com/dev/apikey").spawn();
            }
            Action::SetCrashLog(on) => {
                if !on {
                    trace("crash log switched off");
                }
                crate::log::set_enabled(on);
                self.update_settings(|s| s.crash_log = Some(on));
                if !on {
                    crate::log::delete_file(); // the background part closes its copy within a second
                }
            }
            Action::SetIcue(which, profile) => self.update_settings(|s| {
                if which == "game" {
                    s.icue_game_profile = profile;
                } else {
                    s.icue_desktop_profile = profile;
                }
            }),
            Action::MakePrimary(key) => {
                displays::set_monitor(Some(&key));
                self.refresh_displays_at = Some(Instant::now() + Duration::from_millis(800));
            }
            Action::Window(b) => match b {
                WindowButton::Minimise => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                WindowButton::Maximise => {
                    let maximised = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximised));
                }
                WindowButton::Close => ctx.send_viewport_cmd(ViewportCommand::Close),
            },
            Action::StartCore => {
                system::start_core();
                self.last_core_check = Instant::now() - Duration::from_secs(2); // re-check shortly
            }
            Action::Scan(a) => match a {
                ScanAction::Close => self.close_modal(),
                ScanAction::CloseNow => self.modal = None,
                ScanAction::RemoveMissing(paths) => {
                    trace(&format!("removing {} uninstalled game(s)", paths.len()));
                    self.update_settings(|s| s.games.retain(|g| !paths.contains(&g.path)));
                }
                ScanAction::Hide(key, hide) => self.update_settings(|s| {
                    s.hidden_games.retain(|h| *h != key);
                    if hide {
                        s.hidden_games.push(key);
                    }
                }),
                ScanAction::Add(chosen) => {
                    if chosen.is_empty() {
                        return;
                    }
                    self.update_settings(|s| {
                        let monitor = s.game_monitor_or_default();
                        for g in &chosen {
                            if scan::is_already_added(s, &g.exe, &g.folder) {
                                continue;
                            }
                            s.games.push(Game {
                                name: g.name.clone(),
                                process_name: paths::file_name(&g.exe),
                                path: g.exe.clone(),
                                monitor: monitor.clone(),
                                folder: Some(g.folder.clone()),
                                source: Some(g.source.clone()),
                                steam_appid: g.steam_appid,
                                steam_shortcut: None,
                                extra: Default::default(),
                            });
                        }
                    });
                    self.tab = Tab::Games;
                    if let Some(Modal::Scan(st)) = self.modal.as_mut() {
                        for g in &chosen {
                            st.untick(&scan::key(g));
                        }
                    }
                }
            },
        }
    }

    /// Fetch Steam icons in the background; the result shows under the key.
    fn fetch_steam_icons(&mut self, ctx: &egui::Context, key: String, force: bool) {
        if let Ok(mut m) = self.steam_msg.lock() {
            *m = Some("Fetching Steam icons…".into());
        }
        let shared = self.steam_msg.clone();
        let ctx = ctx.clone();
        crate::steam::update_in_background(key, force, move |msg| {
            if let Ok(mut m) = shared.lock() {
                *m = if msg.is_empty() { None } else { Some(msg) };
            }
            ctx.request_repaint();
        });
    }

    /// Close the open panel; the scan panel first asks about removing uninstalled games.
    fn close_modal(&mut self) {
        if let Some(Modal::Scan(st)) = self.modal.as_mut() {
            if st.needs_confirm() {
                st.ask_confirm();
                return;
            }
        }
        self.modal = None;
    }

    fn add_game(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Select a game's executable file")
            .add_filter("Game executable", &["exe"])
            .pick_file()
        else {
            return; // dialog cancelled
        };
        let path = path.to_string_lossy().into_owned();
        let norm = paths::norm(&path);
        if settings::load().games.iter().any(|g| paths::norm(&g.path) == norm) {
            message_box("Game already added", "This game has already been added to the list.");
            return;
        }
        let name = icons::product_name(&path);
        let process_name = paths::file_name(&path);
        self.update_settings(|s| {
            let monitor = s.game_monitor_or_default();
            s.games.push(Game {
                name,
                process_name,
                path,
                monitor,
                folder: None,
                source: None,
                steam_appid: None,
                steam_shortcut: None,
                extra: Default::default(),
            });
        });
        self.tab = Tab::Games;
    }
}

/// A settings card row: title and subtitle on the left, controls on the right.
fn setting_row(ui: &mut Ui, pal: &Pal, title: &str, subtitle: &str, controls: impl FnOnce(&mut Ui)) {
    // One settings row: title and subtitle on the left, controls on the right, both centred on
    // the same line. The text is measured first so the row's height is known before anything is
    // placed; the controls' width comes from the last frame (it only changes when they do).
    const CONTROL_H: f32 = 36.0;
    const PAD_Y: f32 = 10.0;
    const GAP: f32 = 14.0;
    let width = ui.available_width();
    let width_id = Id::new(("setting-row-controls", title));
    let controls_w: f32 = ui.data(|d| d.get_temp::<f32>(width_id)).unwrap_or(width * 0.45);
    let text_w = (width - controls_w - GAP).max(120.0);

    let title_g = ui.fonts(|f| f.layout(title.to_owned(), theme::bold(13.5), pal.text, text_w));
    let sub_g = ui.fonts(|f| f.layout(subtitle.to_owned(), theme::font(11.5), pal.muted, text_w));
    let text_h = title_g.size().y + 3.0 + sub_g.size().y;
    let row_h = text_h.max(CONTROL_H) + PAD_Y * 2.0;

    let (row, _) = ui.allocate_exact_size(vec2(width, row_h), Sense::hover());
    let top = row.center().y - text_h / 2.0;
    let sub_top = top + title_g.size().y + 3.0;
    ui.painter().galley(egui::pos2(row.left(), top), title_g, pal.text);
    ui.painter().galley(egui::pos2(row.left(), sub_top), sub_g, pal.muted);

    let area = Rect::from_min_max(egui::pos2(row.left() + text_w + GAP, row.top()), row.max);
    let used = ui
        .allocate_ui_at_rect(area, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.set_min_height(row_h);
                controls(ui);
            })
            .response
            .rect
        })
        .inner;
    // the controls' own width: from their left edge to the row's right edge
    let measured = (row.right() - used.left()).clamp(0.0, width - 120.0 - GAP);
    if (measured - controls_w).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(width_id, measured));
        ui.ctx().request_repaint();
    }
}

/// A panel drawn over the window, with the window dimmed behind it.
/// Returns what `add` returned, and whether the dimmed area was clicked.
fn show_modal<R>(
    ctx: &egui::Context,
    pal: &Pal,
    id: &str,
    size: Option<Vec2>,
    add: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    let screen = ctx.screen_rect();
    let mut outside = false;
    // panels sit on the Middle layer, so dropdown lists (Foreground) always open above them
    egui::Area::new(Id::new(("modal-dim", id))).order(Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        let resp = ui.allocate_rect(screen, Sense::click());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(160));
        outside = resp.clicked();
    });
    let size = size.map(|s| vec2(s.x.min(screen.width() - 32.0), s.y.min(screen.height() - 32.0)));
    let area = egui::Area::new(Id::new(("modal", id)))
        .order(Order::Middle)
        .pivot(egui::Align2::CENTER_CENTER)
        .fixed_pos(screen.center());
    let inner = area.show(ctx, |ui| {
        egui::Frame::none()
            .fill(pal.bg)
            .stroke(Stroke::new(1.0, pal.border))
            .rounding(14.0)
            .shadow(egui::epaint::Shadow {
                offset: vec2(0.0, 12.0),
                blur: 36.0,
                spread: 0.0,
                color: Color32::from_black_alpha(130),
            })
            .show(ui, |ui| {
                if let Some(s) = size {
                    ui.set_min_size(s);
                    ui.set_max_size(s);
                }
                add(ui)
            })
            .inner
    });
    ctx.move_to_top(inner.response.layer_id);
    (inner.inner, outside)
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Windows 11 rounded corners for the borderless window (once it exists)
        if !self.rounded && self.frames < 120 {
            self.frames += 1;
            if self.frames % 10 == 1 {
                self.rounded = system::round_own_window();
            }
        }
        self.tick();
        self.sync_theme(ctx);
        self.icons.poll(ctx);
        if crate::steam::take_icons_changed() {
            self.icons.clear(); // new Steam icons arrived
        }
        let pal = self.pal;
        let maximised = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let mut actions = Vec::new();

        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::none().fill(pal.bg))
            .show_separator_line(false)
            .resizable(false)
            .show(ctx, |ui| self.status_strip(ui, &mut actions));

        egui::CentralPanel::default().frame(egui::Frame::none().fill(pal.bg)).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.header(ui, ctx, &mut actions);
            ui.add_space(4.0);
            self.tab_bar(ui, &mut actions);
            ui.add_space(14.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            match self.tab {
                Tab::Games => self.games_page(ui, &mut actions),
                Tab::Settings => self.settings_page(ui, &mut actions),
            }
        });

        self.modals(ctx, &mut actions);

        // window controls: always on top, so they work even with a panel open
        let screen = ctx.screen_rect();
        let controls = egui::Area::new(Id::new("window-controls"))
            .order(Order::Foreground)
            .fixed_pos(pos2(screen.right() - 138.0, screen.top()))
            .show(ctx, |ui| theme::window_controls(ui, &pal, maximised));
        ctx.move_to_top(controls.response.layer_id);
        if let Some(b) = controls.inner {
            actions.push(Action::Window(b));
        }

        // a thin border around the whole window (none when maximised)
        if !maximised {
            ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::new("window-border"))).rect_stroke(
                screen.shrink(0.5),
                8.0,
                Stroke::new(1.0, pal.border),
            );
        }
        self.edge_resize(ctx, maximised);

        for a in actions {
            self.apply(a, ctx);
        }
        ctx.request_repaint_after(Duration::from_millis(1000));
    }
}
