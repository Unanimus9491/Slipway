//! The worktree canvas: lays the tree out right to left (final product on the right, inputs flowing
//! in from the left, like EVE's industry window), and draws it with pan and zoom.

use crate::plan::{BpKind, Graph, Input, Node, Owned};
use eframe::egui::{self, Align2, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use tetherworks_core::icons::Icons;
use tetherworks_core::motifs::{MOTIF_R, Motif, paint_motif_at, paint_sweep};
use tetherworks_core::recipes::{Activity, Recipes};
use tetherworks_core::theme::*;
use tetherworks_core::widgets::*;
use std::collections::HashMap;

// World units (pixels at zoom 1).
const COL_W: f32 = 330.0;
pub const NODE_W: f32 = 236.0;
pub const NODE_H: f32 = 176.0;
/// Space after a column, before the column it feeds (column layout).
const COL_GAP: f32 = 70.0;

const ME_BLUE: Color32 = Color32::from_rgb(0x7f, 0xb2, 0xe5);
/// Radius of the job motif on Compact cards, centred on the card's right edge.
const COMPACT_MOTIF_R: f32 = 56.0;

/// A running EVE job on a stage's blueprint: the motif to draw and a line describing it.
#[derive(Clone, Debug, PartialEq)]
pub struct JobInfo {
    pub motif: Motif,
    pub line: String,
}

/// The card badge for the stage's blueprint: BPO, BPC (with "!" if it has too few runs) or Sim.
fn bp_badge(n: &Node, long: bool) -> (String, Color32) {
    match &n.chosen {
        Some(c) if c.kind == BpKind::Bpo => ("BPO".into(), GOLD),
        Some(c) => {
            let runs = c.runs.unwrap_or(0);
            let warn = if runs < n.runs { " !" } else { "" };
            if long { (format!("BPC · {} runs{warn}", thousands(runs)), GOLD_PALE) } else { (format!("BPC{warn}"), GOLD_PALE) }
        }
        None => ("Sim".into(), crate::SIM),
    }
}

/// Built without a blueprint you own: simulated (manufacturing) or a formula you don't have (reaction).
fn simulated(n: &Node) -> bool {
    if n.recipe.activity == Activity::Reaction { n.owned == Owned::None } else { n.chosen.is_none() }
}

/// The gold sweep and the job's motif, drawn over a card's fill (under its text).
fn paint_job(p: &egui::Painter, r: Rect, z: f32, job: &JobInfo, compact: bool, t: f32) {
    let clip = p.with_clip_rect(r.shrink(1.0).intersect(p.clip_rect()));
    if animations() {
        paint_sweep(&clip, r, t);
    }
    let t = if animations() { t } else { 0.0 };
    if compact {
        paint_motif_at(&clip, r, r.right_center(), COMPACT_MOTIF_R * z, (8.0 * z, 8.0 * z), job.motif, t);
    } else {
        paint_motif_at(&clip, r, r.right_bottom(), MOTIF_R * z, (10.0 * z, CUT * z), job.motif, t);
    }
}

/// Sizes of cards and their input tiles for one view type.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geo {
    card: Vec2,
    tile_w: f32,
    box_h: f32,
    qty_h: f32,
    step_x: f32,
    step_y: f32,
    per_row: usize,
    /// Space between an input block and the card it feeds.
    gap: f32,
    /// Vertical space between stages.
    v_gap: f32,
    /// Input blocks get their own dashed link (Detailed); compact strips sit against the card.
    linked: bool,
    compact: bool,
}

const DETAILED: Geo = Geo {
    card: vec2(NODE_W, NODE_H),
    tile_w: 64.0,
    box_h: 52.0,
    qty_h: 17.0,
    step_x: 70.0,
    step_y: 80.0,
    per_row: 4,
    gap: 60.0,
    v_gap: 26.0,
    linked: true,
    compact: false,
};
const COMPACT: Geo = Geo {
    card: vec2(264.0, 58.0),
    tile_w: 34.0,
    box_h: 30.0,
    qty_h: 13.0,
    step_x: 38.0,
    step_y: 50.0,
    per_row: 6,
    gap: 10.0,
    v_gap: 10.0,
    linked: false,
    compact: true,
};

/// Pan and zoom of the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub pan: Vec2,
    pub zoom: f32,
    /// Fit the whole tree on the next frame (after opening a plan or expanding/collapsing all).
    pub fit: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { pan: Vec2::ZERO, zoom: 1.0, fit: true }
    }
}

/// What the user did on the canvas this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Build this input (or build it again, after "As Input").
    Expand(String),
    /// A stage was clicked: show its pop-up.
    Select(String),
    /// Empty canvas clicked: close the pop-up.
    Deselect,
    /// The "Used in…" box after the final product was clicked (its rect on screen).
    UsedIn(Rect),
    /// A PI input was clicked: show its Buy / Build with PI pop-up (item, its tile on screen).
    PiInput(u32, Rect),
}

/// A PI product's input tile: whether the plan builds it with PI, and what your colonies are doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PiSlot {
    pub build: bool,
    /// Characters whose PI plan for it is running right now ("Producing now · <name>'s plan").
    pub producing_now: Vec<String>,
    /// Roughly how many all your colonies make a day.
    pub per_day: f64,
}

impl PiSlot {
    /// "Producing now · Unanimus's plan", "… · Unanimus's and Unanimax's plans".
    pub fn now_line(&self) -> Option<String> {
        let names: Vec<String> = self.producing_now.iter().map(|n| format!("{n}'s")).collect();
        match names.len() {
            0 => None,
            1 => Some(format!("Producing now · {} plan", names[0])),
            _ => Some(format!("Producing now · {} and {} plans", names[..names.len() - 1].join(", "), names[names.len() - 1])),
        }
    }

    /// "Producing ~72/day".
    pub fn day_line(&self) -> Option<String> {
        (self.per_day >= 1.0).then(|| format!("Producing ~{}/day", thousands(self.per_day.round() as u64)))
    }
}

/// Gap between the final product's card and the "Used in…" box.
const UP_GAP: f32 = 56.0;

/// A block of input tiles: (stage index, top-left, tiles per row).
type TileBlock = (usize, Pos2, usize);

#[derive(Default)]
struct Layout {
    /// (stage index into the graph, top-left of its card)
    nodes: Vec<(usize, Pos2)>,
    tiles: Vec<TileBlock>,
    links: Vec<(Pos2, Pos2)>,
    size: Vec2,
}

fn block_cols(g: &Geo, n: &Node) -> usize {
    n.inputs.len().min(g.per_row)
}

fn tiles_height(g: &Geo, n: &Node) -> f32 {
    if n.inputs.is_empty() { 0.0 } else { n.inputs.len().div_ceil(g.per_row) as f32 * g.step_y }
}

fn tile_x(g: &Geo, card_x: f32, cols: usize) -> f32 {
    card_x - cols as f32 * g.step_x - g.gap
}

fn block_link(g: &Geo, n: &Node, block: Pos2, card: Pos2, out: &mut Layout) {
    if g.linked {
        let cols = block_cols(g, n);
        out.links.push((pos2(block.x + cols as f32 * g.step_x - 6.0, block.y + tiles_height(g, n) / 2.0 - 8.0), pos2(card.x, card.y + g.card.y / 2.0)));
    }
}

// ---- tree layout (Detailed, not merged): every branch gets its own band ----

fn children(gr: &Graph, i: usize) -> Vec<usize> {
    (i + 1..gr.nodes.len()).filter(|&k| gr.nodes[k].parents.first() == Some(&i)).collect()
}

/// Height of a stage's whole subtree.
fn measure(gr: &Graph, i: usize, heights: &mut HashMap<usize, f32>) -> f32 {
    let g = &DETAILED;
    let mut h = tiles_height(g, &gr.nodes[i].node);
    for k in children(gr, i) {
        let kh = measure(gr, k, heights);
        h += if h > 0.0 { g.v_gap } else { 0.0 } + kh;
    }
    let h = h.max(g.card.y);
    heights.insert(i, h);
    h
}

fn tree_depth(gr: &Graph, i: usize) -> usize {
    let n = &gr.nodes[i].node;
    1 + children(gr, i).into_iter().map(|k| tree_depth(gr, k)).max().unwrap_or(0).max(if n.inputs.is_empty() { 0 } else { 1 })
}

fn place(gr: &Graph, i: usize, d: usize, max_d: usize, y: f32, heights: &HashMap<usize, f32>, out: &mut Layout) -> Pos2 {
    let g = &DETAILED;
    let n = &gr.nodes[i].node;
    let h = heights[&i];
    let x = (max_d - d) as f32 * COL_W;
    let node_pos = pos2(x, y + (h - g.card.y) / 2.0);
    out.nodes.push((i, node_pos));
    let kids = children(gr, i);
    let th = tiles_height(g, n);
    let mut total = th;
    for k in &kids {
        total += if total > 0.0 { g.v_gap } else { 0.0 } + heights[k];
    }
    let target = pos2(x, node_pos.y + g.card.y / 2.0);
    let mut cy = y + (h - total) / 2.0;
    if !n.inputs.is_empty() {
        let cols = block_cols(g, n);
        let block = pos2(tile_x(g, x, cols), cy);
        out.tiles.push((i, block, cols));
        block_link(g, n, block, node_pos, out);
        cy += th + g.v_gap;
    }
    for k in kids {
        let kp = place(gr, k, d + 1, max_d, cy, heights, out);
        out.links.push((pos2(kp.x + g.card.x, kp.y + g.card.y / 2.0), target));
        cy += heights[&k] + g.v_gap;
    }
    node_pos
}

fn tree_layout(gr: &Graph) -> Layout {
    let mut heights = HashMap::new();
    let h = measure(gr, 0, &mut heights);
    let max_d = tree_depth(gr, 0);
    let mut out = Layout::default();
    place(gr, 0, 0, max_d, 0.0, &heights, &mut out);
    let min_x = out.nodes.iter().map(|p| p.1.x).chain(out.tiles.iter().map(|t| t.1.x)).fold(f32::MAX, f32::min);
    finish(&mut out, vec2(-min_x, 0.0));
    out.size = vec2(max_d as f32 * COL_W + NODE_W - min_x, h);
    out
}

fn finish(out: &mut Layout, shift: Vec2) {
    for p in &mut out.nodes {
        p.1 += shift;
    }
    for t in &mut out.tiles {
        t.1 += shift;
    }
    for l in &mut out.links {
        l.0 += shift;
        l.1 += shift;
    }
}

// ---- column layout (Compact, or merged): one tight column per step from the final product ----

fn column_layout(gr: &Graph, g: &Geo) -> Layout {
    let max_d = gr.nodes.iter().map(|n| n.depth).max().unwrap_or(0);
    let mut cols: Vec<Vec<usize>> = vec![Vec::new(); max_d + 1];
    for (i, n) in gr.nodes.iter().enumerate() {
        cols[n.depth].push(i);
    }
    let strip = |i: usize| {
        let n = &gr.nodes[i].node;
        if n.inputs.is_empty() { 0.0 } else { block_cols(g, n) as f32 * g.step_x + g.gap }
    };
    // compact strips hang from the card's top edge; detailed blocks centre on the card
    let slot = |i: usize| {
        let th = tiles_height(g, &gr.nodes[i].node);
        if g.compact { (th + 4.0).max(g.card.y) } else { th.max(g.card.y) }
    };
    // x of each column's cards, deepest (leftmost) first
    let mut x = vec![0.0; max_d + 1];
    let mut acc = 0.0;
    for d in (0..=max_d).rev() {
        let widest = cols[d].iter().map(|&i| strip(i)).fold(0.0, f32::max);
        x[d] = acc + widest;
        acc += widest + g.card.x + COL_GAP;
    }
    // vertical: each column ordered and placed by where the stages it feeds are
    let mut top: HashMap<usize, f32> = HashMap::new();
    top.insert(0, 0.0);
    // from the top of a stage's slot to the middle of its card
    let mid = |i: usize| {
        if g.compact { g.card.y / 2.0 } else { slot(i) / 2.0 }
    };
    let centre = |top: &HashMap<usize, f32>, i: usize| top[&i] + mid(i);
    for col in cols.iter_mut().skip(1) {
        let mut want: Vec<(usize, f32)> = col
            .iter()
            .map(|&i| {
                let ps: Vec<f32> = gr.nodes[i].parents.iter().filter(|p| top.contains_key(p)).map(|&p| centre(&top, p)).collect();
                (i, if ps.is_empty() { 0.0 } else { ps.iter().sum::<f32>() / ps.len() as f32 })
            })
            .collect();
        want.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        // stack in that order, as close to where the parents want them as possible…
        let mut bottom = f32::MIN;
        let mut placed = Vec::new();
        for &(i, w) in &want {
            let t = (w - mid(i)).max(bottom);
            bottom = t + slot(i) + g.v_gap;
            placed.push((i, t));
        }
        // …then slide the whole column so, on average, stages sit level with what they feed
        let shift = want.iter().zip(&placed).map(|(&(i, w), &(_, t))| w - (t + mid(i))).sum::<f32>() / want.len().max(1) as f32;
        for (i, t) in placed {
            top.insert(i, t + shift);
        }
        *col = want.into_iter().map(|(i, _)| i).collect();
    }
    let mut out = Layout::default();
    let mut card_at = HashMap::new();
    for (i, gn) in gr.nodes.iter().enumerate() {
        let n = &gn.node;
        let (t, s) = (top[&i], slot(i));
        let card = pos2(x[gn.depth], if g.compact { t } else { t + (s - g.card.y) / 2.0 });
        card_at.insert(i, card);
        out.nodes.push((i, card));
        if !n.inputs.is_empty() {
            let cols = block_cols(g, n);
            let th = tiles_height(g, n);
            let by = if g.compact { card.y + 4.0 } else { t + (s - th) / 2.0 };
            let block = pos2(tile_x(g, card.x, cols), by);
            out.tiles.push((i, block, cols));
            block_link(g, n, block, card, &mut out);
        }
    }
    for (i, gn) in gr.nodes.iter().enumerate() {
        for p in &gn.parents {
            let (a, b) = (card_at[&i], card_at[p]);
            out.links.push((pos2(a.x + g.card.x, a.y + g.card.y / 2.0), pos2(b.x, b.y + g.card.y / 2.0)));
        }
    }
    let min_y = top.iter().map(|(&i, &t)| t.min(card_at[&i].y)).fold(f32::MAX, f32::min);
    let max_y = top.iter().map(|(&i, &t)| (t + slot(i)).max(card_at[&i].y + g.card.y)).fold(f32::MIN, f32::max);
    finish(&mut out, vec2(0.0, -min_y));
    out.size = vec2(acc - COL_GAP, max_y - min_y);
    out
}

fn layout(gr: &Graph, compact: bool) -> (Layout, Geo) {
    if compact {
        (column_layout(gr, &COMPACT), COMPACT)
    } else if gr.merged {
        (column_layout(gr, &DETAILED), DETAILED)
    } else {
        (tree_layout(gr), DETAILED)
    }
}

/// Draws the worktree filling the rest of `ui`. Returns what was clicked, and where the selected
/// stage's card is on screen (for placing its pop-up).
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    graph: &Graph,
    compact: bool,
    recipes: &Recipes,
    icons: &mut Icons,
    view: &mut View,
    selected: Option<&str>,
    jobs: &HashMap<u32, JobInfo>,
    test: bool,
    can_extend: bool,
    used_in_open: bool,
    pi: &HashMap<u32, PiSlot>,
) -> (Option<Action>, Option<Rect>) {
    // (screenshot runs jump ahead so the sweep is mid-card)
    let anim_t = ui.input(|i| i.time) as f32 + if test { 2.6 } else { 0.0 };
    let mut animating = false;
    let rect = ui.available_rect_before_wrap();
    let bg = ui.interact(rect, ui.scope_id().with("canvas"), Sense::click_and_drag());
    let (mut lay, g) = layout(graph, compact);
    // room for the "Used in…" box after the final product
    let up_size = if g.compact { vec2(40.0, 34.0) } else { vec2(64.0, 46.0) };
    if can_extend {
        lay.size.x += UP_GAP + up_size.x;
    }

    // fit / pan / zoom
    if view.fit {
        view.fit = false;
        let margin = 40.0;
        let zx = (rect.width() - margin * 2.0) / lay.size.x;
        let zy = (rect.height() - margin * 2.0) / lay.size.y;
        view.zoom = zx.min(zy).clamp(0.12, 1.0);
        view.pan = (rect.size() - lay.size * view.zoom) / 2.0;
    }
    if bg.dragged() {
        view.pan += bg.drag_delta();
    }
    if bg.hovered() {
        let (scroll, pinch, pointer) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
        let factor = pinch * (scroll * 0.0025).exp();
        if (factor - 1.0).abs() > 1e-4
            && let Some(p) = pointer
        {
            let new_zoom = (view.zoom * factor).clamp(0.12, 1.75);
            let at = p - rect.min;
            view.pan = at - (at - view.pan) * (new_zoom / view.zoom);
            view.zoom = new_zoom;
        }
    }
    if bg.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
    let z = view.zoom;
    let to_screen = |p: Pos2| rect.min + view.pan + p.to_vec2() * z;
    let world_rect = |p: Pos2, size: Vec2| Rect::from_min_size(to_screen(p), size * z);

    let painter = ui.painter_at(rect);
    // faint dot grid, fixed to the canvas so panning feels like moving the sheet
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

    let mut action = None;
    let mut selected_rect = None;
    if bg.clicked() {
        action = Some(Action::Deselect);
    }

    // links
    for &(a, b) in &lay.links {
        let (a, b) = (to_screen(a), to_screen(b));
        let mid = (a.x + b.x) / 2.0;
        let pts: Vec<Pos2> = (0..=24)
            .map(|i| {
                let t = i as f32 / 24.0;
                let u = 1.0 - t;
                let x = u * u * u * a.x + 3.0 * u * u * t * mid + 3.0 * u * t * t * mid + t * t * t * b.x;
                let y = u * u * u * a.y + 3.0 * u * u * t * a.y + 3.0 * u * t * t * b.y + t * t * t * b.y;
                pos2(x, y)
            })
            .collect();
        painter.extend(Shape::dashed_line(&pts, Stroke::new(2.0 * z.max(0.5), GOLD.gamma_multiply(0.55)), 6.0 * z, 5.0 * z));
        painter.circle_filled(b - vec2(2.0 * z, 0.0), 4.0 * z, GOLD.gamma_multiply(0.8));
    }

    // input tiles
    for &(si, pos, cols) in &lay.tiles {
        for (i, input) in graph.nodes[si].node.inputs.iter().enumerate() {
            let p = pos + vec2((i % cols) as f32 * g.step_x, (i / cols) as f32 * g.step_y);
            let r = world_rect(p, vec2(g.tile_w, g.box_h + 3.0 + g.qty_h));
            if !r.intersects(rect) {
                continue;
            }
            let resp = ui.interact(r.intersect(rect), ui.scope_id().with(("tile", si, i)), Sense::click());
            let hovered = resp.hovered();
            draw_tile(&painter, r, z, &g, input, recipes, icons, hovered);
            let name = recipes.name(input.type_id);
            // PI products: one cue, the tile's edge — faint gold (buy), gold (build), green (producing now)
            if !input.buildable
                && let Some(ps) = pi.get(&input.type_id)
            {
                let s = g.tile_w / 64.0;
                let boxr = Rect::from_min_size(r.min, vec2(g.tile_w, g.box_h) * z);
                // green only when you build it and your colonies are making it now; buying stays faint gold
                let edge = if ps.build && !ps.producing_now.is_empty() {
                    Stroke::new(1.6, SUCCESS)
                } else if ps.build {
                    Stroke::new(1.6, GOLD)
                } else {
                    Stroke::new(1.2, if hovered { GOLD_PALE } else { pale_gold_a(95) })
                };
                shape_stroke(&painter, boxr, 6.0 * s * z, 6.0 * s * z, edge);
                let mut tip = format!("{name}\n{} needed · {}", thousands(input.qty), if ps.build { "Build" } else { "Buy" });
                for line in [ps.now_line(), ps.day_line()].into_iter().flatten() {
                    tip += &format!("\n{line}");
                }
                tip += "\nClick to buy or build";
                let resp = resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand);
                if resp.clicked() {
                    action = Some(Action::PiInput(input.type_id, r));
                }
                continue;
            }
            let tip = if !input.buildable {
                format!("{name}\n{} (bought)", thousands(input.qty))
            } else if input.as_input {
                format!("{name}\n{} bought as an input. Click to build it again.", thousands(input.qty))
            } else {
                format!("{name}\n{}. Click to build it too.", thousands(input.qty))
            };
            let resp = resp.on_hover_text(tip);
            if input.buildable {
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                if resp.clicked() {
                    action = Some(Action::Expand(input.path.clone()));
                }
            }
        }
    }

    // stages
    for &(i, pos) in &lay.nodes {
        let node = &graph.nodes[i].node;
        let r = world_rect(pos, g.card);
        let is_sel = selected == Some(node.path.as_str());
        if is_sel {
            selected_rect = Some(r);
        }
        if !r.intersects(rect) {
            continue;
        }
        let mut resp = ui.interact(r.intersect(rect), ui.scope_id().with(("node", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let job = jobs.get(&node.recipe.blueprint_id).map(|j| (j, anim_t));
        animating |= job.is_some() && animations() && !test;
        if g.compact {
            draw_compact(&painter, r, z, node, i == 0, recipes, icons, resp.hovered(), is_sel, job);
            if let Some((j, _)) = job {
                resp = resp.on_hover_text(&j.line);
            }
        } else {
            draw_node(&painter, r, z, node, i == 0, recipes, icons, resp.hovered(), is_sel, job);
        }
        if resp.clicked() {
            action = Some(Action::Select(node.path.clone()));
        }
    }
    if let Some(r) = lay.nodes.first().map(|p| world_rect(p.1, g.card)) {
        painter.text(r.left_top() - vec2(0.0, 8.0 * z), Align2::LEFT_BOTTOM, "OUTPUT", font_bold(10.5 * z), MUTED);
        if can_extend {
            // a dashed line out of the final product to a "+" box: pick something it's used in
            let br = Rect::from_min_size(pos2(r.right() + UP_GAP * z, r.center().y - up_size.y / 2.0 * z), up_size * z);
            let a = r.right_center();
            painter.extend(Shape::dashed_line(&[a, br.left_center()], Stroke::new(2.0 * z.max(0.5), GOLD.gamma_multiply(0.55)), 6.0 * z, 5.0 * z));
            let resp = ui.interact(br.intersect(rect), ui.scope_id().with("used_in"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let lit = resp.hovered() || used_in_open;
            p_fill_up(&painter, br, z, lit);
            painter.text(br.center(), Align2::CENTER_CENTER, "+", font(if g.compact { 18.0 } else { 24.0 } * z), GOLD);
            painter.text(br.center_bottom() + vec2(0.0, 4.0 * z), Align2::CENTER_TOP, "Used in…", font_bold(10.5 * z), MUTED);
            let resp = if used_in_open { resp } else { resp.on_hover_text("Pick an item this is used in, to make it the final product") };
            if resp.clicked() {
                action = Some(Action::UsedIn(br));
            }
        }
    }
    if animating {
        ui.ctx().request_repaint();
    }
    (action, selected_rect)
}

/// The "Used in…" box: dashed gold outline, solid and lit while hovered or open.
fn p_fill_up(p: &egui::Painter, r: Rect, z: f32, lit: bool) {
    let fill = if lit { Color32::from_rgba_unmultiplied(0xFF, 0xAE, 0x00, 30) } else { Color32::from_rgba_unmultiplied(0xFF, 0xAE, 0x00, 10) };
    p.rect_filled(r, 5.0 * z, fill);
    if lit {
        p.rect_stroke(r, 5.0 * z, Stroke::new(1.5, GOLD), egui::StrokeKind::Inside);
    } else {
        let b = r.shrink(0.75);
        let pts = [b.left_top(), b.right_top(), b.right_bottom(), b.left_bottom(), b.left_top()];
        p.extend(Shape::dashed_line(&pts, Stroke::new(1.5, GOLD.gamma_multiply(0.8)), 5.0 * z, 4.0 * z));
    }
}

fn icon(painter: &egui::Painter, r: Rect, type_id: u32, name: &str, icons: &mut Icons) {
    if let Some(t) = icons.item(type_id) {
        painter.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    } else {
        shape_fill(painter, r, 5.0, (r.width() / 7.0).max(2.0), SLOT_LIT);
        let initials: String = name.split_whitespace().take(2).filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).collect();
        painter.text(r.center(), Align2::CENTER_CENTER, initials.to_uppercase(), font_bold((r.height() * 0.32).max(4.0)), GOLD_PALE);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tile(p: &egui::Painter, r: Rect, z: f32, g: &Geo, input: &Input, recipes: &Recipes, icons: &mut Icons, hovered: bool) {
    let s = g.tile_w / 64.0; // text and corner scale relative to Detailed tiles
    let boxr = Rect::from_min_size(r.min, vec2(g.tile_w, g.box_h) * z);
    let fill = if input.buildable && hovered { Color32::from_rgb(0x2a, 0x22, 0x16) } else { SLOT };
    shape_fill(p, boxr, 6.0 * s * z, 6.0 * s * z, fill);
    // one look for every buildable tile: solid edge and "+"; gold if you hold the blueprint, sim-blue if not
    let tone = if matches!(input.owned, Owned::None) { crate::SIM } else { GOLD };
    let border = if input.buildable { tone.gamma_multiply(if hovered { 0.9 } else { 0.55 }) } else { SLOT_BORDER };
    shape_stroke(p, boxr, 6.0 * s * z, 6.0 * s * z, Stroke::new(1.0, border));
    let ir = Rect::from_center_size(boxr.center(), Vec2::splat(g.box_h * 0.58 * z));
    icon(p, ir, input.type_id, recipes.name(input.type_id), icons);
    if input.buildable {
        p.text(boxr.right_top() + vec2(-3.0 * z, 1.0 * z), Align2::RIGHT_TOP, "+", font_bold((11.0 * s.max(0.8)) * z), tone);
    }
    match input.owned {
        _ if g.compact => {}
        Owned::Original { .. } => {
            p.text(boxr.left_bottom() + vec2(3.0 * z, -2.0 * z), Align2::LEFT_BOTTOM, "BPO", font_bold(8.5 * z), GOLD);
        }
        Owned::Copy { .. } => {
            p.text(boxr.left_bottom() + vec2(3.0 * z, -2.0 * z), Align2::LEFT_BOTTOM, "BPC", font_bold(8.5 * z), GOLD_PALE);
        }
        Owned::None => {}
    }
    let qr = Rect::from_min_size(pos2(boxr.left(), boxr.bottom() + 3.0 * z), vec2(g.tile_w, g.qty_h) * z);
    if !g.compact {
        p.rect_filled(qr, 0.0, Color32::from_rgb(0x14, 0x12, 0x11));
        p.rect_stroke(qr, 0.0, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
    }
    p.text(qr.center(), Align2::CENTER_CENTER, compact(input.qty), font_bold(if g.compact { 9.5 } else { 11.0 } * z), TEXT);
}

#[allow(clippy::too_many_arguments)]
fn draw_node(
    p: &egui::Painter,
    r: Rect,
    z: f32,
    n: &Node,
    root: bool,
    recipes: &Recipes,
    icons: &mut Icons,
    hovered: bool,
    selected: bool,
    job: Option<(&JobInfo, f32)>,
) {
    shape_fill(p, r, 10.0 * z, CUT * z, CHARCOAL);
    if let Some((j, t)) = job {
        paint_job(p, r, z, j, false, t);
    }
    let at = |x: f32, y: f32| r.min + vec2(x, y) * z;
    let name = recipes.name(n.product);
    icon(p, Rect::from_min_size(at(12.0, 12.0), Vec2::splat(34.0 * z)), n.product, name, icons);
    let text_w = (NODE_W - 12.0 - 34.0 - 10.0 - 10.0) * z;
    let title = elide(p, name, font_bold(13.5 * z), text_w);
    p.text(at(56.0, 22.0), Align2::LEFT_CENTER, title, font_bold(13.5 * z), TEXT);
    let act = match (n.recipe.activity, root) {
        (Activity::Manufacturing, true) => "MANUFACTURING · FINAL PRODUCT",
        (Activity::Reaction, true) => "REACTION · FINAL PRODUCT",
        (Activity::Manufacturing, false) => "MANUFACTURING",
        (Activity::Reaction, false) => "REACTION",
    };
    let act = elide(p, act, font_bold(10.0 * z), text_w);
    p.text(at(56.0, 38.0), Align2::LEFT_CENTER, act, font_bold(10.0 * z), MUTED);

    // figures
    let mut y = 66.0;
    let row = |y: f32, k: &str, v: &str, c: Color32| {
        p.text(at(12.0, y), Align2::LEFT_CENTER, k, font(12.0 * z), MUTED);
        p.text(at(NODE_W - 12.0, y), Align2::RIGHT_CENTER, v, font_bold(12.0 * z), c);
    };
    row(y, if root { "Making" } else { "Needed" }, &thousands(n.need), GOLD_PALE);
    y += 18.0;
    let per = n.recipe.product_qty.max(1);
    row(y, "Runs", &if per > 1 { format!("{} × {}", thousands(n.runs), thousands(per as u64)) } else { thousands(n.runs) }, TEXT);
    y += 18.0;
    if n.made > n.need {
        row(y, "Left over", &thousands(n.made - n.need), MUTED);
        y += 18.0;
    }
    row(y, "Job time", &duration(n.time), TEXT);

    // blueprint + ME/TE
    let by = NODE_H - 22.0;
    if let Some((j, _)) = job {
        let line = elide(p, &j.line, font(11.0 * z), (NODE_W - 24.0) * z);
        p.text(at(12.0, by - 20.0), Align2::LEFT_CENTER, line, font(11.0 * z), GOLD_PALE);
    }
    let (badge, color) = if n.recipe.activity == Activity::Reaction {
        match n.owned {
            Owned::Original { .. } => ("BPO".to_string(), GOLD),
            Owned::Copy { runs, .. } => (format!("BPC · {} runs", thousands(runs as u64)), GOLD_PALE),
            Owned::None => ("Sim".to_string(), crate::SIM),
        }
    } else {
        bp_badge(n, true)
    };
    let g = p.layout_no_wrap(badge, font_bold(10.5 * z), color);
    let br = Rect::from_min_size(at(12.0, by - 9.0), g.size() + vec2(12.0, 6.0) * z);
    p.rect_stroke(br, 0.0, Stroke::new(1.0, color.gamma_multiply(0.6)), egui::StrokeKind::Inside);
    p.galley(br.min + vec2(6.0, 3.0) * z, g, color);
    if n.recipe.activity == Activity::Reaction {
        p.text(at(NODE_W - 12.0, by), Align2::RIGHT_CENTER, "Formula", font(11.0 * z), MUTED);
    } else {
        let mut x = NODE_W - 12.0;
        for label in [format!("TE {}", n.te), format!("ME {}", n.me)] {
            let g = p.layout_no_wrap(label, font_bold(11.0 * z), ME_BLUE);
            let w = g.size().x / z + 12.0;
            let cr = Rect::from_min_size(at(x - w, by - 9.0), vec2(w, 18.0) * z);
            p.rect_stroke(cr, 0.0, Stroke::new(1.0, ME_BLUE.gamma_multiply(0.45)), egui::StrokeKind::Inside);
            p.galley(cr.min + vec2(6.0 * z, (cr.height() - g.size().y) / 2.0), g, ME_BLUE);
            x -= w + 6.0;
        }
    }

    let (w, c) = if selected {
        (2.0, TEXT)
    } else if root {
        (2.0, GOLD)
    } else if hovered {
        (1.5, if simulated(n) { crate::SIM } else { GOLD_PALE })
    } else {
        (1.2, if simulated(n) { crate::SIM.gamma_multiply(0.55) } else { pale_gold_a(115) })
    };
    shape_stroke(p, r, 10.0 * z, CUT * z, Stroke::new(w, c));
}

/// The slim card used by the Compact view: icon, name, activity and runs, and how many are needed.
#[allow(clippy::too_many_arguments)]
fn draw_compact(
    p: &egui::Painter,
    r: Rect,
    z: f32,
    n: &Node,
    root: bool,
    recipes: &Recipes,
    icons: &mut Icons,
    hovered: bool,
    selected: bool,
    job: Option<(&JobInfo, f32)>,
) {
    let cw = COMPACT.card.x;
    shape_fill(p, r, 8.0 * z, 8.0 * z, CHARCOAL);
    if let Some((j, t)) = job {
        paint_job(p, r, z, j, true, t);
    }
    let at = |x: f32, y: f32| r.min + vec2(x, y) * z;
    let name = recipes.name(n.product);
    icon(p, Rect::from_min_size(at(10.0, 13.0), Vec2::splat(32.0 * z)), n.product, name, icons);
    let qty = compact(n.need);
    let qg = p.layout_no_wrap(qty, font_bold(13.0 * z), GOLD_PALE);
    let qw = qg.size().x / z;
    p.galley(at(cw - 10.0 - qw, 29.0) - vec2(0.0, qg.size().y / 2.0), qg, GOLD_PALE);
    let text_w = (cw - 51.0 - qw - 18.0) * z;
    p.text(at(51.0, 21.0), Align2::LEFT_CENTER, elide(p, name, font_bold(12.5 * z), text_w), font_bold(12.5 * z), TEXT);
    // short activity names, so the line fits beside a long product name
    let act = if n.recipe.activity == Activity::Reaction { "Reac" } else { "Manu" };
    let runs = format!("{} run{}", thousands(n.runs), if n.runs == 1 { "" } else { "s" });
    let sub = format!("{act} · {runs}");
    let (badge, bc) = if n.recipe.activity == Activity::Reaction {
        match n.owned {
            Owned::Original { .. } => (" · BPO".to_string(), GOLD),
            Owned::Copy { .. } => (" · BPC".to_string(), GOLD_PALE),
            Owned::None => (" · Sim".to_string(), crate::SIM),
        }
    } else {
        let (b, c) = bp_badge(n, false);
        (format!(" · {b}"), c)
    };
    // the subtitle in muted text, then the blueprint badge in its colour: the badge always shows,
    // the rest is shortened to make room for it
    let bw = if badge.is_empty() { 0.0 } else { p.layout_no_wrap(badge.clone(), font_bold(11.0 * z), bc).size().x };
    let sub = elide(p, &sub, font(11.0 * z), (text_w - bw).max(0.0));
    let sg = p.layout_no_wrap(sub, font(11.0 * z), MUTED);
    let sw = sg.size().x;
    p.galley(at(51.0, 38.0) - vec2(0.0, sg.size().y / 2.0), sg, MUTED);
    if !badge.is_empty() {
        p.text(at(51.0, 38.0) + vec2(sw, 0.0), Align2::LEFT_CENTER, badge, font_bold(11.0 * z), bc);
    }
    let (w, c) = if selected {
        (2.0, TEXT)
    } else if root {
        (2.0, GOLD)
    } else if hovered {
        (1.5, if simulated(n) { crate::SIM } else { GOLD_PALE })
    } else {
        (1.2, if simulated(n) { crate::SIM.gamma_multiply(0.55) } else { pale_gold_a(115) })
    };
    shape_stroke(p, r, 8.0 * z, 8.0 * z, Stroke::new(w, c));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{GNode, Input, Owned};
    use tetherworks_core::recipes::Recipe;

    fn node(path: &str, inputs: usize, kids: Vec<Node>) -> Node {
        let recipe = Recipe { blueprint_id: 1, activity: Activity::Manufacturing, product_id: 1, product_qty: 1, time: 1, materials: vec![] };
        Node {
            product: 1,
            path: path.into(),
            recipe,
            need: 1,
            runs: 1,
            made: 1,
            me: 0,
            te: 0,
            time: 1.0,
            owned: Owned::None,
            chosen: None,
            fallback: false,
            inputs: (0..inputs)
                .map(|i| Input { type_id: i as u32, qty: 1, path: format!("{path}>{i}"), buildable: false, as_input: false, owned: Owned::None })
                .collect(),
            kids,
        }
    }

    fn flat(root: &Node) -> Graph {
        // the same flattening as plan::graph without merging
        fn walk(n: &Node, parent: Option<usize>, depth: usize, out: &mut Vec<GNode>) {
            let i = out.len();
            let mut node = n.clone();
            node.kids.clear();
            out.push(GNode { node, parents: parent.into_iter().collect(), depth });
            for k in &n.kids {
                walk(k, Some(i), depth + 1, out);
            }
        }
        let mut nodes = Vec::new();
        walk(root, None, 0, &mut nodes);
        Graph { nodes, merged: false }
    }

    fn sample() -> Graph {
        flat(&node("r", 3, vec![node("r>a", 5, vec![node("r>a>b", 2, vec![])]), node("r>c", 4, vec![]), node("r>d", 9, vec![])]))
    }

    fn rects(lay: &Layout, g: &Geo, gr: &Graph) -> Vec<Rect> {
        lay.nodes
            .iter()
            .map(|p| Rect::from_min_size(p.1, g.card))
            .chain(lay.tiles.iter().map(|&(i, pos, cols)| {
                let rows = gr.nodes[i].node.inputs.len().div_ceil(cols) as f32;
                Rect::from_min_size(pos, vec2(cols as f32 * g.step_x - (g.step_x - g.tile_w), rows * g.step_y - (g.step_y - g.box_h - 3.0 - g.qty_h)))
            }))
            .collect()
    }

    fn check(gr: &Graph, compact: bool) {
        let (lay, g) = layout(gr, compact);
        let root_x = lay.nodes.iter().find(|p| p.0 == 0).unwrap().1.x;
        assert!(lay.nodes.iter().filter(|p| p.0 != 0).all(|p| p.1.x < root_x), "inputs sit left of the final product");
        let rs = rects(&lay, &g, gr);
        assert!(rs.iter().all(|r| r.min.x >= -0.01 && r.min.y >= -0.01), "nothing above or left of the canvas");
        for (i, a) in rs.iter().enumerate() {
            for b in rs.iter().skip(i + 1) {
                assert!(!a.shrink(1.0).intersects(b.shrink(1.0)), "{a:?} overlaps {b:?}");
            }
        }
        let right = rs.iter().map(|r| r.right()).fold(0.0, f32::max);
        let bottom = rs.iter().map(|r| r.bottom()).fold(0.0, f32::max);
        assert!((lay.size.x - right).abs() < 1.0, "size covers everything across");
        assert!(lay.size.y + 1.0 >= bottom, "size covers everything down");
    }

    #[test]
    fn final_product_is_rightmost_and_nothing_overlaps() {
        let gr = sample();
        check(&gr, false);
        let (lay, _) = layout(&gr, false);
        assert_eq!(lay.links.len(), 5 + 4, "one link per tile block (5) and per built input (4)");
    }

    #[test]
    fn compact_and_merged_columns_dont_overlap() {
        let gr = sample();
        check(&gr, true);
        let (lay, _) = layout(&gr, true);
        assert_eq!(lay.links.len(), 4, "compact strips sit against their cards: links only between stages");
        let (tree, _) = layout(&gr, false);
        assert!(lay.size.y < tree.size.y, "compact is shorter");
        // a merged-style graph: one stage feeding two others in different columns
        let mut m = gr.clone();
        m.merged = true;
        m.nodes[2].parents.push(3); // r>a>b also feeds r>c
        check(&m, false);
        check(&m, true);
    }
}
