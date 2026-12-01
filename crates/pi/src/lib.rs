//! Planetary Interaction: PI chains planned per character, drawn upright like the Industry
//! Planner's worktree (final product on top, one band per tier, raw materials at the bottom),
//! checked against that character's skills, with a Totals view across characters.
//!
//! Design rule (agreed with Unan): spacious and good-looking, not info-dense. Cards show only the
//! item, how many per hour and how many facilities; the sums live one click away.

use eframe::egui::{self, Align, Align2, Color32, CursorIcon, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use tetherworks_core::gamedata::atomic_write;
use tetherworks_core::icons::Icons;
use tetherworks_core::pi::{self, ChainNode, PiData};
use tetherworks_core::settings::Settings;
use tetherworks_core::shared::{Request, Shared, SkillSource, skills_from};
use tetherworks_core::theme::*;
use tetherworks_core::tool::{Icon, Summary, Tone, Tool};
use tetherworks_core::widgets::*;

const PLANS_FILE: &str = "pi_plans.json";
/// Card and band geometry, in canvas units (zoom 1).
const CARD: Vec2 = vec2(212.0, 118.0);
const BAND: f32 = 176.0;
const COL: f32 = 250.0;
const LEFT: f32 = 130.0;
const CUT: f32 = 10.0;

/// One PI plan: make `rate` of `product` per hour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub id: u64,
    pub product: u32,
    pub rate: u32,
    /// Shown instead of the product's name when set.
    #[serde(default)]
    pub name: String,
}

/// Plans by character ID.
type Plans = BTreeMap<u64, Vec<Plan>>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sel {
    Character(u64),
    Totals,
}

/// Skill levels used by the skill check: from a character, or set by hand for planning.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Skills {
    source: SkillSource,
    ccu: u8,
    ic: u8,
    /// Levels changed by hand while showing a character's skills ("planning ahead").
    overridden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    pan: Vec2,
    zoom: f32,
    fit: bool,
}

enum Dialog {
    None,
    /// Pick a product for a new plan (or a changed product when `change` is set).
    Product { search: String, change: Option<u64>, focus: bool },
    Rename { id: u64, name: String, focus: bool },
    Delete { id: u64 },
}

pub struct PiTool {
    dir: PathBuf,
    icons: Icons,
    plans: Plans,
    next_id: u64,
    sel: Option<Sel>,
    plan: Option<u64>,
    view: View,
    drawer: bool,
    skills: Skills,
    heads: u32,
    link_margin: u32,
    dialog: Dialog,
    settings_dirty: bool,
}

/// Colours for characters (chips, Totals bars), in login order.
const CHAR_COLOURS: [Color32; 6] = [
    GOLD,
    Color32::from_rgb(0x7f, 0xb2, 0xe5),
    Color32::from_rgb(0x9c, 0xc9, 0x8a),
    Color32::from_rgb(0xe0, 0x6f, 0xb0),
    Color32::from_rgb(0x9a, 0x83, 0xd6),
    Color32::from_rgb(0xe8, 0x74, 0x3b),
];
const OK: Color32 = Color32::from_rgb(0x9c, 0xc9, 0x8a);
const AMBER: Color32 = Color32::from_rgb(0xe0, 0xa4, 0x3a);

/// Soft colours for planet types (dots on raw material cards and the legend).
fn planet_colour(t: &str) -> Color32 {
    match t {
        "Barren" => Color32::from_rgb(0xa8, 0x9f, 0x94),
        "Gas" => Color32::from_rgb(0xe6, 0xc3, 0x5c),
        "Ice" => Color32::from_rgb(0xbf, 0xe3, 0xf2),
        "Lava" => Color32::from_rgb(0xe8, 0x74, 0x3b),
        "Oceanic" => Color32::from_rgb(0x3f, 0x8f, 0xd8),
        "Plasma" => Color32::from_rgb(0xe0, 0x6f, 0xb0),
        "Storm" => Color32::from_rgb(0x9a, 0x83, 0xd6),
        "Temperate" => Color32::from_rgb(0x7c, 0xc5, 0x76),
        _ => MUTED,
    }
}

fn tier_name(t: u8) -> &'static str {
    match t {
        0 => "Raw",
        1 => "Processed",
        2 => "Refined",
        3 => "Specialized",
        _ => "Advanced",
    }
}

fn tier_colour(t: u8) -> Color32 {
    match t {
        0 => Color32::from_rgb(0x6f, 0x67, 0x5f),
        1 => GOLD_PALE,
        2 => Color32::from_rgb(0xff, 0xc5, 0x4d),
        _ => GOLD,
    }
}

/// What a plan needs: its chain, planets and fit, worked out from the game data.
struct Worked {
    chain: Vec<ChainNode>,
    planets: Vec<pi::PlanetPlan>,
    fits: Vec<pi::Fit>,
}

fn work(pi: &PiData, plan: &Plan, ccu: u8, heads: u32, margin: f64) -> Worked {
    let chain = pi::chain(pi, plan.product, plan.rate as f64);
    let planets = pi::planets(pi, &chain, heads);
    let fits = planets.iter().map(|p| pi::fit(pi, p, ccu, margin)).collect();
    Worked { chain, planets, fits }
}

impl PiTool {
    pub fn new(sh: &Shared) -> Self {
        let dir = sh.dir.clone();
        // plans are the user's work: an unreadable file is set aside, never overwritten
        let plans: Plans = tetherworks_core::gamedata::load_or_set_aside(&dir.join(PLANS_FILE)).unwrap_or_default();
        let next_id = plans.values().flatten().map(|p| p.id).max().unwrap_or(0) + 1;
        let mut tool = Self {
            icons: Icons::new(dir.join("icons"), sh.ctx.clone()),
            dir,
            plans,
            next_id,
            sel: None,
            plan: None,
            view: View { pan: Vec2::ZERO, zoom: 1.0, fit: true },
            drawer: false,
            skills: Skills { source: SkillSource::Manual, ccu: 4, ic: 4, overridden: false },
            heads: sh.settings.get("pi_heads").unwrap_or(6),
            link_margin: sh.settings.get("pi_link_margin").unwrap_or(10),
            dialog: Dialog::None,
            settings_dirty: false,
        };
        let last: Option<u64> = sh.settings.get("pi_character");
        tool.select(last.filter(|id| sh.accounts.iter().any(|a| a.character_id == *id)).map(Sel::Character), sh);
        // automated screenshots: BPO_TEST_PI=totals | drawer
        if sh.test {
            match std::env::var("BPO_TEST_PI").as_deref() {
                Ok("totals") => tool.select(Some(Sel::Totals), sh),
                Ok("drawer") => tool.drawer = true,
                _ => {}
            }
        }
        tool
    }

    fn save_plans(&self) {
        if let Ok(json) = serde_json::to_vec_pretty(&self.plans) {
            let _ = atomic_write(&self.dir.join(PLANS_FILE), &json);
        }
    }

    /// The character's skill levels, or None if they haven't synced.
    fn char_levels(sh: &Shared, id: u64) -> Option<(u8, u8)> {
        Some((sh.skill_level(id, pi::SKILL_COMMAND_CENTER)?, sh.skill_level(id, pi::SKILL_PLANETS)?))
    }

    /// Select a character (or Totals) and reset the view and skill check to match.
    fn select(&mut self, sel: Option<Sel>, sh: &Shared) {
        self.sel = sel;
        self.plan = match sel {
            Some(Sel::Character(id)) => self.plans.get(&id).and_then(|v| v.first()).map(|p| p.id),
            _ => None,
        };
        self.view.fit = true;
        self.reset_skills(sh);
        if let Some(Sel::Character(id)) = sel {
            self.settings_dirty = true;
            let _ = id;
        }
    }

    fn reset_skills(&mut self, sh: &Shared) {
        if let Some(Sel::Character(id)) = self.sel
            && let Some((ccu, ic)) = Self::char_levels(sh, id)
        {
            self.skills = Skills { source: SkillSource::Character(id), ccu, ic, overridden: false };
        } else {
            self.skills.source = SkillSource::Manual;
            self.skills.overridden = false;
        }
    }

    fn char_plans(&self, id: u64) -> &[Plan] {
        self.plans.get(&id).map_or(&[], |v| v.as_slice())
    }

    /// Planets a character's plans use, and how many they may run (None if skills unknown).
    fn char_planets(&self, sh: &Shared, id: u64) -> (u32, Option<u32>) {
        let levels = Self::char_levels(sh, id);
        let ccu = levels.map_or(5, |l| l.0);
        let used = self.char_plans(id).iter().map(|p| work(&sh.pi, p, ccu, self.heads, self.margin()).planets.len() as u32).sum();
        (used, levels.map(|l| pi::planet_cap(l.1)))
    }

    fn margin(&self) -> f64 {
        self.link_margin as f64 / 100.0
    }

    fn plan_name(&self, pi: &PiData, p: &Plan) -> String {
        if p.name.trim().is_empty() { pi.name(p.product).to_string() } else { p.name.clone() }
    }

    // ------------------------------------------------------------------ top: header, characters
    fn header(&mut self, ui: &mut Ui, sh: &mut Shared) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if home_button(ui).on_hover_text("Back to the hub (Ctrl+H)").clicked() {
                sh.requests.push(Request::Home);
            }
            ui.label(RichText::new("›").font(font_bold(22.0)).color(MUTED));
            ui.label(RichText::new("Planetary Interaction").font(font_bold(26.0)));
        });
        ui.add_space(10.0);
    }

    fn characters(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            for (i, a) in sh.accounts.iter().enumerate() {
                let (used, cap) = self.char_planets(sh, a.character_id);
                let sub = match cap {
                    Some(c) => format!("{used} of {c} planets"),
                    None => format!("{used} planets · log in again for skills"),
                };
                let over = cap.is_some_and(|c| used > c);
                let on = self.sel == Some(Sel::Character(a.character_id));
                if chip(ui, &initials(&a.name), CHAR_COLOURS[i % CHAR_COLOURS.len()], &a.name, &sub, over, on, false).clicked() {
                    pick = Some(Sel::Character(a.character_id));
                }
            }
            if chip(ui, "Σ", GOLD, "Totals", "all characters", false, self.sel == Some(Sel::Totals), true).clicked() {
                pick = Some(Sel::Totals);
            }
        });
        if let Some(p) = pick
            && self.sel != Some(p)
        {
            self.select(Some(p), sh);
        }
        ui.add_space(12.0);
    }

    fn plan_cards(&mut self, ui: &mut Ui, sh: &mut Shared, id: u64) {
        let ccu = Self::char_levels(sh, id).map_or(5, |l| l.0);
        let mut open = None;
        let mut menu: Option<(u64, bool)> = None; // (plan, delete?)
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            for p in self.char_plans(id) {
                let w = work(&sh.pi, p, ccu, self.heads, self.margin());
                let ok = w.fits.iter().all(|f| f.fits());
                let made = w.chain.first().map_or(0.0, |n| n.per_hour);
                let sub = format!("{} / hour · {} planet{}", thousands(made.round() as u64), w.planets.len(), if w.planets.len() == 1 { "" } else { "s" });
                let resp = plan_card(ui, &self.plan_name(&sh.pi, p), &sub, ok, self.plan == Some(p.id));
                if resp.clicked() {
                    open = Some(p.id);
                }
                resp.context_menu(|ui| {
                    if ui.button("Rename…").clicked() {
                        menu = Some((p.id, false));
                        ui.close();
                    }
                    if ui.button(RichText::new("Delete").color(MISSING_WARN)).clicked() {
                        menu = Some((p.id, true));
                        ui.close();
                    }
                });
            }
            if add_card(ui).on_hover_text("Plan a new PI chain for this character").clicked() {
                self.dialog = Dialog::Product { search: String::new(), change: None, focus: true };
            }
        });
        if let Some(p) = open {
            self.plan = Some(p);
            self.view.fit = true;
        }
        match menu {
            Some((p, false)) => {
                let name = self.char_plans(id).iter().find(|x| x.id == p).map(|x| x.name.clone()).unwrap_or_default();
                self.dialog = Dialog::Rename { id: p, name, focus: true };
            }
            Some((p, true)) => self.dialog = Dialog::Delete { id: p },
            None => {}
        }
        ui.add_space(12.0);
    }

    // ------------------------------------------------------------------ toolbar
    fn toolbar(&mut self, ui: &mut Ui, sh: &mut Shared, id: u64, w: &Worked) {
        let ok = verdict(w, self.skills.ic, self.others(sh, id)).0;
        let tot = pi::factory_totals(&w.chain);
        let raws = pi::raw_needs(&w.chain).len();
        let drawer_open = self.drawer;
        let mut toggle = false;
        let current = self.plan;
        let Some(plan) = self.plans.get_mut(&id).and_then(|v| v.iter_mut().find(|p| Some(p.id) == current)) else { return };
        let mut change_product = false;
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(RichText::new("Make").color(MUTED));
            if shaped_button(ui, &format!("{}  ›", sh.pi.name(plan.product)), false, 30.0).on_hover_text("Choose another product").clicked() {
                change_product = true;
            }
            let mut rate = plan.rate as i32;
            ui.add(egui::DragValue::new(&mut rate).range(1..=500).speed(0.2));
            if rate as u32 != plan.rate {
                plan.rate = rate.max(1) as u32;
                changed = true;
            }
            ui.label(RichText::new("per hour").color(MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                let label = if ok { "Skill check · fits" } else { "Skill check · doesn't fit" };
                if pill(ui, label, if ok { OK } else { MISSING_WARN }, drawer_open).clicked() {
                    toggle = true;
                }
                ui.add_space(16.0);
                // right to left: raw materials last on screen
                stat(ui, raws as u64, "raw materials");
                for (f, n) in tot.values().rev() {
                    stat(ui, *n as u64, f.label());
                }
            });
        });
        let plan_id = plan.id;
        if toggle {
            self.drawer = !self.drawer;
        }
        if change_product {
            self.dialog = Dialog::Product { search: String::new(), change: Some(plan_id), focus: true };
        }
        if changed {
            self.save_plans();
        }
        ui.add_space(10.0);
    }

    /// Planets the selected character's other plans use.
    fn others(&self, sh: &Shared, id: u64) -> u32 {
        self.char_plans(id)
            .iter()
            .filter(|p| Some(p.id) != self.plan)
            .map(|p| work(&sh.pi, p, self.skills.ccu, self.heads, self.margin()).planets.len() as u32)
            .sum()
    }

    // ------------------------------------------------------------------ canvas
    fn canvas(&mut self, ui: &mut Ui, pi: &PiData, w: &Worked) {
        let nodes = &w.chain;
        let legend_h = 34.0;
        let rect = ui.available_rect_before_wrap();
        let rect = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - legend_h));
        let bg = ui.allocate_rect(rect, Sense::click_and_drag());
        let top = nodes.first().map_or(0, |n| n.tier);
        let leaves = nodes.iter().filter(|n| n.kids.is_empty()).count().max(1);
        let world = vec2(LEFT + leaves as f32 * COL + 30.0, (top as f32 + 1.0) * BAND);
        let view = &mut self.view;
        if view.fit {
            view.fit = false;
            let z = ((rect.width() - 20.0) / world.x).min((rect.height() - 10.0) / world.y).clamp(0.35, 1.0);
            view.zoom = z;
            view.pan = vec2(((rect.width() - world.x * z) / 2.0).max(0.0), ((rect.height() - world.y * z) / 2.0).max(0.0));
        }
        if bg.dragged() {
            view.pan += bg.drag_delta();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if bg.hovered() {
            let (scroll, pinch, pointer) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let factor = pinch * (scroll * 0.0025).exp();
            if (factor - 1.0).abs() > 1e-4
                && let Some(p) = pointer
            {
                let z = (view.zoom * factor).clamp(0.3, 1.6);
                let at = p - rect.min;
                view.pan = at - (at - view.pan) * (z / view.zoom);
                view.zoom = z;
            }
        }
        let z = view.zoom;
        let to_screen = |p: Pos2| rect.min + view.pan + p.to_vec2() * z;
        let painter = ui.painter_at(rect);

        // dot-grid sheet
        let step = 22.0 * z;
        if step > 6.0 {
            let off = vec2(view.pan.x.rem_euclid(step), view.pan.y.rem_euclid(step));
            let mut y = rect.top() + off.y;
            while y < rect.bottom() {
                let mut x = rect.left() + off.x;
                while x < rect.right() {
                    painter.circle_filled(pos2(x, y), 0.8, Color32::from_white_alpha(10));
                    x += step;
                }
                y += step;
            }
        }
        // thin rules between tiers, quiet labels on the left
        for i in 0..=top {
            let tier = top - i;
            let y0 = to_screen(pos2(0.0, i as f32 * BAND)).y;
            if i > 0 {
                painter.line_segment([pos2(rect.left() + 18.0, y0), pos2(rect.right() - 18.0, y0)], Stroke::new(1.0, BORDER));
            }
            let ly = y0 + BAND * z / 2.0;
            painter.text(pos2(rect.left() + 22.0, ly - 9.0), Align2::LEFT_CENTER, format!("P{tier}"), font_bold(15.0), GOLD_PALE);
            painter.text(pos2(rect.left() + 22.0, ly + 9.0), Align2::LEFT_CENTER, tier_name(tier), font(12.0), MUTED);
        }

        // card positions, hover and the lit branch
        let card_at = |n: &ChainNode| {
            let x = LEFT + COL * (n.x + 0.5) - CARD.x / 2.0;
            let y = (top - n.tier) as f32 * BAND + (BAND - CARD.y) / 2.0;
            Rect::from_min_size(to_screen(pos2(x, y)), CARD * z)
        };
        let rects: Vec<Rect> = nodes.iter().map(card_at).collect();
        let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p) && !bg.dragged());
        let hover = pointer.and_then(|p| rects.iter().position(|r| r.contains(p)));
        let mut lit: HashSet<usize> = HashSet::new();
        if let Some(h) = hover {
            let mut i = Some(h);
            while let Some(j) = i {
                lit.insert(j);
                i = nodes[j].parent;
            }
            let mut stack = vec![h];
            while let Some(j) = stack.pop() {
                lit.insert(j);
                stack.extend(&nodes[j].kids);
            }
        }
        let dim = |i: usize| hover.is_some() && !lit.contains(&i);

        // links: dashed gold curves from each input up to the card it feeds, ending in a dot
        for (i, n) in nodes.iter().enumerate() {
            let Some(p) = n.parent else { continue };
            let (a, b) = (rects[i].center_top(), rects[p].center_bottom() + vec2(0.0, 4.0 * z));
            let my = (a.y + b.y) / 2.0;
            let pts: Vec<Pos2> = (0..=24)
                .map(|k| {
                    let t = k as f32 / 24.0;
                    let u = 1.0 - t;
                    let x = u * u * u * a.x + 3.0 * u * u * t * a.x + 3.0 * u * t * t * b.x + t * t * t * b.x;
                    let y = u * u * u * a.y + 3.0 * u * u * t * my + 3.0 * u * t * t * my + t * t * t * b.y;
                    pos2(x, y)
                })
                .collect();
            let alpha = if dim(i) || dim(p) { 0.16 } else { 0.55 };
            painter.extend(egui::Shape::dashed_line(&pts, Stroke::new(2.0 * z.max(0.5), GOLD.gamma_multiply(alpha)), 6.0 * z, 5.0 * z));
            painter.circle_filled(b - vec2(0.0, 1.0 * z), 4.0 * z, GOLD.gamma_multiply(alpha + 0.2));
        }
        // cards
        for (i, n) in nodes.iter().enumerate() {
            self.card(&painter, rects[i], z, pi, n, i == 0, hover.is_some() && lit.contains(&i), dim(i));
        }
        if hover.is_some() {
            ui.ctx().request_repaint();
        }

        // legend: planet types, the ones this chain uses brighter
        let used: HashSet<&String> = pi::raw_needs(nodes).keys().filter_map(|r| pi.raw_planets.get(r)).flatten().collect();
        let lrect = Rect::from_min_size(pos2(rect.left(), rect.bottom()), vec2(rect.width(), legend_h));
        let lp = ui.painter_at(lrect);
        lp.line_segment([lrect.left_top(), lrect.right_top()], Stroke::new(1.0, BORDER));
        let mut x = lrect.left() + 18.0;
        for t in &pi.planet_types {
            let a = if used.contains(t) { 1.0 } else { 0.35 };
            lp.circle_filled(pos2(x + 5.0, lrect.center().y), 5.0, planet_colour(t).gamma_multiply(a));
            let g = lp.layout_no_wrap(t.clone(), font(12.0), MUTED.gamma_multiply(a));
            let gw = g.size().x;
            lp.galley(pos2(x + 15.0, lrect.center().y - g.size().y / 2.0), g, MUTED);
            x += gw + 34.0;
        }
        ui.allocate_rect(lrect, Sense::hover());
    }

    #[allow(clippy::too_many_arguments)]
    fn card(&mut self, p: &egui::Painter, r: Rect, z: f32, pi: &PiData, n: &ChainNode, root: bool, lit: bool, dim: bool) {
        let a = if dim { 0.38 } else { 1.0 };
        shape_fill(p, r, CUT * z, CUT * z, CHARCOAL.gamma_multiply(if dim { 0.7 } else { 1.0 }));
        let at = |x: f32, y: f32| r.min + vec2(x, y) * z;
        let name = pi.name(n.item);
        // icon: the item's own, else a tier tile
        let ir = Rect::from_min_size(at(16.0, 14.0), Vec2::splat(34.0 * z));
        if let Some(t) = self.icons.item(n.item) {
            p.image(t.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(a));
        } else {
            p.rect_filled(ir, 7.0 * z, tier_colour(n.tier).gamma_multiply(a));
            p.text(ir.center(), Align2::CENTER_CENTER, format!("P{}", n.tier), font_bold(11.0 * z), Color32::from_rgb(0x1b, 0x14, 0x08).gamma_multiply(a));
        }
        let text_w = (CARD.x - 60.0 - 12.0) * z;
        // long names wrap onto a second line (then the small label moves down)
        let one = p.layout_no_wrap(name.to_string(), font_bold(13.5 * z), TEXT);
        let two_lines = one.size().x > text_w;
        if two_lines {
            let (first, rest) = split_name(p, name, font_bold(13.5 * z), text_w);
            p.text(at(60.0, 17.0), Align2::LEFT_CENTER, first, font_bold(13.5 * z), TEXT.gamma_multiply(a));
            p.text(at(60.0, 33.0), Align2::LEFT_CENTER, elide(p, &rest, font_bold(13.5 * z), text_w), font_bold(13.5 * z), TEXT.gamma_multiply(a));
        } else {
            p.text(at(60.0, 24.0), Align2::LEFT_CENTER, name, font_bold(13.5 * z), TEXT.gamma_multiply(a));
        }
        let label = if root {
            "FINAL PRODUCT".to_string()
        } else if n.tier == 0 {
            "EXTRACT".to_string()
        } else {
            tier_name(n.tier).to_uppercase()
        };
        p.text(at(60.0, if two_lines { 49.0 } else { 41.0 }), Align2::LEFT_CENTER, label, font_bold(10.0 * z), MUTED.gamma_multiply(a));
        // figures: per hour, and facilities
        let fy = if n.tier == 0 { 74.0 } else { 86.0 };
        let g = p.layout_no_wrap(thousands(n.per_hour.round() as u64), font_bold(15.0 * z), GOLD_PALE.gamma_multiply(a));
        let gw = g.size().x;
        p.galley(at(16.0, fy) - vec2(0.0, g.size().y / 2.0), g, GOLD_PALE);
        p.text(at(16.0, fy) + vec2(gw + 4.0 * z, 1.0 * z), Align2::LEFT_CENTER, "/ hour", font(11.5 * z), MUTED.gamma_multiply(a));
        if let Some(f) = n.factory {
            p.text(at(CARD.x - 16.0, fy), Align2::RIGHT_CENTER, format!("{} {}", n.factories, f.label()), font(12.0 * z), MUTED.gamma_multiply(a));
        }
        // raw: planet-type dots
        if n.tier == 0
            && let Some(types) = pi.raw_planets.get(&n.item)
        {
            for (i, t) in types.iter().enumerate() {
                let c = at(22.0 + i as f32 * 18.0, 100.0);
                p.circle_filled(c, 6.0 * z, planet_colour(t).gamma_multiply(a));
                p.circle_stroke(c, 6.0 * z, Stroke::new(1.0, Color32::from_black_alpha(90)));
            }
        }
        let (w, c) = if root {
            (2.0, GOLD)
        } else if lit {
            (1.6, GOLD_PALE)
        } else {
            (1.2, pale_gold_a(if dim { 45 } else { 110 }))
        };
        shape_stroke(p, r, CUT * z, CUT * z, Stroke::new(w, c));
    }

    // ------------------------------------------------------------------ skill check drawer
    fn drawer(&mut self, ui: &mut Ui, sh: &mut Shared, id: u64, w: &Worked) {
        let name = sh.accounts.iter().find(|a| a.character_id == id).map_or("this character".to_string(), |a| a.name.clone());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Skill check").font(font_bold(16.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("×").font(font(18.0)).color(MUTED)).frame(false)).on_hover_text("Close").clicked() {
                    self.drawer = false;
                }
            });
        });
        ui.label(RichText::new(format!("Can {name} hold this plan? Each planet's buildings against the command center their skills allow.")).color(MUTED));
        ui.add_space(10.0);
        let row = |ui: &mut Ui, label: &str, add: &mut dyn FnMut(&mut Ui)| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| add(ui));
            });
            ui.add_space(4.0);
        };
        let mut source = self.skills.source;
        row(ui, "Skills from", &mut |ui| {
            skills_from(ui, "pi_skills_from", sh, &mut source);
        });
        if source != self.skills.source {
            match source {
                SkillSource::Character(c) => {
                    if let Some((ccu, ic)) = Self::char_levels(sh, c) {
                        self.skills = Skills { source, ccu, ic, overridden: false };
                    } else {
                        self.skills.source = source;
                    }
                }
                SkillSource::Manual => {
                    self.skills.source = source;
                    self.skills.overridden = false;
                }
            }
        }
        let note = match self.skills.source {
            SkillSource::Character(c) if !sh.has_skills(c) => "This character's skills haven't synced: log them in again, then sync.".to_string(),
            SkillSource::Character(c) if self.skills.overridden => {
                let n = sh.accounts.iter().find(|a| a.character_id == c).map_or("", |a| a.name.as_str());
                format!("Changed by hand: planning ahead of {n}'s real skills.")
            }
            SkillSource::Character(_) => "From your last EVE sync. Change a level to plan training.".to_string(),
            SkillSource::Manual => "Your own levels, for planning.".to_string(),
        };
        ui.label(RichText::new(note).color(MUTED).font(font(11.5)));
        ui.add_space(8.0);
        let (mut ccu, mut ic) = (self.skills.ccu as usize, self.skills.ic as usize);
        let levels = ["0", "1", "2", "3", "4", "5"];
        row(ui, "Command Center Upgrades", &mut |ui| combo(ui, "pi_ccu", 56.0, &mut ccu, &levels));
        row(ui, "Interplanetary Consolidation", &mut |ui| combo(ui, "pi_ic", 56.0, &mut ic, &levels));
        if (ccu as u8, ic as u8) != (self.skills.ccu, self.skills.ic) {
            self.skills.ccu = ccu as u8;
            self.skills.ic = ic as u8;
            self.skills.overridden = matches!(self.skills.source, SkillSource::Character(_));
        }
        let (mut heads, mut margin) = (self.heads as i32, self.link_margin as i32);
        row(ui, "Heads per extractor", &mut |ui| {
            ui.add(egui::DragValue::new(&mut heads).range(1..=10).speed(0.1));
        });
        row(ui, "Room for links", &mut |ui| {
            ui.label("%");
            ui.add(egui::DragValue::new(&mut margin).range(0..=40).speed(0.2));
        });
        if heads as u32 != self.heads || margin as u32 != self.link_margin {
            self.heads = heads as u32;
            self.link_margin = margin as u32;
            self.settings_dirty = true;
        }
        ui.add_space(8.0);
        let others = self.others(sh, id);
        let (ok, text) = verdict(w, self.skills.ic, others);
        let (fill, col) = if ok { (Color32::from_rgb(0x1f, 0x2a, 0x1c), OK) } else { (Color32::from_rgb(0x2c, 0x1d, 0x19), MISSING_WARN) };
        egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 9)).corner_radius(frame_radius(4)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).font(font_bold(13.0)).color(col));
        });
        ui.add_space(6.0);
        for (p, f) in w.planets.iter().zip(&w.fits) {
            planet_box(ui, sh, p, f);
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "Striped = room kept for links ({}%): their real cost depends on how far apart you place buildings.",
                self.link_margin
            ))
            .color(MUTED)
            .font(font(11.5)),
        );
        ui.add_space(8.0);
        egui::CollapsingHeader::new(RichText::new("How this is worked out").color(GOLD_PALE)).id_salt("pi_how").show(ui, |ui| how(ui, &sh.pi));
    }

    // ------------------------------------------------------------------ totals
    fn totals(&mut self, ui: &mut Ui, sh: &mut Shared) {
        struct Prod {
            rate: f64,
            by: Vec<(usize, String, f64)>,
        }
        let mut per: BTreeMap<u32, Prod> = BTreeMap::new();
        let (mut used, mut cap, mut plans, mut running) = (0u32, 0u32, 0usize, 0usize);
        for (i, a) in sh.accounts.iter().enumerate() {
            let (u, c) = self.char_planets(sh, a.character_id);
            used += u;
            cap += c.unwrap_or(0);
            let ps = self.char_plans(a.character_id);
            plans += ps.len();
            running += usize::from(!ps.is_empty());
            for p in ps {
                let made = pi::chain(&sh.pi, p.product, p.rate as f64).first().map_or(0.0, |n| n.per_hour);
                let e = per.entry(p.product).or_insert(Prod { rate: 0.0, by: vec![] });
                e.rate += made;
                e.by.push((i, a.name.clone(), made));
            }
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 40.0;
                big_stat(ui, &per.len().to_string(), "products");
                big_stat(ui, &plans.to_string(), "plans");
                big_stat(ui, &format!("{used} / {cap}"), "planets used");
                big_stat(ui, &format!("{running} / {}", sh.accounts.len()), "characters running PI");
            });
            ui.add_space(22.0);
            if per.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("No PI plans yet").font(font_bold(16.0)));
                    ui.label(RichText::new("Pick a character above and add a plan; everything they make adds up here.").color(MUTED));
                });
                return;
            }
            let avail = ui.available_width();
            let cols = ((avail + 16.0) / (300.0 + 16.0)).floor().max(1.0) as usize;
            let w = (avail - 16.0 * (cols - 1) as f32) / cols as f32;
            let items: Vec<(&u32, &Prod)> = per.iter().collect();
            for row in items.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    for (product, prod) in row {
                        let (r, _) = ui.allocate_exact_size(vec2(w, 176.0), Sense::hover());
                        let p = ui.painter();
                        shape_fill(p, r, CUT, CUT, CHARCOAL);
                        shape_stroke(p, r, CUT, CUT, Stroke::new(1.2, pale_gold_a(110)));
                        let tier = sh.pi.tier(**product);
                        let ir = Rect::from_min_size(r.min + vec2(20.0, 18.0), Vec2::splat(34.0));
                        if let Some(t) = self.icons.item(**product) {
                            p.image(t.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                        } else {
                            p.rect_filled(ir, 7.0, tier_colour(tier));
                            p.text(ir.center(), Align2::CENTER_CENTER, format!("P{tier}"), font_bold(11.0), Color32::from_rgb(0x1b, 0x14, 0x08));
                        }
                        p.text(r.min + vec2(66.0, 28.0), Align2::LEFT_CENTER, sh.pi.name(**product), font_bold(15.0), TEXT);
                        p.text(r.min + vec2(66.0, 45.0), Align2::LEFT_CENTER, tier_name(tier).to_uppercase(), font_bold(10.0), MUTED);
                        let g = p.layout_no_wrap(thousands(prod.rate.round() as u64), font_bold(34.0), GOLD_PALE);
                        let gw = g.size().x;
                        p.galley(r.min + vec2(20.0, 66.0), g, GOLD_PALE);
                        p.text(r.min + vec2(28.0 + gw, 88.0), Align2::LEFT_CENTER, "/ hour", font(13.0), MUTED);
                        let day = prod.rate * 24.0;
                        p.text(
                            r.min + vec2(20.0, 116.0),
                            Align2::LEFT_CENTER,
                            format!("{} a day · {} a month", thousands(day.round() as u64), thousands((day * 30.0).round() as u64)),
                            font(12.5),
                            MUTED,
                        );
                        // who contributes: a bar coloured by character, then a legend
                        let bar = Rect::from_min_size(r.min + vec2(20.0, 132.0), vec2(r.width() - 40.0, 8.0));
                        p.rect_filled(bar, 4.0, Color32::from_rgb(0x14, 0x12, 0x11));
                        let mut x = bar.left();
                        for (ci, _, made) in &prod.by {
                            let bw = bar.width() * (*made / prod.rate.max(1e-9)) as f32;
                            p.rect_filled(Rect::from_min_size(pos2(x, bar.top()), vec2(bw, bar.height())), 4.0, CHAR_COLOURS[ci % CHAR_COLOURS.len()]);
                            x += bw;
                        }
                        let mut lx = bar.left();
                        for (ci, name, made) in &prod.by {
                            p.circle_filled(pos2(lx + 4.5, r.top() + 158.0), 4.5, CHAR_COLOURS[ci % CHAR_COLOURS.len()]);
                            let g = p.layout_no_wrap(format!("{name} · {}/h", thousands(made.round() as u64)), font(12.0), MUTED);
                            let gw = g.size().x;
                            p.galley(pos2(lx + 14.0, r.top() + 158.0 - g.size().y / 2.0), g, MUTED);
                            lx += gw + 30.0;
                        }
                    }
                });
                ui.add_space(16.0);
            }
            ui.label(RichText::new("Planned output from each character's plans.").color(MUTED).font(font(12.0)));
        });
    }

    // ------------------------------------------------------------------ dialogs
    fn product_dialog(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        let Dialog::Product { search, change, focus } = &mut self.dialog else { return };
        let mut picked: Option<u32> = None;
        let mut close = false;
        let r = egui::Modal::new(egui::Id::unique("pi_product")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(if change.is_some() { "Change product" } else { "New PI plan" }).font(font_bold(16.0)));
            ui.label(RichText::new("What should this character make?").color(MUTED));
            ui.add_space(8.0);
            let te = ui.add(egui::TextEdit::singleline(search).hint_text("Search, e.g. Robotics, Coolant…").desired_width(f32::INFINITY));
            if *focus {
                te.request_focus();
                *focus = false;
            }
            ui.add_space(6.0);
            let q = search.to_lowercase();
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                let mut last_tier = 99;
                for id in sh.pi.products() {
                    let name = sh.pi.name(id);
                    if !q.is_empty() && !name.to_lowercase().contains(&q) {
                        continue;
                    }
                    let t = sh.pi.tier(id);
                    if t != last_tier {
                        last_tier = t;
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("P{t} · {}", tier_name(t))).font(font_bold(11.0)).color(GOLD_PALE));
                    }
                    if ui.selectable_label(false, name).clicked() {
                        picked = Some(id);
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if r.should_close() {
            close = true;
        }
        if let (Some(product), Some(Sel::Character(cid))) = (picked, self.sel) {
            let change = *change;
            let v = self.plans.entry(cid).or_default();
            match change.and_then(|id| v.iter_mut().find(|p| p.id == id)) {
                Some(p) => {
                    p.product = product;
                    p.name.clear();
                }
                None => {
                    let id = self.next_id;
                    self.next_id += 1;
                    let rate = sh.pi.recipe(product).map_or(1, |s| s.out_per_hour().round().max(1.0) as u32);
                    v.push(Plan { id, product, rate, name: String::new() });
                    self.plan = Some(id);
                }
            }
            self.view.fit = true;
            self.save_plans();
            close = true;
        }
        if close {
            self.dialog = Dialog::None;
        }
    }

    fn other_dialogs(&mut self, ctx: &egui::Context) {
        let Some(Sel::Character(cid)) = self.sel else {
            self.dialog = Dialog::None;
            return;
        };
        match &mut self.dialog {
            Dialog::Rename { id, name, focus } => {
                let (id, mut done, mut close) = (*id, false, false);
                let r = egui::Modal::new(egui::Id::unique("pi_rename")).show(ctx, |ui| {
                    ui.set_width(360.0);
                    ui.label(RichText::new("Rename plan").font(font_bold(16.0)));
                    ui.label(RichText::new("Leave empty to use the product's name.").color(MUTED));
                    ui.add_space(6.0);
                    let te = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                    if *focus {
                        te.request_focus();
                        *focus = false;
                    }
                    if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        done = true;
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            done = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
                if done {
                    let n = name.trim().to_string();
                    if let Some(p) = self.plans.get_mut(&cid).and_then(|v| v.iter_mut().find(|p| p.id == id)) {
                        p.name = n;
                    }
                    self.save_plans();
                    close = true;
                }
                if close || r.should_close() {
                    self.dialog = Dialog::None;
                }
            }
            Dialog::Delete { id } => {
                let (id, mut yes, mut close) = (*id, false, false);
                let r = egui::Modal::new(egui::Id::unique("pi_delete")).show(ctx, |ui| {
                    ui.set_width(340.0);
                    ui.label(RichText::new("Delete this plan?").font(font_bold(16.0)));
                    ui.label(RichText::new("This can't be undone.").color(MUTED));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Delete").color(MISSING_WARN)).clicked() {
                            yes = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
                if yes {
                    if let Some(v) = self.plans.get_mut(&cid) {
                        v.retain(|p| p.id != id);
                    }
                    if self.plan == Some(id) {
                        self.plan = self.char_plans(cid).first().map(|p| p.id);
                        self.view.fit = true;
                    }
                    self.save_plans();
                    close = true;
                }
                if close || r.should_close() {
                    self.dialog = Dialog::None;
                }
            }
            _ => {}
        }
    }
}

/// Whether the plan fits, and the sentence saying so.
fn verdict(w: &Worked, ic: u8, others: u32) -> (bool, String) {
    let cap = pi::planet_cap(ic);
    let need = w.planets.len() as u32 + others;
    let over = w.fits.iter().any(|f| !f.fits());
    if !over && need <= cap {
        (true, format!("Fits · {need} of {cap} planets with this plan"))
    } else if need > cap {
        (false, format!("Needs {need} planets ({others} in other plans), can run {cap}"))
    } else {
        (false, "A planet is over its command center".to_string())
    }
}

/// Splits a name at the last space that fits on the first line.
fn split_name(p: &egui::Painter, name: &str, f: egui::FontId, max_w: f32) -> (String, String) {
    let words: Vec<&str> = name.split(' ').collect();
    for i in (1..words.len()).rev() {
        let first = words[..i].join(" ");
        if p.layout_no_wrap(first.clone(), f.clone(), TEXT).size().x <= max_w {
            return (first, words[i..].join(" "));
        }
    }
    (name.to_string(), String::new())
}

fn initials(name: &str) -> String {
    name.split_whitespace().take(2).filter_map(|w| w.chars().next()).collect::<String>().to_uppercase()
}

// ----------------------------------------------------------------------------- small painted widgets
#[allow(clippy::too_many_arguments)]
fn chip(ui: &mut Ui, avatar: &str, colour: Color32, name: &str, sub: &str, warn: bool, on: bool, ring: bool) -> egui::Response {
    let sub_g = ui.painter().layout_no_wrap(sub.to_string(), font(11.5), MUTED);
    let name_g = ui.painter().layout_no_wrap(name.to_string(), font_bold(13.0), TEXT);
    let w = 56.0 + sub_g.size().x.max(name_g.size().x) + 16.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 50.0), Sense::click());
    let p = ui.painter();
    shape_fill(p, r, 6.0, 6.0, CHARCOAL);
    let stroke = if on {
        Stroke::new(2.0, GOLD)
    } else if resp.hovered() {
        Stroke::new(1.0, GOLD_PALE)
    } else {
        Stroke::new(1.0, Color32::from_rgb(0x4a, 0x44, 0x3e))
    };
    shape_stroke(p, r, 6.0, 6.0, stroke);
    let c = pos2(r.left() + 25.0, r.center().y);
    if ring {
        p.circle_stroke(c, 15.0, Stroke::new(1.5, colour));
        p.text(c, Align2::CENTER_CENTER, avatar, font_bold(13.0), colour);
    } else {
        p.circle_filled(c, 16.0, colour);
        p.text(c, Align2::CENTER_CENTER, avatar, font_bold(12.0), Color32::from_rgb(0x1b, 0x14, 0x08));
    }
    p.galley(pos2(r.left() + 50.0, r.top() + 8.0), name_g, TEXT);
    p.galley(pos2(r.left() + 50.0, r.top() + 27.0), sub_g, if warn { MISSING_WARN } else { MUTED });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn plan_card(ui: &mut Ui, title: &str, sub: &str, ok: bool, on: bool) -> egui::Response {
    let sub_g = ui.painter().layout_no_wrap(sub.to_string(), font(11.5), MUTED);
    let w = (sub_g.size().x + 44.0).max(180.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 48.0), Sense::click());
    let p = ui.painter();
    shape_fill(p, r, 6.0, 6.0, if on { CHARCOAL } else { SLOT });
    let stroke = if on {
        Stroke::new(1.5, GOLD_PALE)
    } else if resp.hovered() {
        Stroke::new(1.0, GOLD_PALE)
    } else {
        Stroke::new(1.0, BORDER)
    };
    shape_stroke(p, r, 6.0, 6.0, stroke);
    p.text(pos2(r.left() + 14.0, r.top() + 15.0), Align2::LEFT_CENTER, elide(p, title, font_bold(13.0), w - 28.0), font_bold(13.0), TEXT);
    p.circle_filled(pos2(r.left() + 17.5, r.top() + 33.0), 3.5, if ok { OK } else { MISSING_WARN });
    p.galley(pos2(r.left() + 27.0, r.top() + 33.0 - sub_g.size().y / 2.0), sub_g, MUTED);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text("Right-click to rename or delete")
}

fn add_card(ui: &mut Ui) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(170.0, 48.0), Sense::click());
    let p = ui.painter();
    let c = if resp.hovered() { GOLD } else { Color32::from_rgb(0x6b, 0x54, 0x20) };
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    p.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.5, c), 5.0, 4.0));
    p.text(r.center(), Align2::CENTER_CENTER, "+ Add plan", font_bold(13.0), GOLD_PALE);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn pill(ui: &mut Ui, label: &str, dot: Color32, on: bool) -> egui::Response {
    let g = ui.painter().layout_no_wrap(label.to_string(), font_bold(13.0), TEXT);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 40.0, 34.0), Sense::click());
    let p = ui.painter();
    shape_fill(p, r, 6.0, 6.0, CHARCOAL);
    shape_stroke(p, r, 6.0, 6.0, Stroke::new(1.0, if on || resp.hovered() { GOLD_PALE } else { Color32::from_rgb(0x4a, 0x44, 0x3e) }));
    p.circle_filled(pos2(r.left() + 16.0, r.center().y), 4.0, dot);
    p.galley(pos2(r.left() + 28.0, r.center().y - g.size().y / 2.0), g, TEXT);
    resp
}

fn stat(ui: &mut Ui, n: u64, label: &str) {
    ui.label(RichText::new(label).color(MUTED));
    ui.label(RichText::new(thousands(n)).font(font_bold(13.0)));
}

fn big_stat(ui: &mut Ui, value: &str, label: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(value).font(font_bold(30.0)));
        ui.label(RichText::new(label).color(MUTED));
    });
}

fn planet_box(ui: &mut Ui, sh: &Shared, p: &pi::PlanetPlan, f: &pi::Fit) {
    egui::Frame::new().fill(CHARCOAL).inner_margin(egui::Margin::symmetric(12, 10)).corner_radius(frame_radius(4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(&p.name).font(font_bold(13.5)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (t, c) = if !f.fits() {
                    ("Over", MISSING_WARN)
                } else if f.tight() {
                    ("Fits, tight", AMBER)
                } else {
                    ("Fits", OK)
                };
                ui.label(RichText::new(t).font(font_bold(12.0)).color(c));
            });
        });
        let any = p.types.is_empty() || p.types.len() >= sh.pi.planet_types.len();
        let what = if p.raws.is_empty() {
            if any { "Any planet type".to_string() } else { p.types.join(" or ") }
        } else {
            let raws: Vec<&str> = p.raws.iter().map(|r| sh.pi.name(*r)).collect();
            format!("{} · {}", raws.join(" + "), if p.types.is_empty() { "no shared planet type".to_string() } else { p.types.join(", ") })
        };
        ui.label(RichText::new(what).color(MUTED).font(font(11.5)));
        ui.label(RichText::new(p.summary()).color(MUTED).font(font(11.5)));
        ui.add_space(4.0);
        meter(ui, "CPU", f.used.cpu, f.with_links.cpu, f.cap.cpu, "");
        meter(ui, "Power", f.used.pg, f.with_links.pg, f.cap.pg, " MW");
    });
    ui.add_space(8.0);
}

fn meter(ui: &mut Ui, label: &str, used: u32, with_links: u32, cap: u32, unit: &str) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let p = ui.painter();
    p.text(row.left_center(), Align2::LEFT_CENTER, label, font(11.5), MUTED);
    p.text(row.right_center(), Align2::RIGHT_CENTER, format!("{} / {}{unit}", thousands(with_links as u64), thousands(cap as u64)), font(11.5), if with_links > cap { MISSING_WARN } else { MUTED });
    ui.add_space(2.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 3.0, Color32::from_rgb(0x14, 0x12, 0x11));
    let over = with_links > cap;
    let frac = |v: u32| (v as f32 / cap.max(1) as f32).min(1.0);
    let uw = r.width() * frac(used);
    let lw = (r.width() * frac(with_links) - uw).max(0.0);
    let main = if over { MISSING_WARN } else { GOLD };
    p.rect_filled(Rect::from_min_size(r.min, vec2(uw, r.height())), 3.0, main);
    // striped margin for links
    let lr = Rect::from_min_size(r.min + vec2(uw, 0.0), vec2(lw, r.height()));
    p.rect_filled(lr, 0.0, if over { MISSING_WARN.gamma_multiply(0.6) } else { Color32::from_rgb(0x3a, 0x2f, 0x1a) });
    let pp = ui.painter_at(lr);
    let mut x = lr.left() - r.height();
    while x < lr.right() {
        pp.line_segment([pos2(x, lr.bottom()), pos2(x + r.height(), lr.top())], Stroke::new(1.5, Color32::from_rgb(0x6b, 0x54, 0x20)));
        x += 6.0;
    }
    ui.add_space(5.0);
}

/// The sums behind the chain, and which figures are built-in.
fn how(ui: &mut Ui, pi: &PiData) {
    let small = |ui: &mut Ui, t: String| {
        ui.label(RichText::new(t).color(MUTED).font(font(12.0)));
    };
    small(ui, "Each step: facilities = the rate needed ÷ what one facility makes per hour, rounded up. Inputs needed = facilities × what one facility uses per hour.".into());
    let mut seen = std::collections::BTreeSet::new();
    for s in &pi.schematics {
        if seen.insert(s.factory) {
            let ins: Vec<String> = s.inputs.iter().map(|(_, q)| thousands(*q as u64)).collect();
            small(ui, format!("A {} facility, e.g. {}: {} in → {} out every {}.", s.factory.label(), s.name, ins.join(" + "), s.output_qty, duration(s.cycle as f64)));
        }
    }
    small(ui, "Raw materials show what's needed per hour; how much each extractor head pulls depends on the planet's resource spots, which EVE doesn't publish.".into());
    small(ui, "Planets: raw materials in pairs that share a planet type (one extraction planet each, with the basic facilities refining them), plus one factory planet for the advanced and high-tech steps.".into());
    let b = &pi.buildings;
    small(
        ui,
        format!(
            "CPU / power: extractor {}/{}, head {}/{}, basic {}/{}, advanced {}/{}, high-tech {}/{}, launchpad {}/{}, storage {}/{}.",
            b.ecu.cpu, b.ecu.pg, b.head.cpu, b.head.pg, b.basic.cpu, b.basic.pg, b.advanced.cpu, b.advanced.pg, b.high_tech.cpu, b.high_tech.pg, b.launchpad.cpu, b.launchpad.pg, b.storage.cpu, b.storage.pg
        ),
    );
    if !pi.builtin.is_empty() {
        small(ui, format!("Built-in values (not in EVE's game data): {}.", pi.builtin.join(", ")));
    }
}

fn no_data(ui: &mut Ui, sh: &mut Shared) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("Planetary Interaction needs updated game data").font(font_bold(16.0)).color(GOLD));
        ui.label(RichText::new("PI schematics and planet types are added to the game data from this version.").color(MUTED));
        ui.add_space(10.0);
        if shaped_button(ui, "Download game data", true, 32.0).clicked() {
            sh.requests.push(Request::BuildGameData);
        }
    });
}

impl Tool for PiTool {
    fn id(&self) -> &'static str {
        "pi"
    }

    fn name(&self) -> &'static str {
        "Planetary Interaction"
    }

    fn tagline(&self) -> &'static str {
        "PI chains for each character, checked against their skills"
    }

    fn icon(&self) -> Icon {
        Icon::Planet
    }

    fn ready(&self) -> bool {
        false
    }

    fn tick(&mut self, sh: &mut Shared) {
        self.icons.poll(&sh.ctx);
        // characters removed elsewhere: don't keep showing them
        if let Some(Sel::Character(id)) = self.sel
            && !sh.accounts.iter().any(|a| a.character_id == id)
        {
            self.select(None, sh);
        }
        if self.sel.is_none()
            && let Some(a) = sh.accounts.first()
        {
            let id = a.character_id;
            self.select(Some(Sel::Character(id)), sh);
        }
    }

    fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let id = match self.sel {
            Some(Sel::Character(id)) => Some(id),
            _ => None,
        };
        // the plan being shown, worked out once per frame
        let plan = id.and_then(|c| self.char_plans(c).iter().find(|p| Some(p.id) == self.plan).cloned());
        let w = plan.as_ref().map(|p| work(&sh.pi, p, self.skills.ccu, self.heads, self.margin()));
        if let (true, Some(c), Some(w)) = (self.drawer, id, w.as_ref()) {
            egui::Panel::right("pi_skill_check")
                .exact_size(370.0)
                .frame(egui::Frame::new().fill(Color32::from_rgb(0x1e, 0x1c, 0x1a)).inner_margin(egui::Margin::symmetric(18, 14)).stroke(Stroke::new(1.0, BORDER)))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.drawer(ui, sh, c, w));
                });
        }
        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(GROUND).inner_margin(egui::Margin { left: 16, right: 16, top: 6, bottom: 0 })).show(ui, |ui| {
            sh.update_banner(ui);
            self.header(ui, sh);
            if sh.pi.is_empty() {
                no_data(ui, sh);
                return;
            }
            if sh.accounts.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Log in a character to plan PI").font(font_bold(16.0)));
                    ui.label(RichText::new("Plans are made per character and checked against their skills.").color(MUTED));
                    ui.add_space(10.0);
                    if shaped_button(ui, "Log in with EVE", true, 32.0).clicked() {
                        sh.start_login();
                    }
                });
                return;
            }
            self.characters(ui, sh);
            match (self.sel, id) {
                (Some(Sel::Totals), _) => self.totals(ui, sh),
                (_, Some(c)) => {
                    self.plan_cards(ui, sh, c);
                    match w.as_ref() {
                        Some(w) if !w.chain.is_empty() => {
                            self.toolbar(ui, sh, c, w);
                            self.canvas(ui, &sh.pi, w);
                        }
                        _ => {
                            ui.add_space(60.0);
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new("No PI plans for this character yet").font(font_bold(16.0)));
                                ui.label(RichText::new("Add a plan to choose a product; it's checked against this character's skills as you build it.").color(MUTED));
                            });
                        }
                    }
                }
                _ => {}
            }
        });
    }

    fn menu(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let can_add = matches!(self.sel, Some(Sel::Character(_))) && !sh.pi.is_empty();
        if ui.add_enabled(can_add, egui::Button::new("New plan…")).clicked() {
            self.dialog = Dialog::Product { search: String::new(), change: None, focus: true };
            ui.close();
        }
        if ui.add_enabled(self.plan.is_some(), egui::Button::new("Skill check")).clicked() {
            self.drawer = !self.drawer;
            ui.close();
        }
    }

    fn summary(&self, sh: &Shared) -> Summary {
        let plans: usize = self.plans.values().map(Vec::len).sum();
        let chars = self.plans.values().filter(|v| !v.is_empty()).count();
        let _ = sh;
        Summary {
            dial: None,
            lines: vec![
                vec![(plans.to_string(), Tone::Bold), (if plans == 1 { " plan".into() } else { " plans".into() }, Tone::Muted)],
                vec![(chars.to_string(), Tone::Bold), (" characters running PI".into(), Tone::Muted)],
            ],
        }
    }

    fn modal_open(&self) -> bool {
        !matches!(self.dialog, Dialog::None)
    }

    fn store_settings(&self, s: &mut Settings) {
        s.set("pi_heads", self.heads);
        s.set("pi_link_margin", self.link_margin);
        if let Some(Sel::Character(id)) = self.sel {
            s.set("pi_character", id);
        }
    }

    fn settings_changed(&mut self) -> bool {
        std::mem::take(&mut self.settings_dirty)
    }

    fn save(&mut self) {
        self.save_plans();
    }

    fn apply_sync(&mut self, _r: &tetherworks_core::esi::SyncResult) -> Option<String> {
        None
    }

    fn dialogs(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        match self.dialog {
            Dialog::None => {}
            Dialog::Product { .. } => self.product_dialog(ctx, sh),
            _ => self.other_dialogs(ctx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_round_trip() {
        let mut plans: Plans = BTreeMap::new();
        plans.insert(90000001, vec![Plan { id: 1, product: 9848, rate: 3, name: String::new() }]);
        let json = serde_json::to_string(&plans).unwrap();
        let back: Plans = serde_json::from_str(&json).unwrap();
        assert_eq!(back, plans);
        // older or hand-written files without a name still load
        let back: Plans = serde_json::from_str(r#"{"90000001":[{"id":1,"product":9848,"rate":3}]}"#).unwrap();
        assert_eq!(back[&90000001][0].name, "");
    }

    #[test]
    fn verdict_counts_other_plans() {
        let w = Worked { chain: vec![], planets: vec![], fits: vec![] };
        assert!(verdict(&w, 2, 3).0, "0 + 3 planets, can run 3");
        assert!(!verdict(&w, 1, 3).0, "can run 2");
        assert_eq!(initials("Solus Alt"), "SA");
    }
}
