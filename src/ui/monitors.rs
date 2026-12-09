//! The Monitors panel: shows the display layout. Click a display to make it primary; each
//! display's refresh rate can be changed underneath.
use super::theme::{self, Icon, Kind, Pal};
use crate::displays::Display;
use egui::{pos2, vec2, Align, Align2, Color32, CursorIcon, Layout, Margin, Rect, RichText, Sense, Stroke, Ui};
use std::collections::HashMap;

const BOX_W: f32 = 520.0;
const BOX_H: f32 = 240.0;

pub enum MonitorsAction {
    MakePrimary(String),
    /// (gdi name, Hz)
    SetRefresh(String, u32),
    Close,
}

/// The refresh rate dropdown's id for a display (its popup is lifted above the panel).
pub fn refresh_id(gdi: &str) -> egui::Id {
    egui::Id::new(("refresh-rate", gdi))
}

pub fn show(ui: &mut Ui, pal: &Pal, displays: &[Display], rates: &HashMap<String, Vec<u32>>) -> Vec<MonitorsAction> {
    let mut actions = Vec::new();
    egui::Frame::none().inner_margin(Margin { left: 24.0, right: 24.0, top: 20.0, bottom: 18.0 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_width(BOX_W);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new("Your displays").font(theme::bold(17.0)).color(pal.text));
                ui.label(
                    RichText::new("The highlighted display is primary. Click another display to make it primary.")
                        .font(theme::font(12.0))
                        .color(pal.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if theme::icon_button(ui, pal, Icon::Cross, 32.0, true, false).on_hover_text("Close").clicked() {
                    actions.push(MonitorsAction::Close);
                }
            });
        });
        ui.add_space(14.0);

        let (area, _) = ui.allocate_exact_size(vec2(BOX_W, BOX_H), Sense::hover());
        if displays.is_empty() {
            ui.painter().text(area.center(), Align2::CENTER_CENTER, "No displays found", theme::font(13.0), pal.muted);
        } else {
            let left = displays.iter().map(|d| d.x).min().unwrap_or(0);
            let top = displays.iter().map(|d| d.y).min().unwrap_or(0);
            let width = (displays.iter().map(|d| d.x + d.width).max().unwrap_or(1) - left).max(1) as f32;
            let height = (displays.iter().map(|d| d.y + d.height).max().unwrap_or(1) - top).max(1) as f32;
            let pad = 6.0;
            let scale = ((BOX_W - 2.0 * pad) / width).min((BOX_H - 2.0 * pad) / height);
            let ox = area.left() + (BOX_W - width * scale) / 2.0;
            let oy = area.top() + (BOX_H - height * scale) / 2.0;
            let gap = 5.0;
            for d in displays {
                let r = Rect::from_min_max(
                    pos2(ox + (d.x - left) as f32 * scale + gap, oy + (d.y - top) as f32 * scale + gap),
                    pos2(
                        ox + (d.x - left + d.width) as f32 * scale - gap,
                        oy + (d.y - top + d.height) as f32 * scale - gap,
                    ),
                );
                let resp = ui.interact(r, ui.id().with(("display", &d.key)), Sense::click());
                let primary = d.is_primary;
                let hovered = resp.hovered() && !primary;
                let fill = if primary {
                    theme::ACCENT
                } else if hovered {
                    pal.input_hover
                } else {
                    pal.card
                };
                let outline = if primary {
                    theme::ACCENT
                } else if hovered {
                    pal.link
                } else {
                    pal.border
                };
                ui.painter().rect_filled(r, 14.0, fill);
                ui.painter().rect_stroke(r, 14.0, Stroke::new(1.5, outline));
                let c = r.center();
                let (main, sub_c, faint) = if primary {
                    (Color32::WHITE, theme::ON_ACCENT_SOFT, theme::ON_ACCENT_SOFT)
                } else {
                    (pal.text, pal.text, pal.muted)
                };
                ui.painter().text(c + vec2(0.0, -16.0), Align2::CENTER_CENTER, &d.position, theme::bold(13.0), main);
                if let Some(model) = &d.model {
                    ui.painter().text(c + vec2(0.0, 3.0), Align2::CENTER_CENTER, model, theme::font(10.5), sub_c);
                }
                let line = format!("{}×{}{}", d.width, d.height, if primary { "  ·  Primary" } else { "" });
                ui.painter().text(c + vec2(0.0, 20.0), Align2::CENTER_CENTER, line, theme::font(10.5), faint);
                if !primary {
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        actions.push(MonitorsAction::MakePrimary(d.key.clone()));
                    }
                }
            }
        }
        // refresh rate per display, left to right like the layout above
        if !displays.is_empty() {
            ui.add_space(10.0);
            let gap = 12.0;
            let n = displays.len() as f32;
            let col_w = ((BOX_W - gap * (n - 1.0)) / n).min(200.0);
            let total = col_w * n + gap * (n - 1.0);
            ui.horizontal(|ui| {
                ui.set_width(BOX_W);
                ui.spacing_mut().item_spacing.x = gap;
                ui.add_space((BOX_W - total) / 2.0);
                for d in displays {
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        ui.spacing_mut().item_spacing.y = 5.0;
                        ui.label(
                            RichText::new(format!("{} · REFRESH RATE", d.position.to_uppercase()))
                                .font(theme::bold(10.5))
                                .color(pal.muted)
                                .extra_letter_spacing(0.6),
                        );
                        let list = rates.get(&d.gdi).cloned().unwrap_or_default();
                        let items: Vec<String> = list.iter().map(|hz| format!("{hz} Hz")).collect();
                        let selected = list.iter().position(|hz| *hz == d.refresh);
                        let current = if d.refresh > 0 { format!("{} Hz", d.refresh) } else { "Unknown".into() };
                        let enabled = list.len() > 1;
                        if let Some(i) = theme::dropdown_sized(
                            ui,
                            pal,
                            refresh_id(&d.gdi),
                            &current,
                            None,
                            &items,
                            selected,
                            col_w,
                            34.0,
                            enabled,
                        ) {
                            if let Some(hz) = list.get(i) {
                                if *hz != d.refresh {
                                    actions.push(MonitorsAction::SetRefresh(d.gdi.clone(), *hz));
                                }
                            }
                        }
                    });
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Refresh rates are the ones each display supports at its current resolution.")
                    .font(theme::font(11.5))
                    .color(pal.muted),
            );
        }
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.set_width(BOX_W);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::button(ui, pal, "Close", None, Kind::Neutral, Some(90.0), 36.0, true).clicked() {
                    actions.push(MonitorsAction::Close);
                }
            });
        });
    });
    actions
}
