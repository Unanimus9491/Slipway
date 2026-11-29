//! The hub: a tile per tool (live stats on built tools, "Coming soon" on planned ones) and the
//! EVE characters every tool shares.

use slipway_core::gamedata as data;
use slipway_core::shared::Shared;
use slipway_core::theme::*;
use slipway_core::widgets::*;
use slipway_core::tool::{Icon, Summary, Tone, Tool};
use eframe::egui::{self, Align2, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

/// Tools that aren't built yet, shown on the hub as "Coming soon".
pub struct Planned {
    pub name: &'static str,
    pub tagline: &'static str,
    pub blurb: [&'static str; 2],
    pub icon: Icon,
}

pub const PLANNED: [Planned; 2] = [
    Planned {
        name: "Planetary Interaction",
        tagline: "Colonies, extractors and production",
        blurb: ["Your PI setups across characters.", "Extractor timers and output at a glance."],
        icon: Icon::Planet,
    },
    Planned {
        name: "Fleet Planner",
        tagline: "Mining fleet output from fits, skills and pilots",
        blurb: ["Pick your pilots and their fits.", "See yield per hour, per ship and fleet-wide."],
        icon: Icon::Mining,
    },
];

const TILE_H: f32 = 236.0;
const TILE_GAP: f32 = 14.0;
const TILE_MAX_W: f32 = 340.0;
const TILE_MIN_W: f32 = 250.0;
const ICON: f32 = 46.0;

/// Draws the hub. Returns the index of a tool to open, if one was clicked.
pub fn show(ui: &mut Ui, sh: &mut Shared, tools: &[Box<dyn Tool>]) -> Option<usize> {
    let mut open = None;
    egui::CentralPanel::default_margins()
        .frame(egui::Frame::new().fill(GROUND).inner_margin(egui::Margin { left: 16, right: 16, top: 6, bottom: 0 }))
        .show(ui, |ui| {
            sh.update_banner(ui);
            donate_note(ui);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 16, bottom: 24 }).show(ui, |ui| {
                    header(ui);
                    section_label(ui, "TOOLS");
                    open = tiles(ui, sh, tools);
                    ui.add_space(26.0);
                    section_label(ui, "EVE CHARACTERS");
                    characters(ui, sh);
                });
            });
        });
    open
}

/// A small line pinned to the bottom of the hub, asking for ISK donations.
fn donate_note(ui: &mut Ui) {
    egui::Panel::bottom("hub_donate").resizable(false).show_separator_line(false).frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 10))).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                let f = font(11.5);
                let parts = [("If you find Slipway helpful, consider donating ISK to ", MUTED), ("Unanimus", GOLD_PALE), (" in game. o7", MUTED)];
                let w: f32 = parts.iter().map(|(t, c)| ui.painter().layout_no_wrap(t.to_string(), f.clone(), *c).size().x).sum();
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                ui.spacing_mut().item_spacing.x = 0.0;
                for (t, c) in parts {
                    ui.label(egui::RichText::new(t).font(f.clone()).color(c));
                }
            });
        });
    });
}

fn header(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(data::APP_NAME).font(font_bold(26.0)));
        ui.add_space(10.0);
        ui.label(egui::RichText::new(data::APP_TAGLINE).color(MUTED));
    });
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    paint_divider(ui.painter(), r.left(), r.right(), r.top() + 13.0);
}

fn section_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(font_bold(11.0)).color(MUTED));
    ui.add_space(6.0);
}

// ------------------------------------------------------------------ tiles
fn tiles(ui: &mut Ui, sh: &mut Shared, tools: &[Box<dyn Tool>]) -> Option<usize> {
    let count = tools.len() + PLANNED.len();
    let avail = ui.available_width();
    let cols = (((avail + TILE_GAP) / (TILE_MIN_W + TILE_GAP)).floor() as usize).clamp(1, count);
    let w = ((avail - TILE_GAP * (cols - 1) as f32) / cols as f32).min(TILE_MAX_W);
    let rows = count.div_ceil(cols);
    let (area, _) = ui.allocate_exact_size(vec2(avail, rows as f32 * (TILE_H + TILE_GAP) - TILE_GAP), Sense::hover());
    let at = |i: usize| {
        let (c, r) = (i % cols, i / cols);
        Rect::from_min_size(area.min + vec2(c as f32 * (w + TILE_GAP), r as f32 * (TILE_H + TILE_GAP)), vec2(w, TILE_H))
    };
    let last: Option<String> = sh.settings.get("last_tool");
    let mut open = None;
    for (i, tool) in tools.iter().enumerate() {
        let rect = at(i);
        let resp = ui.interact(rect, ui.scope_id().with(("tile", tool.id())), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let icon = tool.icon();
        let is_last = last.as_deref() == Some(tool.id());
        live_tile(ui.painter(), rect, tool.name(), tool.tagline(), icon, &tool.summary(sh), is_last, resp.hovered());
        if resp.clicked() {
            open = Some(i);
        }
    }
    for (j, p) in PLANNED.iter().enumerate() {
        planned_tile(ui.painter(), at(tools.len() + j), p.name, p.tagline, &p.blurb, p.icon);
    }
    open
}

/// Icon, name and tagline across the top of a tile. Returns the y below them.
fn tile_head(p: &egui::Painter, rect: Rect, name: &str, tagline: &str, icon: Icon, dim: f32) -> f32 {
    let fade = |c: Color32| c.gamma_multiply(dim);
    let icon_r = Rect::from_min_size(rect.min + vec2(16.0, 16.0), Vec2::splat(ICON));
    paint_icon(p, icon_r, icon, dim);
    let tx = icon_r.right() + 14.0;
    let wrap = rect.right() - 14.0 - tx;
    let name_g = p.layout(name.to_string(), font_bold(17.0), fade(TEXT), wrap);
    let tag_g = p.layout(tagline.to_string(), font(12.0), fade(MUTED), wrap);
    let block_h = name_g.size().y + 3.0 + tag_g.size().y;
    let top = (icon_r.center().y - block_h / 2.0).max(rect.top() + 12.0);
    let name_h = name_g.size().y;
    p.galley(pos2(tx, top), name_g, TEXT);
    let tag_bottom = top + name_h + 3.0 + tag_g.size().y;
    p.galley(pos2(tx, top + name_h + 3.0), tag_g, MUTED);
    tag_bottom.max(icon_r.bottom())
}

fn tile_footer_line(p: &egui::Painter, rect: Rect) -> f32 {
    let y = rect.bottom() - 40.0;
    p.rect_filled(Rect::from_min_size(pos2(rect.left() + 16.0, y), vec2(rect.width() - 32.0, 1.0)), 0, Color32::from_white_alpha(18));
    rect.bottom() - 20.0
}

#[allow(clippy::too_many_arguments)]
fn live_tile(p: &egui::Painter, rect: Rect, name: &str, tagline: &str, icon: Icon, s: &Summary, is_last: bool, hovered: bool) {
    shape_fill(p, rect, 10.0, CUT, CHARCOAL);
    let head_bottom = tile_head(p, rect, name, tagline, icon, 1.0);
    let body_top = head_bottom + 18.0;
    let mut tx = rect.left() + 16.0;
    if let Some((outer, inner)) = s.dial {
        let c = pos2(rect.left() + 16.0 + DIAL_R + 3.0, body_top + DIAL_R + 3.0);
        paint_dial(p, c, outer, inner, outer >= 1.0);
        tx = c.x + DIAL_R + 18.0;
    }
    let line_h = 21.0;
    let lines_top = if s.dial.is_some() { body_top + DIAL_R + 3.0 - line_h * s.lines.len() as f32 / 2.0 } else { body_top };
    for (k, line) in s.lines.iter().enumerate() {
        let mut x = tx;
        let y = lines_top + line_h * (k as f32 + 0.5);
        for (text, tone) in line {
            let (f, c) = match tone {
                Tone::Muted => (font(12.5), MUTED),
                Tone::Bold => (font_bold(12.5), TEXT),
                Tone::Gold => (font(12.5), GOLD),
                Tone::Pale => (font_bold(12.5), GOLD_PALE),
            };
            x = p.text(pos2(x, y), Align2::LEFT_CENTER, text, f, c).right();
        }
    }
    let fy = tile_footer_line(p, rect);
    if is_last {
        p.text(pos2(rect.left() + 16.0, fy), Align2::LEFT_CENTER, "LAST USED", font_bold(11.0), GOLD_PALE);
    }
    p.text(pos2(rect.right() - 16.0, fy), Align2::RIGHT_CENTER, "Open ›", font_bold(12.5), GOLD);
    let (width, color) = if hovered { (2.0, GOLD) } else { (1.2, pale_gold_a(115)) };
    shape_stroke(p, rect, 10.0, CUT, Stroke::new(width, color));
}

fn planned_tile(p: &egui::Painter, rect: Rect, name: &str, tagline: &str, blurb: &[&str; 2], icon: Icon) {
    const DIM: f32 = 0.45;
    shape_fill(p, rect, 10.0, CUT, CHARCOAL);
    let head_bottom = tile_head(p, rect, name, tagline, icon, DIM);
    let mut y = head_bottom + 18.0;
    let wrap = rect.width() - 32.0;
    for line in blurb {
        let g = p.layout(line.to_string(), font(12.5), MUTED.gamma_multiply(DIM), wrap);
        let h = g.size().y;
        p.galley(pos2(rect.left() + 16.0, y), g, MUTED);
        y += h + 2.0;
    }
    let fy = tile_footer_line(p, rect);
    p.text(pos2(rect.left() + 16.0, fy), Align2::LEFT_CENTER, "In development", font(12.0), MUTED);
    // "COMING SOON" label with a thin outline
    let g = p.layout_no_wrap("COMING SOON".to_string(), font_bold(10.5), GOLD_PALE);
    let lr = Rect::from_min_size(pos2(rect.right() - 16.0 - g.size().x - 16.0, fy - 10.0), vec2(g.size().x + 16.0, 20.0));
    shape_stroke(p, lr, 4.0, 4.0, Stroke::new(1.0, pale_gold_a(110)));
    p.galley(lr.center() - g.size() / 2.0, g, GOLD_PALE);
    shape_stroke(p, rect, 10.0, CUT, Stroke::new(1.2, BORDER));
}

/// Simple line-art icons for the tools, designed on a 48-unit square.
fn paint_icon(p: &egui::Painter, r: Rect, icon: Icon, dim: f32) {
    let k = r.width() / 48.0;
    let at = |x: f32, y: f32| r.min + vec2(x * k, y * k);
    let pale = Stroke::new(2.2, GOLD_PALE.gamma_multiply(dim));
    let faint = Stroke::new(2.2, GOLD_PALE.gamma_multiply(dim * 0.5));
    let gold = Stroke::new(2.2, GOLD.gamma_multiply(dim));
    match icon {
        Icon::Blueprint => {
            for v in [18.0, 30.0] {
                p.line_segment([at(6.0, v), at(42.0, v)], faint);
                p.line_segment([at(v, 6.0), at(v, 42.0)], faint);
            }
            p.rect_stroke(Rect::from_min_max(at(6.0, 6.0), at(42.0, 42.0)), 0.0, pale, egui::StrokeKind::Middle);
            p.line(vec![at(12.0, 36.0), at(22.0, 24.0), at(28.0, 31.0), at(36.0, 21.0)], gold);
        }
        Icon::Industry => {
            p.circle_stroke(at(24.0, 24.0), 7.0 * k, pale);
            p.circle_stroke(at(24.0, 24.0), 14.0 * k, faint);
            for i in 0..8 {
                let d = Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                let c = at(24.0, 24.0);
                p.line_segment([c + d * 13.0 * k, c + d * 19.0 * k], pale);
            }
        }
        Icon::Planet => {
            p.circle_stroke(at(24.0, 24.0), 12.0 * k, pale);
            let tilt = (-18f32).to_radians();
            let ring: Vec<Pos2> = (0..=48)
                .map(|i| {
                    let t = i as f32 / 48.0 * std::f32::consts::TAU;
                    let (x, y) = (21.0 * t.cos(), 7.0 * t.sin());
                    at(24.0 + x * tilt.cos() - y * tilt.sin(), 24.0 + x * tilt.sin() + y * tilt.cos())
                })
                .collect();
            p.line(ring, faint);
            p.circle_filled(at(38.0, 12.0), 2.4 * k, GOLD.gamma_multiply(dim));
        }
        Icon::Mining => {
            for (x, y) in [(6.0, 10.0), (6.0, 22.0), (12.0, 6.0)] {
                p.line_segment([at(x, y), at(29.0, 27.0)], Stroke::new(2.2, GOLD.gamma_multiply(dim * 0.75)));
            }
            let rock = [(30.0, 26.0), (37.0, 23.0), (43.0, 27.0), (44.0, 35.0), (38.0, 40.0), (30.0, 39.0), (27.0, 32.0)];
            let mut pts: Vec<Pos2> = rock.iter().map(|&(x, y)| at(x, y)).collect();
            pts.push(pts[0]);
            p.line(pts, pale);
        }
    }
}

// ------------------------------------------------------------------ characters
fn characters(ui: &mut Ui, sh: &mut Shared) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        let syncing = sh.sync.is_some();
        let mut login = false;
        for a in sh.accounts.iter() {
            let initials: String = a.name.split_whitespace().take(2).filter_map(|w| w.chars().next()).collect();
            let (status, warn) = if a.needs_login {
                ("Log in again".to_string(), true)
            } else if syncing {
                ("Syncing…".to_string(), false)
            } else if let Some(t) = &sh.last_synced {
                (format!("Synced {t}"), false)
            } else {
                ("Not synced yet".to_string(), false)
            };
            let resp = chip(ui, Some(&initials.to_uppercase()), &a.name, &status, warn);
            if a.needs_login
                && resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Log this character in again").clicked()
            {
                login = true;
            }
        }
        let add = if sh.accounts.is_empty() { "+ Log in with EVE" } else { "+ Add character" };
        if add_chip(ui, add).clicked() {
            login = true;
        }
        let note = if sh.accounts.is_empty() {
            "Log in to fill in your blueprints from your characters"
        } else {
            "Shared by all tools"
        };
        ui.label(egui::RichText::new(note).color(MUTED).font(font(12.0)));
        if login {
            sh.start_login();
        }
    });
}

fn chip(ui: &mut Ui, avatar: Option<&str>, name: &str, status: &str, warn: bool) -> egui::Response {
    let p = ui.painter();
    let ng = p.layout_no_wrap(name.to_string(), font_bold(12.5), TEXT);
    let sg = p.layout_no_wrap(status.to_string(), font(11.0), if warn { MISSING_WARN } else { MUTED });
    let text_w = ng.size().x.max(sg.size().x);
    let size = vec2(8.0 + 28.0 + 10.0 + text_w + 14.0, 44.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    shape(p, rect, 8.0, CUT_SMALL, SLOT, Stroke::new(1.2, if warn && resp.hovered() { GOLD_PALE } else { SLOT_BORDER }));
    let av = Rect::from_min_size(pos2(rect.left() + 8.0, rect.center().y - 14.0), Vec2::splat(28.0));
    if let Some(a) = avatar {
        shape_fill(p, av, 14.0, 5.0, SLOT_LIT);
        p.text(av.center(), Align2::CENTER_CENTER, a, font_bold(11.0), GOLD_PALE);
    }
    let tx = av.right() + 10.0;
    p.galley(pos2(tx, rect.center().y - ng.size().y - 1.0), ng, TEXT);
    p.galley(pos2(tx, rect.center().y + 1.0), sg, MUTED);
    resp
}

fn add_chip(ui: &mut Ui, label: &str) -> egui::Response {
    let g = ui.painter().layout_no_wrap(label.to_string(), font_bold(12.5), MUTED);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 28.0, 44.0), Sense::click());
    let color = if resp.hovered() { GOLD_PALE } else { BORDER };
    shape_stroke(ui.painter(), rect, 8.0, CUT_SMALL, Stroke::new(1.2, color));
    ui.painter().galley(rect.center() - g.size() / 2.0, g, if resp.hovered() { TEXT } else { MUTED });
    resp.on_hover_cursor(CursorIcon::PointingHand)
}
