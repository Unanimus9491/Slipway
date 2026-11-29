//! Industry Planner: pick a blueprint (or a saved plan), then build out its worktree: click an input
//! to build it too, down to raw materials, set how many to make, and see everything to buy.

mod canvas;
pub mod plan;

use crate::canvas::{Action, View};
use crate::plan::{Owned, Ownership, Plan, Shopping};
use eframe::egui::{self, Align, Align2, Color32, CursorIcon, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};
use slipway_core::gamedata::Entry;
use slipway_core::icons::Icons;
use slipway_core::settings::Settings;
use slipway_core::shared::{Request, Shared};
use slipway_core::theme::*;
use slipway_core::tool::{Icon, Summary, Tone, Tool};
use slipway_core::widgets::*;
use std::path::PathBuf;

const PLANS_FILE: &str = "plans.json";
/// Most search results listed in the New plan dialog.
const MAX_RESULTS: usize = 200;

enum Screen {
    Selection,
    Tree,
}

/// The plan open in the worktree.
struct Open {
    plan: Plan,
    /// In the saved list (changes save automatically). A new plan isn't until "Save plan".
    saved: bool,
    /// The name is still the automatic "Product × qty", so it follows the quantity.
    auto_name: bool,
}

enum Dialog {
    None,
    NewPlan {
        search: String,
        focus: bool,
    },
    Rename {
        id: u64,
        name: String,
    },
    Delete {
        id: u64,
    },
    /// Leaving a new plan that was never saved; then go to the `Pending` destination.
    KeepDraft,
}

/// Where to go once an unsaved draft is dealt with.
#[derive(Clone, Copy)]
enum Go {
    Selection,
    /// Back to the tool that sent us here (`IndustryTool::back_to`).
    Back,
    Start(u32),
    Open(u64),
}

pub struct IndustryTool {
    dir: PathBuf,
    plans: Vec<Plan>,
    screen: Screen,
    open: Option<Open>,
    view: View,
    /// The stage whose pop-up is showing.
    selected: Option<String>,
    dialog: Dialog,
    icons: Icons,
    /// Worktree view type: slim cards in tight columns (true) or full cards (false). In settings.json.
    compact: bool,
    /// One stage per item, quantities added up across the plan. In settings.json.
    merge: bool,
    settings_dirty: bool,
    /// The tool that opened the current plan (e.g. "collection"): ‹ and mouse back return there.
    back_to: Option<&'static str>,
    /// Where to go after the Keep this plan? dialog.
    pending: Go,
    /// The saved plans changed since `Shared::plans` was last published.
    plans_dirty: std::cell::Cell<bool>,
    /// `Shared::rev` when `Shared::plans` was last published.
    published_rev: u64,
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// "today, 21:40", "yesterday", "3 days ago", "last week", or a date-ish fallback.
fn edited_ago(t: i64, now: i64) -> String {
    let days = (now - t).max(0) / 86_400;
    match days {
        0 => {
            let s = t.rem_euclid(86_400);
            format!("today, {:02}:{:02} EVE", s / 3600, s % 3600 / 60)
        }
        1 => "yesterday".into(),
        2..=6 => format!("{days} days ago"),
        7..=13 => "last week".into(),
        _ => format!("{} weeks ago", days / 7),
    }
}

impl IndustryTool {
    pub fn new(sh: &Shared) -> Self {
        let dir = sh.dir.clone();
        let plans: Vec<Plan> = std::fs::read_to_string(dir.join(PLANS_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let mut tool = Self {
            icons: Icons::new(dir.join("icons"), sh.ctx.clone()),
            dir,
            plans,
            screen: Screen::Selection,
            open: None,
            view: View::default(),
            selected: None,
            dialog: Dialog::None,
            compact: sh.settings.get::<String>("industry_view").is_some_and(|v| v == "compact"),
            merge: sh.settings.get("industry_merge").unwrap_or(false),
            settings_dirty: false,
            back_to: None,
            pending: Go::Selection,
            plans_dirty: std::cell::Cell::new(true),
            published_rev: 0,
        };
        if sh.test {
            if let Ok(v) = std::env::var("BPO_TEST_VIEW") {
                tool.compact = v == "compact";
            }
            if std::env::var_os("BPO_TEST_MERGE").is_some() {
                tool.merge = true;
            }
        }
        // Screenshot runs: BPO_TEST_PLAN=<index> opens a saved plan, BPO_TEST_NEWPLAN shows the dialog.
        if sh.test {
            if let Some(i) = std::env::var("BPO_TEST_PLAN").ok().and_then(|v| v.parse::<usize>().ok())
                && let Some(p) = tool.plans.get(i).cloned()
            {
                tool.open_plan(p, true);
            }
            if std::env::var_os("BPO_TEST_NEWPLAN").is_some() {
                tool.dialog = Dialog::NewPlan { search: std::env::var("BPO_TEST_SEARCH").unwrap_or_default(), focus: false };
            }
        }
        tool
    }

    fn save_plans(&self) {
        self.plans_dirty.set(true);
        if let Ok(json) = serde_json::to_vec_pretty(&self.plans) {
            let _ = slipway_core::gamedata::atomic_write(&self.dir.join(PLANS_FILE), &json);
        }
    }

    fn open_plan(&mut self, plan: Plan, saved: bool) {
        self.open = Some(Open { auto_name: false, plan, saved });
        self.screen = Screen::Tree;
        self.view = View::default();
        self.selected = None;
    }

    fn new_plan(&mut self, sh: &Shared, blueprint_id: u32) {
        let Some(r) = sh.recipes.for_blueprint(blueprint_id) else {
            return;
        };
        let qty = r.product_qty.max(1) as u64;
        let id = self.plans.iter().map(|p| p.id).max().unwrap_or(0).max(now_unix() as u64) + 1;
        let name = format!("{} × {}", sh.recipes.name(r.product_id), thousands(qty));
        let plan = Plan::new(id, r.product_id, name, qty, now_unix());
        self.open_plan(plan, false);
        if let Some(o) = &mut self.open {
            o.auto_name = true;
        }
    }

    /// Store the open plan's changes (saved plans only).
    fn changed(&mut self) {
        let Some(o) = &mut self.open else { return };
        o.plan.edited = now_unix();
        if o.saved {
            if let Some(p) = self.plans.iter_mut().find(|p| p.id == o.plan.id) {
                *p = o.plan.clone();
            }
            self.save_plans();
        }
    }

    fn save_open(&mut self) {
        let Some(o) = &mut self.open else { return };
        o.saved = true;
        o.plan.edited = now_unix();
        let plan = o.plan.clone();
        match self.plans.iter_mut().find(|p| p.id == plan.id) {
            Some(p) => *p = plan,
            None => self.plans.push(plan),
        }
        self.save_plans();
    }

    /// Leave the open plan for `to`, asking about an unsaved draft first.
    fn go(&mut self, to: Go, sh: &mut Shared) {
        let same = match (to, &self.open) {
            (Go::Open(id), Some(o)) => o.saved && o.plan.id == id,
            _ => false,
        };
        if same {
            self.screen = Screen::Tree;
            return;
        }
        if self.open.as_ref().is_some_and(|o| !o.saved) {
            self.pending = to;
            self.dialog = Dialog::KeepDraft;
            return;
        }
        self.arrive(to, sh);
    }

    /// Go to `to` now (any draft was saved or discarded).
    fn arrive(&mut self, to: Go, sh: &mut Shared) {
        self.screen = Screen::Selection;
        self.open = None;
        self.selected = None;
        match to {
            Go::Selection => self.back_to = None,
            Go::Back => {
                if let Some(id) = self.back_to.take() {
                    sh.requests.push(Request::OpenTool(id));
                }
            }
            Go::Start(bp) => self.new_plan(sh, bp),
            Go::Open(id) => {
                if let Some(p) = self.plans.iter().find(|p| p.id == id).cloned() {
                    self.open_plan(p, true);
                }
            }
        }
    }

    /// ‹ in the worktree (and mouse back): to the tool that sent us here, else plan selection.
    fn leave_tree(&mut self, sh: &mut Shared) {
        self.go(if self.back_to.is_some() { Go::Back } else { Go::Selection }, sh);
    }

    fn back_label(&self) -> &'static str {
        match self.back_to {
            Some("collection") => "‹ Blueprint Collection",
            Some(_) => "‹ Back",
            None => "‹ Plan selection",
        }
    }

    // ------------------------------------------------------------------ plan selection
    fn selection(&mut self, ui: &mut Ui, sh: &mut Shared) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if home_button(ui).on_hover_text("Back to the hub (Ctrl+H)").clicked() {
                sh.requests.push(Request::Home);
            }
            ui.label(RichText::new("›").font(font_bold(22.0)).color(MUTED));
            ui.label(RichText::new("Industry Planner").font(font_bold(26.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                let ready = !sh.recipes.is_empty();
                if ui.add_enabled_ui(ready, |ui| shaped_button(ui, "+ New plan", true, 32.0)).inner.clicked() {
                    self.dialog = Dialog::NewPlan { search: String::new(), focus: true };
                }
            });
        });
        ui.add_space(10.0);
        if sh.recipes.is_empty() {
            needs_game_data(ui, sh);
            ui.add_space(12.0);
        }
        ui.label(RichText::new("SAVED PLANS").font(font_bold(11.0)).color(MUTED));
        ui.add_space(6.0);
        if self.plans.is_empty() {
            ui.add_space(20.0);
            ui.label(RichText::new("No plans yet. Use + New plan to pick a blueprint and build out its chain.").color(MUTED));
            return;
        }
        let mut plans = self.plans.clone();
        plans.sort_by_key(|p| std::cmp::Reverse(p.edited));
        let now = now_unix();
        let mut open = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let avail = ui.available_width() - 8.0;
            let gap = 12.0;
            let w = (avail - gap) / 2.0;
            let h = 84.0;
            let rows = plans.len().div_ceil(2);
            let (area, _) = ui.allocate_exact_size(vec2(avail, rows as f32 * (h + gap)), Sense::hover());
            for (i, p) in plans.iter().enumerate() {
                let r = Rect::from_min_size(area.min + vec2((i % 2) as f32 * (w + gap), (i / 2) as f32 * (h + gap)), vec2(w, h));
                let resp = ui.interact(r, ui.scope_id().with(("plan", p.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                // the two links on the right
                let painter = ui.painter();
                let del_g = painter.layout_no_wrap("Delete".into(), font(12.0), MUTED);
                let ren_g = painter.layout_no_wrap("Rename".into(), font(12.0), MUTED);
                let del_r = Rect::from_min_size(pos2(r.right() - 16.0 - del_g.size().x, r.center().y - 8.0), vec2(del_g.size().x, 16.0));
                let ren_r = Rect::from_min_size(pos2(del_r.left() - 12.0 - ren_g.size().x, del_r.top()), vec2(ren_g.size().x, 16.0));
                let del = ui.interact(del_r, ui.scope_id().with(("del", p.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let ren = ui.interact(ren_r, ui.scope_id().with(("ren", p.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let painter = ui.painter();
                let border = if resp.hovered() && !del.hovered() && !ren.hovered() { GOLD_PALE } else { BORDER };
                shape(painter, r, 10.0, CUT, CHARCOAL, Stroke::new(1.2, border));
                let ir = Rect::from_min_size(pos2(r.left() + 16.0, r.center().y - 22.0), Vec2::splat(44.0));
                plan_icon(painter, ir, p.product_id, sh, &mut self.icons);
                let tx = ir.right() + 14.0;
                let tw = ren_r.left() - 12.0 - tx;
                painter.text(pos2(tx, r.top() + 22.0), Align2::LEFT_CENTER, elide(painter, &p.name, font_bold(14.0), tw), font_bold(14.0), TEXT);
                let what = format!("{} · Make {}", sh.recipes.name(p.product_id), thousands(p.qty));
                painter.text(pos2(tx, r.top() + 41.0), Align2::LEFT_CENTER, elide(painter, &what, font_bold(12.0), tw), font_bold(12.0), GOLD_PALE);
                let stages = p.built_stages();
                let meta = format!("Edited {} · {} stage{} built", edited_ago(p.edited, now), stages + 1, if stages == 0 { "" } else { "s" });
                painter.text(pos2(tx, r.top() + 60.0), Align2::LEFT_CENTER, elide(painter, &meta, font(12.0), tw), font(12.0), MUTED);
                let c = |hov: bool| if hov { TEXT } else { MUTED };
                painter.text(ren_r.left_center(), Align2::LEFT_CENTER, "Rename", font(12.0), c(ren.hovered()));
                painter.text(del_r.left_center(), Align2::LEFT_CENTER, "Delete", font(12.0), c(del.hovered()));
                if ren.clicked() {
                    self.dialog = Dialog::Rename { id: p.id, name: p.name.clone() };
                } else if del.clicked() {
                    self.dialog = Dialog::Delete { id: p.id };
                } else if resp.clicked() {
                    open = Some(p.clone());
                }
            }
        });
        if let Some(p) = open {
            self.open_plan(p, true);
        }
    }

    // ------------------------------------------------------------------ worktree
    fn worktree(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let Some(o) = &self.open else { return };
        let graph = {
            let own = Ownership { originals: &sh.collection.originals, copies: &sh.copies };
            plan::graph(&o.plan, &sh.recipes, &own, self.merge)
        };
        let Some(graph) = graph else {
            ui.add_space(40.0);
            ui.label(RichText::new("This plan's product can't be built with the current game data.").color(MUTED));
            if shaped_button(ui, self.back_label(), false, 30.0).clicked() {
                self.leave_tree(sh);
            }
            return;
        };
        let shopping = plan::shopping(&graph);
        let root = &graph.nodes[0].node;

        egui::Panel::right("shopping")
            .exact_size(290.0)
            .frame(egui::Frame::new().fill(CHARCOAL).inner_margin(egui::Margin::symmetric(14, 10)).stroke(Stroke::new(1.0, BORDER)))
            .show(ui, |ui| {
                // A solid scroll bar takes its own strip, so it never covers the quantities.
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                egui::ScrollArea::vertical().show(ui, |ui| shopping_list(ui, &shopping, root, sh, &mut self.icons));
            });

        let mut changed = false;
        let mut back = false;
        let mut save = false;
        // Fit after the tree is rebuilt next frame, so the new shape is what gets fitted.
        let mut refit = false;
        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(GROUND).inner_margin(egui::Margin { left: 16, right: 8, top: 6, bottom: 0 })).show(
            ui,
            |ui| {
                sh.update_banner(ui);
                let back_label = self.back_label();
                let o = self.open.as_mut().expect("open plan");
                ui.horizontal(|ui| {
                    if shaped_button(ui, back_label, false, 30.0).clicked() {
                        back = true;
                    }
                    ui.add_space(6.0);
                    let name = ui.add(
                        egui::TextEdit::singleline(&mut o.plan.name).font(font_bold(20.0)).frame(egui::Frame::NONE).desired_width(320.0).hint_text("Plan name"),
                    );
                    if name.changed() {
                        o.auto_name = false;
                        changed = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if o.saved {
                            ui.label(RichText::new("Saved automatically").color(MUTED).font(font(12.0)));
                        } else if shaped_button(ui, "Save plan", true, 30.0).clicked() {
                            save = true;
                        }
                        if shaped_button(ui, "Collapse all", false, 30.0).clicked() {
                            o.plan.collapse_all();
                            refit = true;
                            self.selected = None;
                            changed = true;
                        }
                        if shaped_button(ui, "Expand all", false, 30.0).clicked() {
                            o.plan.expand_all(&sh.recipes);
                            refit = true;
                            changed = true;
                        }
                        let mut qty = o.plan.qty;
                        let r = ui.add(egui::DragValue::new(&mut qty).range(1..=1_000_000_000u64).speed(1.0).custom_formatter(|v, _| thousands(v as u64)));
                        if r.changed() && qty != o.plan.qty {
                            o.plan.qty = qty.max(1);
                            if o.auto_name {
                                o.plan.name = format!("{} × {}", sh.recipes.name(o.plan.product_id), thousands(o.plan.qty));
                            }
                            changed = true;
                        }
                        ui.label(RichText::new("Quantity to make").color(MUTED).font(font(12.0)));
                    });
                });
                // view type and merging, on their own row so long plan names keep their room
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("View").color(MUTED).font(font(12.0)));
                    for (label, compact, tip) in
                        [("Detailed", false, "Full cards with every figure"), ("Compact", true, "Slim cards in tight columns: fits big chains on screen")]
                    {
                        if shaped_button(ui, label, self.compact == compact, 26.0).on_hover_text(tip).clicked() && self.compact != compact {
                            self.compact = compact;
                            self.settings_dirty = true;
                            refit = true;
                        }
                    }
                    ui.add_space(10.0);
                    if shaped_button(ui, "Merge duplicates", self.merge, 26.0)
                        .on_hover_text("Show each item once, with the amounts needed across the whole plan added up")
                        .clicked()
                    {
                        self.merge = !self.merge;
                        self.settings_dirty = true;
                        self.selected = None;
                        refit = true;
                    }
                });
                ui.add_space(4.0);
                let (action, selected_rect) = canvas::show(ui, &graph, self.compact, &sh.recipes, &mut self.icons, &mut self.view, self.selected.as_deref());
                match action {
                    Some(Action::Expand(path)) => {
                        // merged inputs stand for the item everywhere it's bought
                        match path.strip_prefix('#').and_then(|t| t.parse::<u32>().ok()) {
                            Some(item) => {
                                let own = Ownership { originals: &sh.collection.originals, copies: &sh.copies };
                                o.plan.expand_item(item, &sh.recipes, &own)
                            }
                            None => o.plan.expand(&path),
                        }
                        changed = true;
                    }
                    Some(Action::Select(path)) => self.selected = Some(path),
                    Some(Action::Deselect) => self.selected = None,
                    None => {}
                }
                // hint along the bottom
                let r = ui.available_rect_before_wrap();
                ui.painter().text(
                    pos2(r.left() + 4.0, r.bottom() - 12.0),
                    Align2::LEFT_CENTER,
                    "Drag to pan · scroll to zoom · click a gold-edged input to build it · click a stage for ME/TE and \"As Input\"",
                    font(11.5),
                    MUTED,
                );
                let fit_r = Rect::from_min_size(pos2(r.right() - 52.0, r.bottom() - 36.0), vec2(44.0, 28.0));
                if ui.put(fit_r, egui::Button::new("Fit")).on_hover_text("Fit the whole tree in view").clicked() {
                    self.view.fit = true;
                }
                if let Some(path) = self.selected.clone()
                    && let Some(nr) = selected_rect
                {
                    changed |= self.stage_popup(ui, sh, &graph, &path, nr);
                }
            },
        );
        if refit {
            self.view.fit = true;
        }
        if save {
            self.save_open();
        }
        if changed {
            self.changed();
        }
        if back {
            self.leave_tree(sh);
        }
    }

    /// The pop-up beside a clicked stage: its figures, ME/TE, and "As Input". Returns true if the plan changed.
    fn stage_popup(&mut self, ui: &mut Ui, sh: &Shared, graph: &plan::Graph, path: &str, at: Rect) -> bool {
        let Some(node) = graph.nodes.iter().map(|g| &g.node).find(|n| n.path == path) else {
            self.selected = None;
            return false;
        };
        let is_root = node.path == graph.nodes[0].node.path;
        let name = sh.recipes.name(node.product).to_string();
        let reaction = node.recipe.activity == slipway_core::recipes::Activity::Reaction;
        let screen = ui.ctx().content_rect();
        let mut pos = pos2(at.right() + 10.0, at.top());
        if pos.x + 270.0 > screen.right() {
            pos.x = at.left() - 280.0;
        }
        let mut changed = false;
        let mut close = false;
        let o = self.open.as_mut().expect("open plan");
        egui::Area::new(egui::Id::unique("stage_popup")).order(egui::Order::Foreground).fixed_pos(pos).constrain(true).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).inner_margin(12).show(ui, |ui| {
                ui.set_width(250.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&name).font(font_bold(14.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("×").on_hover_text("Close").clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(4.0);
                egui::Grid::new("stage_figures").num_columns(2).spacing([10.0, 3.0]).min_col_width(110.0).show(ui, |ui| {
                    let mut row = |k: &str, v: String, c: Color32| {
                        ui.label(RichText::new(k).color(MUTED).font(font(12.0)));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(v).color(c).font(font_bold(12.0))));
                        ui.end_row();
                    };
                    row(if is_root { "Making" } else { "Needed" }, thousands(node.need), GOLD_PALE);
                    let per = node.recipe.product_qty.max(1);
                    row("Runs", if per > 1 { format!("{} × {}", thousands(node.runs), thousands(per as u64)) } else { thousands(node.runs) }, TEXT);
                    if node.made > node.need {
                        row("Left over", thousands(node.made - node.need), MUTED);
                    }
                    row("Job time", duration(node.time), TEXT);
                    let (badge, color) = owned_badge(node.owned);
                    row("Blueprint", badge, color);
                });
                ui.add_space(8.0);
                if reaction {
                    ui.label(RichText::new("Formula: reactions have no ME or TE.").color(MUTED).font(font(12.0)));
                } else {
                    for (label, te, val, max, step) in [("Material efficiency", false, node.me, 10, 1), ("Time efficiency", true, node.te, 20, 2)] {
                        ui.horizontal(|ui| {
                            // fixed label width so both steppers line up
                            ui.allocate_ui_with_layout(vec2(132.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_min_width(132.0);
                                ui.label(label);
                            });
                            if let Some(v) = stepper(ui, val as i32, 0, max, step, true) {
                                if te { &mut o.plan.te } else { &mut o.plan.me }.insert(node.product, v as u8);
                                changed = true;
                            }
                        });
                    }
                    let from = match node.owned {
                        Owned::Original { me, te } => format!("Your BPO is ME {me} / TE {te}."),
                        Owned::Copy { me, te, .. } => format!("Your best BPC is ME {me} / TE {te}."),
                        Owned::None => "You don't own this blueprint, so it starts at ME 0 / TE 0.".into(),
                    };
                    ui.label(RichText::new(format!("{from} Changes apply to {name} everywhere in this plan.")).color(MUTED).font(font(11.5)));
                    let overridden = o.plan.me.contains_key(&node.product) || o.plan.te.contains_key(&node.product);
                    if overridden && ui.small_button("Use my blueprint's ME/TE").clicked() {
                        o.plan.me.remove(&node.product);
                        o.plan.te.remove(&node.product);
                        changed = true;
                    }
                }
                ui.add_space(8.0);
                if is_root {
                    ui.label(RichText::new("This is the plan's final product. Set how many to make at the top.").color(MUTED).font(font(11.5)));
                } else {
                    ui.scope(|ui| {
                        ui.set_width(250.0);
                        if shaped_button(ui, "As Input", true, 30.0).clicked() {
                            if graph.merged {
                                o.plan.set_item_as_input(node.product);
                            } else {
                                o.plan.set_as_input(&node.path);
                            }
                            changed = true;
                            close = true;
                        }
                    });
                    let what = if graph.merged {
                        format!("Buy {name} instead of building it, everywhere in this plan.")
                    } else {
                        format!("Collapse this branch: buy {name} instead of building it.")
                    };
                    ui.label(RichText::new(what).color(MUTED).font(font(11.5)));
                }
            });
        });
        if close {
            self.selected = None;
        }
        changed
    }

    // ------------------------------------------------------------------ dialogs
    fn draw_dialogs(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        let mut close = false;
        match &mut self.dialog {
            Dialog::None => {}
            Dialog::NewPlan { search, focus } => {
                let mut picked = None;
                let mut to_collection = false;
                let r = egui::Modal::new(egui::Id::unique("new_plan")).show(ctx, |ui| {
                    ui.set_width(640.0);
                    ui.label(RichText::new("New plan").font(font_bold(17.0)));
                    ui.label(
                        RichText::new("Pick the blueprint to plan. Your favourites are listed first; type to search every blueprint, owned or not.")
                            .color(MUTED)
                            .font(font(12.0)),
                    );
                    ui.add_space(8.0);
                    let edit = ui.add(
                        egui::TextEdit::singleline(search).hint_text("Search blueprints or products…").desired_width(f32::INFINITY).margin(vec2(8.0, 6.0)),
                    );
                    if *focus {
                        edit.request_focus();
                        *focus = false;
                    }
                    ui.add_space(8.0);
                    let q = search.trim().to_lowercase();
                    let favs = &sh.collection.favourites;
                    let rows: Vec<&Entry> = sh
                        .entries
                        .iter()
                        .filter(|e| sh.recipes.for_blueprint(e.id).is_some())
                        .filter(|e| {
                            if q.is_empty() { favs.contains(&e.id) } else { e.name.to_lowercase().contains(&q) || e.product_name.to_lowercase().contains(&q) }
                        })
                        .take(MAX_RESULTS)
                        .collect();
                    ui.label(RichText::new(if q.is_empty() { "★ FAVOURITES" } else { "SEARCH RESULTS" }).font(font_bold(11.0)).color(MUTED));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(340.0).min_scrolled_height(340.0).auto_shrink([false, false]).show(ui, |ui| {
                        if rows.is_empty() {
                            ui.add_space(20.0);
                            let msg = if q.is_empty() {
                                "No favourites yet. Star blueprints in Blueprint Collection to see them here.".to_string()
                            } else {
                                format!("No blueprints match “{}”.", search.trim())
                            };
                            ui.label(RichText::new(msg).color(MUTED));
                        }
                        let own = Ownership { originals: &sh.collection.originals, copies: &sh.copies };
                        for e in rows {
                            if blueprint_row(ui, e, own.of(e.id), favs.contains(&e.id), &mut self.icons).clicked() {
                                picked = Some(e.id);
                            }
                        }
                    });
                    ui.add_space(10.0);
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        let link = ui
                            .add(
                                egui::Label::new(RichText::new("★ Manage favourites in Blueprint Collection ›").color(GOLD).font(font_bold(12.5)))
                                    .sense(Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if link.clicked() {
                            to_collection = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            cancel = shaped_button(ui, "Cancel", false, 28.0).clicked();
                        });
                    });
                    cancel
                });
                if let Some(bp) = picked {
                    self.dialog = Dialog::None;
                    self.new_plan(sh, bp);
                    return;
                }
                if to_collection {
                    sh.requests.push(Request::OpenTool("collection"));
                    close = true;
                }
                close |= r.inner || r.should_close();
            }
            Dialog::Rename { id, name } => {
                let id = *id;
                let mut done = None;
                let r = egui::Modal::new(egui::Id::unique("rename_plan")).show(ctx, |ui| {
                    ui.set_width(380.0);
                    ui.label(RichText::new("Rename plan").font(font_bold(16.0)));
                    ui.add_space(6.0);
                    let edit = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                    edit.request_focus();
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if shaped_button(ui, "Save", true, 28.0).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            done = Some(true);
                        }
                        if shaped_button(ui, "Cancel", false, 28.0).clicked() {
                            done = Some(false);
                        }
                    });
                });
                if let Some(ok) = done {
                    if ok && !name.trim().is_empty() {
                        let n = name.trim().to_string();
                        if let Some(p) = self.plans.iter_mut().find(|p| p.id == id) {
                            p.name = n;
                        }
                        self.save_plans();
                    }
                    close = true;
                }
                close |= r.should_close();
            }
            Dialog::Delete { id } => {
                let id = *id;
                let name = self.plans.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
                let mut answer = None;
                let r = egui::Modal::new(egui::Id::unique("delete_plan")).show(ctx, |ui| {
                    ui.set_width(380.0);
                    ui.label(RichText::new("Delete plan?").font(font_bold(16.0)));
                    ui.add_space(6.0);
                    ui.label(format!("“{name}” will be deleted. This can't be undone."));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if shaped_button(ui, "Delete", true, 28.0).clicked() {
                            answer = Some(true);
                        }
                        if shaped_button(ui, "Cancel", false, 28.0).clicked() {
                            answer = Some(false);
                        }
                    });
                });
                if let Some(yes) = answer {
                    if yes {
                        self.plans.retain(|p| p.id != id);
                        self.save_plans();
                    }
                    close = true;
                }
                close |= r.should_close();
            }
            Dialog::KeepDraft => {
                let mut answer = None;
                let r = egui::Modal::new(egui::Id::unique("keep_draft")).show(ctx, |ui| {
                    ui.set_width(400.0);
                    ui.label(RichText::new("Keep this plan?").font(font_bold(16.0)));
                    ui.add_space(6.0);
                    ui.label("This plan hasn't been saved yet.");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if shaped_button(ui, "Save plan", true, 28.0).clicked() {
                            answer = Some(1);
                        }
                        if shaped_button(ui, "Discard", false, 28.0).clicked() {
                            answer = Some(2);
                        }
                        if shaped_button(ui, "Keep editing", false, 28.0).clicked() {
                            answer = Some(3);
                        }
                    });
                });
                match answer {
                    Some(n @ (1 | 2)) => {
                        if n == 1 {
                            self.save_open();
                        } else {
                            self.open = None;
                        }
                        self.dialog = Dialog::None;
                        let to = std::mem::replace(&mut self.pending, Go::Selection);
                        self.arrive(to, sh);
                        return;
                    }
                    Some(_) => close = true,
                    None => close |= r.should_close(),
                }
            }
        }
        if close {
            self.dialog = Dialog::None;
        }
    }
}

fn needs_game_data(ui: &mut Ui, sh: &mut Shared) {
    egui::Frame::new()
        .fill(CHARCOAL)
        .stroke(Stroke::new(1.0, pale_gold_a(140)))
        .corner_radius(frame_radius(8))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("The Industry Planner needs updated game data").font(font_bold(14.0)).color(GOLD));
                    ui.label(
                        RichText::new("Recipes (what every blueprint uses and makes) are added to the game data from this version. It's a one-off download of about 100 MB.")
                            .color(MUTED)
                            .font(font(12.0)),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if shaped_button(ui, "Download game data", true, 30.0).clicked() {
                        sh.requests.push(Request::BuildGameData);
                    }
                });
            });
        });
}

fn plan_icon(p: &egui::Painter, r: Rect, product: u32, sh: &Shared, icons: &mut Icons) {
    if let Some(t) = icons.item(product) {
        p.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    } else {
        shape_fill(p, r, 6.0, 6.0, SLOT_LIT);
        let name = sh.recipes.name(product);
        let initials: String = name.split_whitespace().take(2).filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).collect();
        p.text(r.center(), Align2::CENTER_CENTER, initials.to_uppercase(), font_bold(13.0), GOLD_PALE);
    }
}

fn owned_badge(owned: Owned) -> (String, Color32) {
    match owned {
        Owned::Original { .. } => ("BPO".into(), GOLD),
        Owned::Copy { runs, .. } => (format!("BPC · {} runs", thousands(runs as u64)), GOLD_PALE),
        Owned::None => ("Not owned".into(), MUTED),
    }
}

fn blueprint_row(ui: &mut Ui, e: &Entry, owned: Owned, fav: bool, icons: &mut Icons) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 0.0, Color32::from_rgb(0x26, 0x23, 0x21));
    }
    p.line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, Color32::from_white_alpha(12)));
    let ir = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 17.0), Vec2::splat(34.0));
    if let Some(t) = icons.get(e) {
        p.image(t.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    } else {
        shape_fill(p, ir, 5.0, 5.0, SLOT_LIT);
        let initials: String = e.product_name.split_whitespace().take(2).filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).collect();
        p.text(ir.center(), Align2::CENTER_CENTER, initials.to_uppercase(), font_bold(11.0), GOLD_PALE);
    }
    let star = if fav { "★" } else { "☆" };
    p.text(pos2(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, star, font(15.0), if fav { GOLD } else { MUTED });
    let (badge, color) = owned_badge(owned);
    let g = p.layout_no_wrap(badge, font_bold(10.5), color);
    let br = Rect::from_min_size(pos2(r.right() - 36.0 - g.size().x - 14.0, r.center().y - 10.0), g.size() + vec2(14.0, 8.0));
    p.rect_stroke(br, 0.0, Stroke::new(1.0, color.gamma_multiply(0.6)), egui::StrokeKind::Inside);
    p.galley(br.min + vec2(7.0, 4.0), g, color);
    let tx = ir.right() + 12.0;
    let tw = br.left() - 12.0 - tx;
    p.text(pos2(tx, r.top() + 16.0), Align2::LEFT_CENTER, elide(p, &e.name, font_bold(13.5), tw), font_bold(13.5), TEXT);
    p.text(pos2(tx, r.top() + 33.0), Align2::LEFT_CENTER, elide(p, &format!("{} · {}", e.group, e.tech), font(11.5), tw), font(11.5), MUTED);
    resp
}

fn shopping_list(ui: &mut Ui, s: &Shopping, root: &plan::Node, sh: &Shared, icons: &mut Icons) {
    ui.label(RichText::new("Shopping list").font(font_bold(15.0)));
    ui.label(
        RichText::new(format!("Everything to buy for {} × {}, added up across the tree.", thousands(root.need), sh.recipes.name(root.product)))
            .color(MUTED)
            .font(font(12.0)),
    );
    ui.add_space(8.0);
    for &(id, qty, buildable) in &s.items {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let p = ui.painter();
        p.line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, Color32::from_white_alpha(12)));
        let ir = Rect::from_min_size(pos2(r.left(), r.center().y - 11.0), Vec2::splat(22.0));
        if let Some(t) = icons.item(id) {
            p.image(t.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            shape_fill(p, ir, 4.0, 4.0, SLOT_LIT);
        }
        let qg = p.layout_no_wrap(thousands(qty), font_bold(12.5), TEXT);
        let qx = r.right() - qg.size().x;
        let mut tx = ir.right() + 9.0;
        let room = qx - 10.0 - tx - if buildable { 40.0 } else { 0.0 };
        let name = elide(p, sh.recipes.name(id), font(12.5), room);
        tx = p.text(pos2(tx, r.center().y), Align2::LEFT_CENTER, name, font(12.5), TEXT).right();
        if buildable {
            let bg = p.layout_no_wrap("BUY".into(), font_bold(9.5), GOLD_PALE);
            let br = Rect::from_min_size(pos2(tx + 6.0, r.center().y - 7.0), bg.size() + vec2(8.0, 4.0));
            let pts = [br.left_top(), br.right_top(), br.right_bottom(), br.left_bottom(), br.left_top()];
            p.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.0, pale_gold_a(130)), 3.0, 2.0));
            p.galley(br.min + vec2(4.0, 2.0), bg, GOLD_PALE);
        }
        p.galley(pos2(qx, r.center().y - qg.size().y / 2.0), qg, TEXT);
    }
    ui.add_space(12.0);
    egui::Grid::new("plan_totals").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
        ui.label(RichText::new("Jobs in this plan").color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(s.jobs.to_string()).strong()));
        ui.end_row();
        ui.label(RichText::new("Total job time").color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(duration(s.time)).strong()));
        ui.end_row();
    });
    ui.add_space(12.0);
    ui.label(
        RichText::new(
            "BUY = could be built, but bought as an input.\nGold-edged tiles can be built: click to add them to the tree.\nBPO / BPC on a tile = you own a blueprint for it.\nJob times use blueprint TE only (no skills or structures); materials use no structure or rig bonuses.",
        )
        .color(MUTED)
        .font(font(11.5)),
    );
}

impl Tool for IndustryTool {
    fn id(&self) -> &'static str {
        "industry"
    }

    fn name(&self) -> &'static str {
        "Industry Planner"
    }

    fn tagline(&self) -> &'static str {
        "Full build chains for anything you can make"
    }

    fn icon(&self) -> Icon {
        Icon::Industry
    }

    fn tick(&mut self, sh: &mut Shared) {
        self.icons.poll(&sh.ctx);
        // Tell the other tools which saved plans use each blueprint.
        if self.plans_dirty.get() || self.published_rev != sh.rev {
            let own = Ownership { originals: &sh.collection.originals, copies: &sh.copies };
            let view = plan::plans_view(&self.plans, &sh.recipes, &own);
            if *sh.plans != view {
                sh.plans = std::sync::Arc::new(view);
            }
            self.plans_dirty.set(false);
            self.published_rev = sh.rev;
        }
    }

    fn receive(&mut self, r: Request, from: Option<&'static str>, sh: &mut Shared) {
        let to = match r {
            Request::StartPlan(bp) => Go::Start(bp),
            Request::OpenPlan(id) => Go::Open(id),
            _ => return,
        };
        if matches!(self.dialog, Dialog::NewPlan { .. } | Dialog::Rename { .. } | Dialog::Delete { .. }) {
            self.dialog = Dialog::None;
        }
        if matches!(self.dialog, Dialog::KeepDraft) {
            return; // already asking about a draft
        }
        self.go(to, sh);
        self.back_to = from.filter(|f| *f != "industry");
    }

    fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if matches!(self.dialog, Dialog::None) {
            let (esc, mouse_back) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.pointer.button_pressed(egui::PointerButton::Extra1)));
            match self.screen {
                Screen::Tree if esc && self.selected.is_some() => self.selected = None,
                Screen::Tree if mouse_back => self.leave_tree(sh),
                Screen::Selection if mouse_back => sh.requests.push(Request::Home),
                _ => {}
            }
        }
        match self.screen {
            Screen::Selection => {
                egui::CentralPanel::default_margins()
                    .frame(egui::Frame::new().fill(GROUND).inner_margin(egui::Margin { left: 16, right: 16, top: 6, bottom: 0 }))
                    .show(ui, |ui| {
                        sh.update_banner(ui);
                        self.selection(ui, sh);
                    });
            }
            Screen::Tree => self.worktree(ui, sh),
        }
    }

    fn menu(&mut self, ui: &mut Ui, sh: &mut Shared) {
        if ui.add_enabled(!sh.recipes.is_empty(), egui::Button::new("New plan…")).clicked() {
            self.dialog = Dialog::NewPlan { search: String::new(), focus: true };
            ui.close();
        }
        if ui.add_enabled(matches!(self.screen, Screen::Tree), egui::Button::new("Plan selection")).clicked() {
            self.go(Go::Selection, sh);
            ui.close();
        }
    }

    fn summary(&self, sh: &Shared) -> Summary {
        if sh.recipes.is_empty() {
            return Summary {
                dial: None,
                lines: vec![vec![("Needs a game data update".into(), Tone::Gold)], vec![("Open it to download recipes.".into(), Tone::Muted)]],
            };
        }
        if self.plans.is_empty() {
            return Summary {
                dial: None,
                lines: vec![vec![("No plans yet".into(), Tone::Bold)], vec![("Pick a blueprint to start one.".into(), Tone::Muted)]],
            };
        }
        let n = self.plans.len();
        let mut lines = vec![vec![(n.to_string(), Tone::Bold), (format!(" saved plan{}", if n == 1 { "" } else { "s" }), Tone::Muted)]];
        if let Some(last) = self.plans.iter().max_by_key(|p| p.edited) {
            lines.push(vec![("Last: ".into(), Tone::Muted), (last.name.clone(), Tone::Pale)]);
        }
        Summary { dial: None, lines }
    }

    fn modal_open(&self) -> bool {
        !matches!(self.dialog, Dialog::None)
    }

    fn store_settings(&self, s: &mut Settings) {
        s.set("industry_view", if self.compact { "compact" } else { "detailed" });
        s.set("industry_merge", self.merge);
    }

    fn settings_changed(&mut self) -> bool {
        std::mem::take(&mut self.settings_dirty)
    }

    fn save(&mut self) {
        self.save_plans();
    }

    fn dialogs(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        self.draw_dialogs(ctx, sh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_wording() {
        let now = 1_795_900_000;
        assert!(edited_ago(now - 60, now).starts_with("today, "));
        assert_eq!(edited_ago(now - 86_400 - 5, now), "yesterday");
        assert_eq!(edited_ago(now - 3 * 86_400, now), "3 days ago");
        assert_eq!(edited_ago(now - 9 * 86_400, now), "last week");
        assert_eq!(edited_ago(now - 30 * 86_400, now), "4 weeks ago");
    }
}
