//! "Scan for games": finds installed games from the major launchers and lets you add them in
//! one go. Opens on games you haven't added yet; New / Added / Hidden / All tabs.
use super::icon_store::IconStore;
use super::theme::{self, Icon, Kind, Pal};
use crate::paths;
use crate::scanner::{self, Found};
use crate::settings::Settings;
use egui::{vec2, Align, Layout, Margin, RichText, ScrollArea, Sense, Ui};
use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    New,
    Added,
    Hidden,
    All,
}

const FILTERS: [Filter; 4] = [Filter::New, Filter::Added, Filter::Hidden, Filter::All];

impl Filter {
    fn name(self) -> &'static str {
        match self {
            Filter::New => "New",
            Filter::Added => "Added",
            Filter::Hidden => "Hidden",
            Filter::All => "All",
        }
    }
}

enum Msg {
    Progress(String),
    Done(Vec<Found>),
    Steam(String),
}

pub struct ScanState {
    rx: Receiver<Msg>,
    detail: String,
    found: Option<Vec<Found>>,
    ticked: HashSet<String>, // folder keys (ticks survive filter changes)
    filter: Filter,
    /// Games in the list, added from a launcher, that the scan shows aren't installed any more
    missing: Option<Vec<Missing>>,
    /// Showing "remove these before closing?"
    confirming: bool,
    /// "Updating Steam icons…" / the result, when a Steam API key is set
    steam_msg: Option<String>,
}

#[derive(Clone)]
pub struct Missing {
    pub path: String,
    pub name: String,
    pub source: String,
}

/// Games in the list that came from a launcher and are no longer installed: the scan didn't
/// find them and their exe is gone. (Games added by hand are never touched.)
fn find_missing(settings: &Settings, found: &[Found]) -> Vec<Missing> {
    let found_exes: HashSet<String> = found.iter().map(|f| paths::norm(&f.exe)).collect();
    let found_folders: HashSet<String> = found.iter().map(|f| paths::folder_prefix(&f.folder)).collect();
    settings
        .games
        .iter()
        .filter(|g| g.source.as_deref().map(|s| !s.is_empty()).unwrap_or(false))
        .filter(|g| {
            let by_exe = !g.path.is_empty() && found_exes.contains(&paths::norm(&g.path));
            let by_folder = g
                .folder
                .as_deref()
                .filter(|f| !f.is_empty())
                .map(|f| found_folders.contains(&paths::folder_prefix(f)))
                .unwrap_or(false);
            !by_exe && !by_folder && !std::path::Path::new(&g.path).is_file()
        })
        .map(|g| Missing { path: g.path.clone(), name: g.name.clone(), source: g.source.clone().unwrap_or_default() })
        .collect()
}

pub enum ScanAction {
    Hide(String, bool),
    Add(Vec<Found>),
    /// Close (asks first if games need removing)
    Close,
    /// Close without asking
    CloseNow,
    /// Remove these games (by path) from the list
    RemoveMissing(Vec<String>),
}

/// The folder key a scanned game is known by (also what "Hide" saves).
pub fn key(g: &Found) -> String {
    paths::folder_prefix(&g.folder)
}

pub fn is_already_added(settings: &Settings, exe: &str, folder: &str) -> bool {
    let exe_n = if exe.is_empty() { None } else { Some(paths::norm(exe)) };
    let folder_n = if folder.is_empty() { None } else { Some(paths::folder_prefix(folder)) };
    for g in &settings.games {
        if !g.path.is_empty() {
            let p = paths::norm(&g.path);
            if exe_n.as_deref() == Some(p.as_str()) {
                return true;
            }
            if let Some(f) = &folder_n {
                if p.starts_with(f.as_str()) {
                    return true;
                }
            }
        }
        if let (Some(gf), Some(f)) = (g.folder.as_deref().filter(|s| !s.is_empty()), &folder_n) {
            if &paths::folder_prefix(gf) == f {
                return true;
            }
        }
    }
    false
}

fn status(g: &Found, settings: &Settings, hidden: &HashSet<&str>) -> Filter {
    if is_already_added(settings, &g.exe, &g.folder) {
        Filter::Added
    } else if hidden.contains(key(g).as_str()) {
        Filter::Hidden
    } else {
        Filter::New
    }
}

impl ScanState {
    pub fn start(ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("Scanner".into()).spawn(move || {
            let progress_tx = tx.clone();
            let progress_ctx = ctx.clone();
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                scanner::scan_all(&|name: &str| {
                    let _ = progress_tx.send(Msg::Progress(name.to_string()));
                    progress_ctx.request_repaint();
                })
            }))
            .unwrap_or_default();
            // read icons now, so the list shows them straight away
            for g in &found {
                let _ = std::panic::catch_unwind(|| crate::icons::get(&g.exe));
            }
            crate::log::trace(&format!("scan finished: {} games", found.len()));
            let steam: Vec<(String, u32)> =
                found.iter().filter_map(|g| g.steam_appid.map(|id| (g.folder.clone(), id))).collect();
            let _ = tx.send(Msg::Done(found));
            ctx.request_repaint();
            // your own Steam artwork: link Steam games to Steam and refresh their icons
            if crate::settings::load().steam_art_enabled() {
                let _ = tx.send(Msg::Steam("Updating icons from your Steam artwork…".into()));
                ctx.request_repaint();
                let msg = std::panic::catch_unwind(|| {
                    let targets = crate::steam::art_targets(&steam);
                    crate::steam::update_grid_icons(&targets, false)
                })
                .unwrap_or_default();
                let _ = tx.send(Msg::Steam(msg));
                ctx.request_repaint();
            }
            // with a Steam API key: Steam's official icons
            if let Some(key) = crate::settings::load().steam_key().map(str::to_string) {
                let _ = tx.send(Msg::Steam("Updating Steam icons…".into()));
                ctx.request_repaint();
                let msg =
                    std::panic::catch_unwind(|| crate::steam::update(&key, &steam, &[], false)).unwrap_or_default();
                let _ = tx.send(Msg::Steam(msg));
                ctx.request_repaint();
            }
        });
        ScanState {
            rx,
            detail: String::new(),
            found: None,
            ticked: HashSet::new(),
            filter: Filter::New,
            missing: None,
            confirming: false,
            steam_msg: None,
        }
    }

    /// True if closing should first ask about removing uninstalled games.
    pub fn needs_confirm(&self) -> bool {
        !self.confirming && self.missing.as_ref().map(|m| !m.is_empty()).unwrap_or(false)
    }

    pub fn ask_confirm(&mut self) {
        self.confirming = true;
    }

    pub fn untick(&mut self, key: &str) {
        self.ticked.remove(key);
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Progress(name) => self.detail = name,
                Msg::Done(found) => self.found = Some(found),
                Msg::Steam(m) => self.steam_msg = if m.is_empty() { None } else { Some(m) },
            }
        }
    }

    fn selected(&self, settings: &Settings, hidden: &HashSet<&str>) -> Vec<Found> {
        self.found
            .iter()
            .flatten()
            .filter(|g| self.ticked.contains(&key(g)) && status(g, settings, hidden) == Filter::New)
            .cloned()
            .collect()
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        pal: &Pal,
        settings: &Settings,
        target: &str,
        icons: &mut IconStore,
    ) -> Vec<ScanAction> {
        self.poll();
        let mut actions = Vec::new();
        egui::Frame::none().inner_margin(Margin { left: 24.0, right: 24.0, top: 22.0, bottom: 20.0 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(RichText::new("Find installed games").font(theme::bold(18.0)).color(pal.text));
                    ui.label(
                        RichText::new("Steam · Epic Games · GOG · EA app · Ubisoft Connect · Battle.net · Xbox")
                            .font(theme::font(12.0))
                            .color(pal.muted),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if theme::icon_button(ui, pal, Icon::Cross, 32.0, true, false).on_hover_text("Close").clicked() {
                        actions.push(ScanAction::Close);
                    }
                });
            });
            ui.add_space(12.0);

            let Some(found) = self.found.clone() else {
                // still scanning
                ui.add_space(80.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Scanning your launchers…").font(theme::font(13.0)).color(pal.text));
                    ui.add_space(10.0);
                    ui.add(egui::Spinner::new().size(24.0).color(theme::LINK));
                    ui.add_space(8.0);
                    ui.label(RichText::new(&self.detail).font(theme::font(11.0)).color(pal.muted));
                });
                return;
            };

            if self.missing.is_none() {
                let m = find_missing(settings, &found);
                if !m.is_empty() {
                    crate::log::trace(&format!("scan: {} game(s) in the list aren't installed any more", m.len()));
                }
                self.missing = Some(m);
            }
            let missing = self.missing.clone().unwrap_or_default();

            // ---- "remove these before closing?"
            if self.confirming {
                ui.add_space(40.0);
                theme::card(pal, 12.0).inner_margin(Margin::symmetric(20.0, 18.0)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let n = missing.len();
                    ui.label(
                        RichText::new(format!(
                            "Remove {n} game{} that {} installed any more?",
                            if n == 1 { "" } else { "s" },
                            if n == 1 { "isn't" } else { "aren't" }
                        ))
                        .font(theme::bold(15.0))
                        .color(pal.text),
                    );
                    ui.label(
                        RichText::new("The scan couldn't find these and their files are gone.")
                            .font(theme::font(12.0))
                            .color(pal.muted),
                    );
                    ui.add_space(10.0);
                    ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                        for m in &missing {
                            ui.horizontal(|ui| {
                                theme::letter_icon(ui, pal, &m.name, 26.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.label(RichText::new(&m.name).font(theme::bold(13.0)).color(pal.text));
                                    ui.label(
                                        RichText::new(format!("{}  ·  {}", m.source, paths::file_name(&m.path)))
                                            .font(theme::font(11.0))
                                            .color(pal.muted),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = format!("Remove {n} and close");
                            if theme::button(ui, pal, &label, None, Kind::Accent, None, 36.0, true).clicked() {
                                actions
                                    .push(ScanAction::RemoveMissing(missing.iter().map(|m| m.path.clone()).collect()));
                                actions.push(ScanAction::CloseNow);
                            }
                            if theme::button(ui, pal, "Cancel and close", None, Kind::Neutral, None, 36.0, true)
                                .on_hover_text("Keep them in the list")
                                .clicked()
                            {
                                actions.push(ScanAction::CloseNow);
                            }
                            if theme::button(ui, pal, "Back", None, Kind::Plain, None, 36.0, true).clicked() {
                                self.confirming = false;
                            }
                        });
                    });
                });
                return;
            }

            // ---- notice: games in the list that aren't installed any more
            if !missing.is_empty() {
                let n = missing.len();
                let names: Vec<&str> = missing.iter().take(3).map(|m| m.name.as_str()).collect();
                let more = if n > 3 { format!(" and {} more", n - 3) } else { String::new() };
                egui::Frame::none()
                    .fill(pal.accent_soft)
                    .rounding(10.0)
                    .inner_margin(Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new(format!(
                                "{n} game{} in your list {} installed any more",
                                if n == 1 { "" } else { "s" },
                                if n == 1 { "isn't" } else { "aren't" }
                            ))
                            .font(theme::bold(12.5))
                            .color(pal.text),
                        );
                        let text = format!(
                            "{}{more}. You'll be asked before they're removed when you close this.",
                            names.join(", ")
                        );
                        let text = theme::fit_text(ui, &text, &theme::font(11.5), ui.available_width());
                        ui.label(RichText::new(text).font(theme::font(11.5)).color(theme::ON_ACCENT_SOFT));
                    });
                ui.add_space(10.0);
            }

            if found.is_empty() {
                ui.add_space(80.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("No games found").font(theme::bold(15.0)).color(pal.text));
                    ui.label(
                        RichText::new("You can still add any game with “Add game”.")
                            .font(theme::font(12.0))
                            .color(pal.muted),
                    );
                });
                return;
            }

            let hidden: HashSet<&str> = settings.hidden_games.iter().map(|s| s.as_str()).collect();
            let statuses: Vec<(Found, Filter)> =
                found.iter().map(|g| (g.clone(), status(g, settings, &hidden))).collect();
            let count = |f: Filter| {
                if f == Filter::All {
                    statuses.len()
                } else {
                    statuses.iter().filter(|(_, s)| *s == f).count()
                }
            };
            let labels: Vec<String> = FILTERS.iter().map(|f| f.name().to_string()).collect();
            let badges: Vec<Option<usize>> = FILTERS.iter().map(|f| Some(count(*f))).collect();
            let sel = FILTERS.iter().position(|f| *f == self.filter).unwrap_or(0);
            if let Some(i) = theme::segmented(ui, pal, &labels, &badges, sel) {
                self.filter = FILTERS[i];
            }
            ui.add_space(6.0);

            let footer_h = 84.0;
            let list_h = (ui.available_height() - footer_h).max(80.0);
            let shown: Vec<&(Found, Filter)> =
                statuses.iter().filter(|(_, s)| self.filter == Filter::All || *s == self.filter).collect();
            let mut visible_new: Vec<String> = Vec::new();

            ScrollArea::vertical().max_height(list_h).min_scrolled_height(list_h).auto_shrink([false, false]).show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if shown.is_empty() {
                        let msg = match self.filter {
                            Filter::New => "Nothing new to add — every game found is already added or hidden.",
                            Filter::Added => "None of the games found have been added yet.",
                            Filter::Hidden => {
                                "No hidden games. Use “Hide” on games you never want to add (e.g. VR titles)."
                            }
                            Filter::All => "No games.",
                        };
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| {
                            ui.add(
                                egui::Label::new(RichText::new(msg).font(theme::font(12.0)).color(pal.muted))
                                    .wrap_mode(egui::TextWrapMode::Wrap),
                            );
                        });
                    }
                    for (g, st) in shown {
                        let k = key(g);
                        if *st == Filter::New {
                            visible_new.push(k.clone());
                        }
                        let ticked = self.ticked.contains(&k);
                        let frame = egui::Frame::none()
                            .fill(pal.card)
                            .stroke(egui::Stroke::new(1.0, if ticked { theme::ACCENT_HOVER } else { pal.border }))
                            .rounding(10.0)
                            .inner_margin(Margin { left: 12.0, right: 12.0, top: 8.0, bottom: 8.0 });
                        frame.show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if *st == Filter::New {
                                    if theme::checkbox(ui, pal, ticked).clicked() {
                                        toggle(&mut self.ticked, &k);
                                    }
                                } else {
                                    ui.add_space(24.0);
                                }
                                let art_id = if settings.steam_art_enabled() { g.steam_appid } else { None };
                                let tex =
                                    icons.get(ui.ctx(), &g.exe, art_id, settings.steam_key().and(g.steam_appid), 30.0);
                                theme::game_icon(ui, pal, tex.as_ref(), &g.name, 30.0);
                                let text_w = (ui.available_width() - 84.0).max(60.0);
                                let text_block = ui.allocate_ui_with_layout(
                                    vec2(text_w, 36.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        let dim = *st == Filter::Hidden;
                                        let name = theme::fit_text(ui, &g.name, &theme::bold(13.0), text_w);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(name).font(theme::bold(13.0)).color(if dim {
                                                    pal.muted
                                                } else {
                                                    pal.text
                                                }),
                                            )
                                            .selectable(false),
                                        );
                                        let sub = format!("{}  ·  {}", g.source, paths::file_name(&g.exe));
                                        let sub = theme::fit_text(ui, &sub, &theme::font(11.0), text_w);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(sub).font(theme::font(11.0)).color(pal.muted),
                                            )
                                            .selectable(false),
                                        );
                                    },
                                );
                                // clicking a new game's name ticks it
                                if *st == Filter::New && text_block.response.interact(Sense::click()).clicked() {
                                    toggle(&mut self.ticked, &k);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match st {
                                    Filter::Added => {
                                        let (rect, _) = ui.allocate_exact_size(vec2(64.0, 26.0), Sense::hover());
                                        ui.painter().rect_filled(rect, 6.0, pal.input);
                                        ui.painter().text(
                                            rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "Added",
                                            theme::bold(11.0),
                                            pal.muted,
                                        );
                                    }
                                    Filter::Hidden => {
                                        if theme::button(ui, pal, "Unhide", None, Kind::Neutral, Some(64.0), 26.0, true)
                                            .clicked()
                                        {
                                            actions.push(ScanAction::Hide(k.clone(), false));
                                        }
                                    }
                                    _ => {
                                        if theme::button(ui, pal, "Hide", None, Kind::Neutral, Some(64.0), 26.0, true)
                                            .clicked()
                                        {
                                            actions.push(ScanAction::Hide(k.clone(), true));
                                            self.ticked.remove(&k);
                                        }
                                    }
                                });
                            });
                        });
                    }
                },
            );

            // footer
            ui.add_space(10.0);
            ui.label(
                RichText::new(format!("New games will open on {target}")).font(theme::font(11.5)).color(pal.muted),
            );
            if let Some(m) = &self.steam_msg {
                ui.label(RichText::new(m).font(theme::font(11.5)).color(theme::LINK));
            }
            ui.add_space(6.0);
            let n = self.selected(settings, &hidden).len();
            let has_new = !visible_new.is_empty();
            ui.horizontal(|ui| {
                if theme::button(ui, pal, "Select all", None, Kind::Plain, None, 32.0, has_new).clicked() {
                    self.ticked.extend(visible_new.iter().cloned());
                }
                if theme::button(ui, pal, "Select none", None, Kind::Plain, None, 32.0, has_new).clicked() {
                    for k in &visible_new {
                        self.ticked.remove(k);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = if n > 0 {
                        format!("Add {n} game{}", if n == 1 { "" } else { "s" })
                    } else {
                        "Add games".into()
                    };
                    if theme::button(ui, pal, &text, Some(Icon::Plus), Kind::Accent, Some(140.0), 36.0, n > 0).clicked()
                    {
                        let chosen = self.selected(settings, &hidden);
                        for g in &chosen {
                            self.ticked.remove(&key(g));
                        }
                        actions.push(ScanAction::Add(chosen));
                    }
                    if theme::button(ui, pal, "Close", None, Kind::Neutral, Some(90.0), 36.0, true).clicked() {
                        actions.push(ScanAction::Close);
                    }
                });
            });
        });
        actions
    }
}

fn toggle(set: &mut HashSet<String>, k: &str) {
    if !set.remove(k) {
        set.insert(k.to_string());
    }
}
