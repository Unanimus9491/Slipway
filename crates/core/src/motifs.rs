//! Card animations: the gold sweep on cards with running jobs, and the faint motif showing the
//! kind of job (cog, counter-rings, chevrons, ripple). Shared by Blueprint Collection, Industry
//! Planner and the PI tool.

use crate::theme::*;
use eframe::egui::{self, Color32, Pos2, Rect, Vec2, pos2, vec2};

/// A soft diagonal band of light that sweeps across a card while one of its jobs is running.
pub fn paint_sweep(p: &egui::Painter, rect: Rect, t: f32) {
    let band = 140.0;
    let skew = 70.0;
    let travel = rect.width() + band + skew * 2.0;
    let x0 = rect.left() - band - skew + (t * 110.0) % (travel + 160.0); // pause a beat between passes
    let (top, bot) = (rect.top(), rect.bottom());
    let clear = Color32::TRANSPARENT;
    let glow = Color32::from_rgba_unmultiplied(0xFF, 0xD2, 0x7A, 26);
    let mut mesh = egui::Mesh::default();
    let pts = [
        (pos2(x0 + skew, top), clear),
        (pos2(x0, bot), clear),
        (pos2(x0 + band / 2.0 + skew, top), glow),
        (pos2(x0 + band / 2.0, bot), glow),
        (pos2(x0 + band + skew, top), clear),
        (pos2(x0 + band, bot), clear),
    ];
    for (pos, color) in pts {
        mesh.colored_vertex(pos, color);
    }
    mesh.add_triangle(0, 1, 3);
    mesh.add_triangle(0, 3, 2);
    mesh.add_triangle(2, 3, 5);
    mesh.add_triangle(2, 5, 4);
    p.add(egui::Shape::mesh(mesh));
}

// ------------------------------------------------------------------ industry motifs
/// A faint shape in a card's bottom-right corner showing what kind of job is running.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Motif {
    /// Manufacturing or a reaction: a cog turning clockwise.
    Cog,
    /// Copying: a dashed outer ring clockwise and a segmented inner ring anticlockwise.
    Rings,
    /// Research: a ring of chevrons pointing the way they travel. ME clockwise, TE anticlockwise.
    Chevrons { clockwise: bool },
    /// PI extraction: rings born at the centre, spreading out and fading, around a small core.
    Ripple,
}

/// Radius of the motif on a Blueprint Collection card. It's centred on the card's corner, so three
/// quarters sit off the card.
pub const MOTIF_R: f32 = 80.0;
/// About 10% opacity.
const MOTIF_ALPHA: u8 = 26;
const MOTIF_TURN_SECS: f32 = 20.0;

/// Paints `motif` centred on `rect`'s bottom-right corner, turned for time `t` (seconds; 0 = still).
/// For Blueprint Collection cards (radius [`MOTIF_R`], corner cut [`CUT`]).
pub fn paint_motif(p: &egui::Painter, rect: Rect, motif: Motif, t: f32) {
    let style = card_style();
    p.add(egui::Shape::mesh(motif_mesh(rect, rect.right_bottom(), MOTIF_R, corner_cut(style, 10.0, CUT), motif, t)));
}

/// Paints `motif` centred on `centre` with `radius`, clipped to a card `rect` drawn with
/// `shape_fill(.., radius_px, cut_px, ..)` in the current card style.
pub fn paint_motif_at(p: &egui::Painter, rect: Rect, centre: Pos2, radius: f32, corner: (f32, f32), motif: Motif, t: f32) {
    let cut = corner_cut(card_style(), corner.0, corner.1);
    p.add(egui::Shape::mesh(motif_mesh(rect, centre, radius, cut, motif, t)));
}

fn motif_mesh(rect: Rect, centre: Pos2, radius: f32, cut: f32, motif: Motif, t: f32) -> egui::Mesh {
    let mut m = MotifMesh::new(rect, centre, cut, pale_gold_a(MOTIF_ALPHA));
    build_motif(&mut m, motif, t, radius);
    if motif == Motif::Ripple {
        // each ring fades on its own, so each is its own colour
        for (r0, r1, alpha) in ripple_rings(t, radius) {
            let mut ring = MotifMesh::new(rect, centre, cut, pale_gold_a(alpha));
            ring.ring(r0, r1, 0.0, std::f32::consts::TAU);
            m.mesh.append(ring.mesh);
        }
    }
    m.mesh
}

/// Seconds for a ripple ring to travel from the centre to the edge: six per motif turn, so the
/// ripple loops with the other motifs.
const RIPPLE_SECS: f32 = MOTIF_TURN_SECS / 6.0;

/// The ripple's rings at time `t`: (inner radius, outer radius, alpha). Three rings a third of a
/// cycle apart, each born at the centre at full width, fading in fast and out slowly as it spreads
/// (agreed with Unan: no ring appears out of nowhere, and they keep their weight).
fn ripple_rings(t: f32, radius: f32) -> Vec<(f32, f32, u8)> {
    let u = radius / 100.0;
    let peak = MOTIF_ALPHA as f32 * 1.3;
    (0..3)
        .filter_map(|k| {
            let f = (t / RIPPLE_SECS + k as f32 / 3.0).rem_euclid(1.0);
            let r = f * 90.0 * u; // outer edge stays inside the radius, like the cog's teeth
            let half = 10.0 * u * (1.0 - f * 0.35) / 2.0;
            let alpha = peak * (f * 9.0).min(1.0) * (1.0 - f).powf(0.6);
            (r > 1.0 && alpha >= 1.0).then(|| ((r - half).max(0.0), r + half, alpha.round() as u8))
        })
        .collect()
}

fn build_motif(m: &mut MotifMesh, motif: Motif, t: f32, radius: f32) {
    let rot = t / MOTIF_TURN_SECS * std::f32::consts::TAU;
    let u = radius / 100.0; // shapes are designed on a radius of 100, as in the mockup
    match motif {
        Motif::Cog => {
            let (tip, root, rim, hub, hole) = (96.0 * u, 80.0 * u, 58.0 * u, 22.0 * u, 10.0 * u);
            let teeth = 14;
            let pitch = std::f32::consts::TAU / teeth as f32;
            let w = pitch / 2.0;
            for i in 0..teeth {
                let a = rot + i as f32 * pitch;
                m.poly(&[
                    m.at(root, a - w * 0.62),
                    m.at(tip, a - w * 0.40),
                    m.at(tip, a + w * 0.40),
                    m.at(root, a + w * 0.62),
                ]);
            }
            m.ring(rim, root, 0.0, std::f32::consts::TAU);
            m.ring(hole, hub, 0.0, std::f32::consts::TAU);
            for i in 0..6 {
                let a = rot + (i as f32 + 0.5) * std::f32::consts::FRAC_PI_3;
                let (c, dir) = (m.centre, Vec2::angled(a));
                let n = dir.rot90() * 7.0 * u; // half the spoke's width
                m.poly(&[c + dir * hub + n, c + dir * rim + n, c + dir * rim - n, c + dir * hub - n]);
            }
        }
        Motif::Rings => {
            // outer: 16 dashes, each ~65% of its share of the circle
            let step = std::f32::consts::TAU / 16.0;
            for i in 0..16 {
                let a = rot + i as f32 * step;
                m.ring(81.0 * u, 91.0 * u, a, a + step * 22.0 / 34.0);
            }
            // inner: 8 segments of 33° every 45°, turning the other way
            for i in 0..8 {
                let a = -rot + (i as f32 * 45.0 + 6.0).to_radians();
                m.ring(50.0 * u, 62.0 * u, a, a + 33f32.to_radians());
            }
            m.ring(0.0, 24.0 * u, 0.0, std::f32::consts::TAU);
        }
        Motif::Chevrons { clockwise } => {
            // 20 chevrons on a track of radius 76. Each is a V drawn with a 7-wide line: its
            // point leads in the direction of travel. Built as two arms meeting at a mitre.
            let dir = if clockwise { 1.0 } else { -1.0 };
            let (track, across, along, half_w) = (76.0, 9.9, 7.56, 3.5);
            let spine = [vec2(-across, -along), vec2(0.0, along), vec2(across, -along)]; // (radial, tangential)
            let normal = |a: Vec2, b: Vec2| (b - a).normalized().rot90();
            let (n1, n2) = (normal(spine[0], spine[1]), normal(spine[1], spine[2]));
            let miter = |side: f32| {
                line_intersection(spine[0] + n1 * side, spine[1] - spine[0], spine[2] + n2 * side, spine[1] - spine[2])
            };
            let (mp, mn) = (miter(half_w), miter(-half_w));
            let arms = [
                [spine[0] + n1 * half_w, mp, mn, spine[0] - n1 * half_w],
                [mp, spine[2] + n2 * half_w, spine[2] - n2 * half_w, mn],
            ];
            let n = 20;
            for i in 0..n {
                let a = dir * rot + i as f32 * std::f32::consts::TAU / n as f32;
                let radial = Vec2::angled(a);
                // Clockwise on screen (y down) is (−y, x). egui's rot90 goes the other way.
                let tangent = vec2(-radial.y, radial.x) * dir;
                let c = m.centre;
                let to_screen = |v: Vec2| c + radial * ((track + v.x) * u) + tangent * (v.y * u);
                for arm in &arms {
                    let quad = arm.map(to_screen);
                    m.poly(&quad);
                }
            }
        }
        // the core; the rings are added by `motif_mesh`, each with its own fade
        Motif::Ripple => m.ring(0.0, 16.0 * u, 0.0, std::f32::consts::TAU),
    }
}

/// Where the line through `p` along `d` meets the line through `q` along `e` (not parallel).
fn line_intersection(p: Vec2, d: Vec2, q: Vec2, e: Vec2) -> Vec2 {
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    p + d * (cross(q - p, e) / cross(d, e))
}

/// Builds a motif from convex pieces that never overlap (so the fade is even), clipped to the
/// card's shape. egui only clips to rectangles, and the bottom-right corner is cut or rounded.
struct MotifMesh {
    mesh: egui::Mesh,
    centre: Pos2,
    color: Color32,
    /// Keep points where `n · p <= d`.
    planes: [(Vec2, f32); 6],
}

impl MotifMesh {
    fn new(rect: Rect, centre: Pos2, cut: f32, color: Color32) -> Self {
        let r = rect.shrink(1.0);
        Self {
            mesh: egui::Mesh::default(),
            centre,
            color,
            planes: [
                (vec2(-1.0, 0.0), -r.left()),
                (vec2(1.0, 0.0), r.right()),
                (vec2(0.0, -1.0), -r.top()),
                (vec2(0.0, 1.0), r.bottom()),
                // the two right-hand corners (a motif on the right edge reaches the top one)
                (vec2(1.0, 1.0), rect.right() + rect.bottom() - cut),
                (vec2(1.0, -1.0), rect.right() - rect.top() - cut),
            ],
        }
    }

    fn at(&self, radius: f32, angle: f32) -> Pos2 {
        self.centre + Vec2::angled(angle) * radius
    }

    /// An annular sector from `r0` to `r1`, between angles `a0` and `a1` (radians, clockwise on screen).
    fn ring(&mut self, r0: f32, r1: f32, a0: f32, a1: f32) {
        let steps = ((a1 - a0).abs() / 6f32.to_radians()).ceil().max(1.0) as usize;
        for i in 0..steps {
            let (a, b) = (a0 + (a1 - a0) * i as f32 / steps as f32, a0 + (a1 - a0) * (i + 1) as f32 / steps as f32);
            self.poly(&[self.at(r0, a), self.at(r1, a), self.at(r1, b), self.at(r0, b)]);
        }
    }

    /// Adds a convex polygon, clipped to the card.
    fn poly(&mut self, pts: &[Pos2]) {
        let clipped = clip_convex(pts, &self.planes);
        if clipped.len() < 3 {
            return;
        }
        let base = self.mesh.vertices.len() as u32;
        for p in &clipped {
            self.mesh.colored_vertex(*p, self.color);
        }
        for i in 1..clipped.len() as u32 - 1 {
            self.mesh.add_triangle(base, base + i, base + i + 1);
        }
    }
}

/// How far a card's corner line (e.g. x + y = right + bottom − cut) sits in from the corner, for a
/// card drawn with corner `radius` (Rounded) or `cut` (the industrial styles): the 45° edge, or for
/// Rounded the tangent at the middle of the arc (anything past it is under 1 px).
fn corner_cut(style: CardStyle, radius: f32, cut: f32) -> f32 {
    if style == CardStyle::Rounded { radius * (2.0 - std::f32::consts::SQRT_2) } else { cut }
}

/// Sutherland–Hodgman: clips a convex polygon to the half-planes `n · p <= d`.
fn clip_convex(pts: &[Pos2], planes: &[(Vec2, f32)]) -> Vec<Pos2> {
    let mut poly = pts.to_vec();
    for &(n, d) in planes {
        if poly.is_empty() {
            break;
        }
        let side = |p: Pos2| n.dot(p.to_vec2()) - d;
        let mut out = Vec::with_capacity(poly.len() + 1);
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let (sa, sb) = (side(a), side(b));
            if sa <= 0.0 {
                out.push(a);
            }
            if (sa <= 0.0) != (sb <= 0.0) {
                out.push(a + (b - a) * (sa / (sa - sb)));
            }
        }
        poly = out;
    }
    poly
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD_W: f32 = 300.0;
    const CARD_H: f32 = 196.0;

    fn motif_mesh_as(style: CardStyle, rect: Rect, motif: Motif, t: f32) -> egui::Mesh {
        motif_mesh(rect, rect.right_bottom(), MOTIF_R, corner_cut(style, 10.0, CUT), motif, t)
    }

    const ALL_MOTIFS: [Motif; 5] =
        [Motif::Cog, Motif::Rings, Motif::Chevrons { clockwise: true }, Motif::Chevrons { clockwise: false }, Motif::Ripple];

    fn card_rect() -> Rect {
        Rect::from_min_size(pos2(40.0, 60.0), vec2(CARD_W, CARD_H))
    }

    #[test]
    fn clip_keeps_inside_and_cuts_across() {
        let sq = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, 10.0), pos2(0.0, 10.0)];
        // x <= 5 halves it
        let half = clip_convex(&sq, &[(vec2(1.0, 0.0), 5.0)]);
        assert_eq!(half.len(), 4);
        assert!(half.iter().all(|p| p.x <= 5.0 + 1e-4));
        // entirely outside
        assert!(clip_convex(&sq, &[(vec2(1.0, 0.0), -1.0)]).is_empty());
        // entirely inside: unchanged
        assert_eq!(clip_convex(&sq, &[(vec2(1.0, 0.0), 20.0)]), sq.to_vec());
    }

    #[test]
    fn motifs_stay_inside_the_card_shape() {
        let rect = card_rect();
        let r = rect.shrink(1.0);
        for style in CardStyle::ALL {
            let cut = corner_cut(style, 10.0, CUT);
            for motif in ALL_MOTIFS {
                for t in [0.0, 3.3, 7.9, 14.2] {
                    let mesh = motif_mesh_as(style, rect, motif, t);
                    assert!(mesh.indices.len() >= 30, "{motif:?} in {style:?} drew almost nothing");
                    assert_eq!(mesh.indices.len() % 3, 0);
                    for v in &mesh.vertices {
                        let p = v.pos;
                        let e = 1e-3;
                        assert!(p.x >= r.left() - e && p.x <= r.right() + e && p.y >= r.top() - e && p.y <= r.bottom() + e);
                        assert!(p.x + p.y <= rect.right() + rect.bottom() - cut + e, "{motif:?} pokes past the corner in {style:?}");
                        // only the corner quarter of the card is ever touched
                        assert!(p.x >= rect.right() - MOTIF_R - e && p.y >= rect.bottom() - MOTIF_R - e);
                    }
                }
            }
        }
    }

    #[test]
    fn motifs_turn_over_time() {
        let rect = card_rect();
        for motif in ALL_MOTIFS {
            let a: Vec<Pos2> = motif_mesh_as(CardStyle::Chamfered, rect, motif, 0.0).vertices.iter().map(|v| v.pos).collect();
            let b: Vec<Pos2> = motif_mesh_as(CardStyle::Chamfered, rect, motif, 1.0).vertices.iter().map(|v| v.pos).collect();
            assert_ne!(a, b, "{motif:?} didn't move");
            // a full turn comes back to the start
            let c: Vec<Pos2> = motif_mesh_as(CardStyle::Chamfered, rect, motif, MOTIF_TURN_SECS).vertices.iter().map(|v| v.pos).collect();
            assert_eq!(a.len(), c.len());
            assert!(a.iter().zip(&c).all(|(p, q)| (*p - *q).length() < 0.05));
        }
    }

    /// Average angle each vertex moves around the centre between two times (unclipped, so the
    /// vertices line up). Positive = clockwise on screen.
    fn mean_turn(motif: Motif, t0: f32, t1: f32) -> f32 {
        let build = |t| {
            let r = card_rect();
            let mut m = MotifMesh::new(r, r.right_bottom(), CUT, Color32::WHITE);
            m.planes = [(Vec2::ZERO, 1.0); 6]; // no clipping
            build_motif(&mut m, motif, t, MOTIF_R);
            m
        };
        let (a, b) = (build(t0), build(t1));
        assert_eq!(a.mesh.vertices.len(), b.mesh.vertices.len());
        let angle = |p: Pos2| (p - a.centre).angle();
        let mut sum = 0.0;
        for (va, vb) in a.mesh.vertices.iter().zip(&b.mesh.vertices) {
            let mut d = angle(vb.pos) - angle(va.pos);
            d = (d + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            sum += d;
        }
        sum / a.mesh.vertices.len() as f32
    }

    #[test]
    fn research_directions() {
        let me = mean_turn(Motif::Chevrons { clockwise: true }, 0.0, 0.5);
        let te = mean_turn(Motif::Chevrons { clockwise: false }, 0.0, 0.5);
        let expected = 0.5 / MOTIF_TURN_SECS * std::f32::consts::TAU;
        assert!((me - expected).abs() < 1e-3, "ME should turn clockwise: {me}");
        assert!((te + expected).abs() < 1e-3, "TE should turn anticlockwise: {te}");
        assert!(mean_turn(Motif::Cog, 0.0, 0.5) > 0.0);
    }

    #[test]
    fn chevrons_point_the_way_they_travel() {
        // Unclipped, one chevron's tip (the vertex furthest along its direction of travel)
        // should sit ahead of its tail ends, measured clockwise for ME and anticlockwise for TE.
        for (clockwise, sign) in [(true, 1.0), (false, -1.0)] {
            let r = card_rect();
            let mut m = MotifMesh::new(r, r.right_bottom(), CUT, Color32::WHITE);
            m.planes = [(Vec2::ZERO, 1.0); 6];
            build_motif(&mut m, Motif::Chevrons { clockwise }, 0.0, MOTIF_R);
            // first chevron = first 8 vertices (two quads), centred on angle 0 (pointing right)
            let first: Vec<Pos2> = m.mesh.vertices[..8].iter().map(|v| v.pos).collect();
            let along = |p: &Pos2| (p.y - m.centre.y) * sign; // at angle 0, travel is ±y
            let tip = first.iter().map(along).fold(f32::MIN, f32::max);
            let tails = along(&first[0]).max(along(&first[3]));
            assert!(tip > tails + 5.0, "chevron doesn't lead (clockwise={clockwise})");
        }
    }

    #[test]
    fn edge_motif_stays_inside_a_slim_card() {
        // Compact planner card: 264 × 58, corners cut 8, motif on the right edge's middle.
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(264.0, 58.0));
        for style in CardStyle::ALL {
            let cut = corner_cut(style, 8.0, 8.0);
            for motif in ALL_MOTIFS {
                let mesh = motif_mesh(rect, rect.right_center(), 56.0, cut, motif, 2.0);
                assert!(!mesh.indices.is_empty());
                for v in &mesh.vertices {
                    let p = v.pos;
                    assert!(p.x + p.y <= rect.right() + rect.bottom() - cut + 1e-3);
                    assert!(p.x - p.y <= rect.right() - rect.top() - cut + 1e-3, "{motif:?} pokes past the top corner");
                    assert!(p.x >= rect.right() - 56.0 - 1e-3);
                }
            }
        }
    }
}
