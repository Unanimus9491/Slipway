//! Plans and their worktrees: what to make and how many, which inputs are built rather than bought,
//! and the maths that turns that into runs, materials and job time down the whole chain.

use serde::{Deserialize, Serialize};
use tetherworks_core::esi::{SyncedCopy, SyncedOriginal};
use tetherworks_core::recipes::{Activity, Recipe, Recipes};
use tetherworks_core::shared::{PlanRef, PlansView};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Deepest chain followed (guards against a recipe loop in odd game data).
const MAX_DEPTH: usize = 16;

/// A saved plan. Branches are identified by their path from the final product, e.g. "12345>678",
/// so the same component in two branches can be built in one and bought in the other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub id: u64,
    pub name: String,
    /// The final product's type ID.
    pub product_id: u32,
    /// How many to make.
    pub qty: u64,
    /// Inputs that are built: their stages appear in the tree.
    #[serde(default)]
    pub expanded: BTreeSet<String>,
    /// Inputs that were built and then set back to bought with "As Input".
    #[serde(default)]
    pub as_input: BTreeSet<String>,
    /// Material efficiency chosen per product (used when the product's blueprint is simulated).
    #[serde(default)]
    pub me: BTreeMap<u32, u8>,
    /// Time efficiency chosen per product (used when the product's blueprint is simulated).
    #[serde(default)]
    pub te: BTreeMap<u32, u8>,
    /// The blueprint chosen per product. Missing = your best one (or Sim if you own none, or if
    /// ME/TE were changed by hand before blueprints could be chosen).
    #[serde(default)]
    pub bp: BTreeMap<u32, BpChoice>,
    /// PI products (P1–P4) you'll build with Planetary Interaction instead of buying: they leave
    /// the Shopping list for its Planetary Interaction section.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub pi_build: BTreeSet<u32>,
    /// Unix time of the last change.
    #[serde(default)]
    pub edited: i64,
}

impl Plan {
    pub fn new(id: u64, product_id: u32, name: String, qty: u64, now: i64) -> Self {
        Self {
            id,
            name,
            product_id,
            qty: qty.max(1),
            expanded: BTreeSet::new(),
            as_input: BTreeSet::new(),
            me: BTreeMap::new(),
            te: BTreeMap::new(),
            bp: BTreeMap::new(),
            pi_build: BTreeSet::new(),
            edited: now,
        }
    }

    pub fn root_path(&self) -> String {
        self.product_id.to_string()
    }

    /// Build this input too: its stage and inputs join the tree.
    pub fn expand(&mut self, path: &str) {
        self.as_input.remove(path);
        self.expanded.insert(path.to_string());
    }

    /// "As Input": stop building this stage (and everything under it) and buy it instead.
    pub fn set_as_input(&mut self, path: &str) {
        let below = format!("{path}>");
        self.expanded.retain(|p| p != path && !p.starts_with(&below));
        self.as_input.retain(|p| !p.starts_with(&below));
        self.as_input.insert(path.to_string());
    }

    /// Merged view: build `item` everywhere it's currently bought as an input of a built stage.
    pub fn expand_item(&mut self, item: u32, recipes: &Recipes, own: &Ownership) {
        let Some(t) = tree(self, recipes, own) else {
            return;
        };
        let mut paths = Vec::new();
        fn walk(n: &Node, item: u32, out: &mut Vec<String>) {
            out.extend(n.inputs.iter().filter(|i| i.type_id == item && i.buildable).map(|i| i.path.clone()));
            n.kids.iter().for_each(|k| walk(k, item, out));
        }
        walk(&t, item, &mut paths);
        for p in paths {
            self.expand(&p);
        }
    }

    /// Merged view: "As Input" for `item` wherever it's built.
    pub fn set_item_as_input(&mut self, item: u32) {
        let id = item.to_string();
        let built: Vec<String> = self.expanded.iter().filter(|p| p.rsplit('>').next() == Some(id.as_str())).cloned().collect();
        for p in built {
            self.set_as_input(&p);
        }
    }

    /// Build everything that can be built, down to raw materials.
    pub fn expand_all(&mut self, recipes: &Recipes) {
        fn walk(plan: &mut Plan, recipes: &Recipes, product: u32, path: &str, depth: usize) {
            let Some(r) = recipes.for_product(product) else {
                return;
            };
            if depth >= MAX_DEPTH {
                return;
            }
            for &(m, _) in &r.materials {
                if recipes.for_product(m).is_some() && !in_path(path, m) {
                    let p = format!("{path}>{m}");
                    plan.expand(&p);
                    walk(plan, recipes, m, &p, depth + 1);
                }
            }
        }
        let root = self.root_path();
        walk(self, recipes, self.product_id, &root, 0);
    }

    /// Back to just the final product's stage, everything bought.
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.as_input.clear();
    }

    /// Extend upwards: `product` (made from the current final product) becomes the final product,
    /// making `qty`; the current chain is kept as a built stage under it.
    pub fn extend_up(&mut self, product: u32, qty: u64) {
        let old = self.root_path();
        let pre = |p: &String| format!("{product}>{p}");
        self.expanded = self.expanded.iter().map(pre).collect();
        self.as_input = self.as_input.iter().map(pre).collect();
        self.expanded.insert(format!("{product}>{old}"));
        self.product_id = product;
        self.qty = qty.max(1);
    }

    /// "Make this the final output": the stage at `paths` (one path, or every place a merged item
    /// is built) becomes the final product making `qty`, keeping only its own branch(es).
    pub fn reroot(&mut self, paths: &[String], product: u32, qty: u64) {
        let keep = |set: &BTreeSet<String>| -> BTreeSet<String> {
            let mut out = BTreeSet::new();
            for p in paths {
                let below = format!("{p}>");
                for e in set.iter().filter(|e| e.starts_with(&below)) {
                    out.insert(format!("{product}>{}", &e[below.len()..]));
                }
            }
            out
        };
        self.expanded = keep(&self.expanded);
        self.as_input = keep(&self.as_input);
        self.product_id = product;
        self.qty = qty.max(1);
    }

    /// Every built path that ends in `item` (where a merged stage is built).
    pub fn built_paths_of(&self, item: u32) -> Vec<String> {
        let id = item.to_string();
        let mut v: Vec<String> = self.expanded.iter().filter(|p| p.rsplit('>').next() == Some(id.as_str())).cloned().collect();
        if self.product_id == item {
            v.insert(0, self.root_path());
        }
        v
    }

    /// Steps from the final product to the deepest built stage.
    pub fn depth(&self) -> usize {
        self.expanded.iter().map(|p| p.matches('>').count()).max().unwrap_or(0)
    }

    /// Number of stages built besides the final product.
    pub fn built_stages(&self) -> usize {
        self.expanded.len()
    }
}

/// Items whose recipe (the one the planner uses for them) needs `product`, with how many one run
/// uses. Leaves out anything already in the plan (it would loop) and anything past the depth limit.
pub fn users_of(plan: &Plan, recipes: &Recipes) -> Vec<(u32, u32)> {
    if plan.depth() + 1 >= MAX_DEPTH {
        return Vec::new();
    }
    let product = plan.product_id;
    let in_plan = |t: u32| t == product || plan.expanded.iter().any(|p| in_path(p, t));
    let mut out: Vec<(u32, u32)> = Vec::new();
    for r in &recipes.recipes {
        let Some(&(_, qty)) = r.materials.iter().find(|(m, _)| *m == product) else { continue };
        if in_plan(r.product_id) || out.iter().any(|(t, _)| *t == r.product_id) {
            continue;
        }
        if recipes.for_product(r.product_id).is_some_and(|used| used.blueprint_id == r.blueprint_id) {
            out.push((r.product_id, qty));
        }
    }
    out.sort_by(|a, b| recipes.name(a.0).cmp(recipes.name(b.0)));
    out
}

/// How many of `product` to make so that `have` of the current final product gets used up, at
/// `per_run` of it per run (rounded down, at least one run).
pub fn qty_to_use_up(have: u64, per_run: u32, recipes: &Recipes, product: u32) -> u64 {
    let runs = (have / per_run.max(1) as u64).max(1);
    runs * recipes.for_product(product).map_or(1, |r| r.product_qty.max(1) as u64)
}

fn in_path(path: &str, type_id: u32) -> bool {
    let id = type_id.to_string();
    path.split('>').any(|p| p == id)
}

/// The blueprint you hold for a product, if any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Owned {
    /// An original (BPO) at its best ME/TE.
    Original {
        me: u8,
        te: u8,
    },
    /// Copies (BPC): the best one's ME/TE, and runs left across all of them.
    Copy {
        me: u8,
        te: u8,
        runs: u32,
    },
    None,
}

/// Original or copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BpKind {
    Bpo,
    Bpc,
}

impl BpKind {
    pub fn label(self) -> &'static str {
        match self {
            BpKind::Bpo => "BPO",
            BpKind::Bpc => "BPC",
        }
    }
}

/// One blueprint you own that a stage could be built with (identical copies are grouped).
#[derive(Clone, Debug, PartialEq)]
pub struct BpOption {
    pub kind: BpKind,
    /// Who holds it, or "Collection" for an original ticked by hand in Blueprint Collection.
    pub character: String,
    pub me: u8,
    pub te: u8,
    /// Copies: runs left across the group.
    pub runs: Option<u64>,
}

impl BpOption {
    pub fn matches(&self, c: &BpChoice) -> bool {
        matches!(c, BpChoice::Owned { kind, character, me, te } if *kind == self.kind && *character == self.character && *me == self.me && *te == self.te)
    }

    pub fn choice(&self) -> BpChoice {
        BpChoice::Owned { kind: self.kind, character: self.character.clone(), me: self.me, te: self.te }
    }
}

/// The blueprint picked for a product in a plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BpChoice {
    /// No blueprint: ME/TE set by hand (`Plan::me` / `Plan::te`).
    Sim,
    /// A blueprint you own, by kind, holder and research (EVE doesn't give us a stable item ID).
    Owned { kind: BpKind, character: String, me: u8, te: u8 },
}

/// What you own, from Blueprint Collection (originals) and EVE sync (originals per character and
/// copies), by blueprint type.
pub struct Ownership<'a> {
    pub originals: &'a HashMap<u32, (u8, u8)>,
    pub copies: &'a HashMap<u32, Vec<SyncedCopy>>,
    pub details: &'a HashMap<u32, Vec<SyncedOriginal>>,
}

impl Ownership<'_> {
    /// Every blueprint you own of this type, best first: originals (by ME, then TE), then copies.
    pub fn options(&self, blueprint_id: u32) -> Vec<BpOption> {
        let mut v: Vec<BpOption> = Vec::new();
        for d in self.details.get(&blueprint_id).into_iter().flatten() {
            v.push(BpOption { kind: BpKind::Bpo, character: d.character.clone(), me: d.me, te: d.te, runs: None });
        }
        if v.is_empty()
            && let Some(&(me, te)) = self.originals.get(&blueprint_id)
        {
            v.push(BpOption { kind: BpKind::Bpo, character: "Collection".into(), me, te, runs: None });
        }
        for c in self.copies.get(&blueprint_id).into_iter().flatten() {
            let runs = c.runs as u64 * c.count.max(1) as u64;
            match v.iter_mut().find(|o| o.kind == BpKind::Bpc && o.character == c.character && o.me == c.me && o.te == c.te) {
                Some(o) => o.runs = Some(o.runs.unwrap_or(0) + runs),
                None => v.push(BpOption { kind: BpKind::Bpc, character: c.character.clone(), me: c.me, te: c.te, runs: Some(runs) }),
            }
        }
        v.sort_by(|a, b| (a.kind as u8).cmp(&(b.kind as u8)).then(b.me.cmp(&a.me)).then(b.te.cmp(&a.te)).then_with(|| a.character.cmp(&b.character)));
        v
    }

    pub fn of(&self, blueprint_id: u32) -> Owned {
        if let Some(&(me, te)) = self.originals.get(&blueprint_id) {
            return Owned::Original { me, te };
        }
        match self.copies.get(&blueprint_id) {
            Some(list) if !list.is_empty() => {
                let best = list.iter().max_by_key(|c| (c.me, c.te)).expect("non-empty");
                Owned::Copy { me: best.me, te: best.te, runs: list.iter().map(|c| c.runs * c.count).sum() }
            }
            _ => Owned::None,
        }
    }
}

/// One stage of the worktree: a job that makes an item.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub product: u32,
    pub path: String,
    pub recipe: Recipe,
    /// How many are needed (the plan's quantity for the final product).
    pub need: u64,
    pub runs: u64,
    /// runs × output per run; anything over `need` is left over.
    pub made: u64,
    pub me: u8,
    pub te: u8,
    /// The blueprint it's built with; None = simulated (ME/TE set by hand).
    pub chosen: Option<BpOption>,
    /// The blueprint saved for this item wasn't found (e.g. after a sync), so the best one is used.
    pub fallback: bool,
    /// Seconds, after time efficiency.
    pub time: f64,
    pub owned: Owned,
    /// Inputs bought (not built here): shown as tiles.
    pub inputs: Vec<Input>,
    /// Inputs built: their own stages.
    pub kids: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub type_id: u32,
    pub qty: u64,
    pub path: String,
    /// Has a recipe, so it could be built.
    pub buildable: bool,
    /// Was built, then set back to bought with "As Input".
    pub as_input: bool,
    pub owned: Owned,
}

/// Materials for `runs` of a job at material efficiency `me`: EVE's
/// max(runs, ⌈base × runs × (1 − ME/100)⌉), without structure or rig bonuses.
pub fn material_qty(base: u32, runs: u64, me: u8) -> u64 {
    let raw = base as u64 * runs * (100 - me.min(100) as u64);
    raw.div_ceil(100).max(runs)
}

/// Seconds for `runs` at time efficiency `te`, from the blueprint alone (no skills or structures).
pub fn job_time(base: u32, runs: u64, te: u8) -> f64 {
    base as f64 * runs as f64 * (1.0 - te.min(100) as f64 / 100.0)
}

/// The worktree for a plan, or None if the final product has no recipe.
pub fn tree(plan: &Plan, recipes: &Recipes, own: &Ownership) -> Option<Node> {
    build(plan, recipes, own, plan.product_id, plan.qty.max(1), plan.root_path(), 0)
}

/// A stage with its runs, ME/TE and time worked out, but no inputs yet.
fn stage(plan: &Plan, recipes: &Recipes, own: &Ownership, product: u32, need: u64, path: String) -> Option<Node> {
    let r = recipes.for_product(product)?.clone();
    let (chosen, fallback) = choose(plan, product, own.options(r.blueprint_id));
    let owned = match &chosen {
        Some(o) if o.kind == BpKind::Bpo => Owned::Original { me: o.me, te: o.te },
        Some(o) => Owned::Copy { me: o.me, te: o.te, runs: o.runs.unwrap_or(0).min(u32::MAX as u64) as u32 },
        None => Owned::None,
    };
    let (me, te) = match (r.activity, &chosen) {
        (Activity::Reaction, _) => (0, 0), // formulas can't be researched
        (_, Some(o)) => (o.me, o.te),
        (_, None) => (plan.me.get(&product).copied().unwrap_or(0), plan.te.get(&product).copied().unwrap_or(0)),
    };
    let runs = need.div_ceil(r.product_qty.max(1) as u64);
    Some(Node {
        product,
        need,
        runs,
        made: runs * r.product_qty.max(1) as u64,
        me,
        te,
        time: job_time(r.time, runs, te),
        owned,
        chosen,
        fallback,
        inputs: Vec::new(),
        kids: Vec::new(),
        path,
        recipe: r,
    })
}

/// The blueprint a product is built with: the saved choice, else your best one. A saved blueprint
/// that's gone falls back to the best (second value true). No saved choice but ME/TE changed by hand
/// (plans from before blueprints could be chosen) means Sim, so the numbers don't change.
pub fn choose(plan: &Plan, product: u32, options: Vec<BpOption>) -> (Option<BpOption>, bool) {
    match plan.bp.get(&product) {
        Some(BpChoice::Sim) => (None, false),
        Some(c @ BpChoice::Owned { .. }) => match options.iter().find(|o| o.matches(c)) {
            Some(o) => (Some(o.clone()), false),
            None => {
                let best = options.into_iter().next();
                let fell = best.is_some();
                (best, fell)
            }
        },
        None if plan.me.contains_key(&product) || plan.te.contains_key(&product) => (None, false),
        None => (options.into_iter().next(), false),
    }
}

fn build(plan: &Plan, recipes: &Recipes, own: &Ownership, product: u32, need: u64, path: String, depth: usize) -> Option<Node> {
    let mut node = stage(plan, recipes, own, product, need, path.clone())?;
    let (r, runs, me) = (node.recipe.clone(), node.runs, node.me);
    for &(m, base) in &r.materials {
        let qty = material_qty(base, runs, me);
        let p = format!("{path}>{m}");
        let buildable = recipes.for_product(m).is_some() && !in_path(&path, m) && depth + 1 < MAX_DEPTH;
        if buildable
            && plan.expanded.contains(&p)
            && let Some(kid) = build(plan, recipes, own, m, qty, p.clone(), depth + 1)
        {
            node.kids.push(kid);
            continue;
        }
        let owned = recipes.for_product(m).map(|r| own.of(r.blueprint_id)).unwrap_or(Owned::None);
        node.inputs.push(Input { type_id: m, qty, as_input: plan.as_input.contains(&p), path: p, buildable, owned });
    }
    Some(node)
}

/// Which saved plans build with each blueprint: the final product's blueprint, and the blueprint of
/// every stage that's built (not bought or set back to As Input). Final product first, then most
/// recently edited.
pub fn plans_view(plans: &[Plan], recipes: &Recipes, own: &Ownership) -> PlansView {
    fn walk(n: &Node, out: &mut BTreeMap<u32, bool>) {
        for k in &n.kids {
            out.entry(k.recipe.blueprint_id).or_insert(false);
            walk(k, out);
        }
    }
    let mut view = PlansView::default();
    for p in plans {
        let Some(t) = tree(p, recipes, own) else { continue };
        let mut bps = BTreeMap::new();
        bps.insert(t.recipe.blueprint_id, true);
        walk(&t, &mut bps);
        for (bp, final_product) in bps {
            view.by_blueprint.entry(bp).or_default().push(PlanRef { id: p.id, name: p.name.clone(), final_product, edited: p.edited });
        }
    }
    for list in view.by_blueprint.values_mut() {
        list.sort_by_key(|r| (!r.final_product, std::cmp::Reverse(r.edited), r.id));
    }
    view
}

/// A stage in the worktree as drawn: the tree flattened, or (merged) one stage per item.
#[derive(Clone, Debug, PartialEq)]
pub struct GNode {
    /// The stage; `kids` is always empty here, see `parents`.
    pub node: Node,
    /// The stages this one feeds (indices into `Graph::nodes`). Empty for the final product.
    pub parents: Vec<usize>,
    /// Steps from the final product (longest route, when merged).
    pub depth: usize,
}

/// The worktree as a list of stages; `nodes[0]` is the final product.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<GNode>,
    pub merged: bool,
}

/// The worktree for drawing. With `merge`, every item built anywhere in the plan becomes a single
/// stage feeding all the stages that use it, with their quantities added up.
pub fn graph(plan: &Plan, recipes: &Recipes, own: &Ownership, merge: bool) -> Option<Graph> {
    let t = tree(plan, recipes, own)?;
    if merge { merged(plan, recipes, own, &t) } else { Some(flatten(&t)) }
}

fn flatten(root: &Node) -> Graph {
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

fn merged(plan: &Plan, recipes: &Recipes, own: &Ownership, root: &Node) -> Option<Graph> {
    // Items built anywhere in the plan (an item built in one branch counts as built everywhere).
    fn collect(n: &Node, out: &mut BTreeSet<u32>) {
        for k in &n.kids {
            out.insert(k.product);
            collect(k, out);
        }
    }
    let mut built = BTreeSet::new();
    collect(root, &mut built);
    built.remove(&root.product);
    // Longest route from the final product, so every stage sits left of everything it feeds.
    fn deepen(recipes: &Recipes, built: &BTreeSet<u32>, item: u32, d: usize, stack: &mut Vec<u32>, depth: &mut BTreeMap<u32, usize>) {
        let e = depth.entry(item).or_insert(0);
        if d < *e && d > 0 {
            return;
        }
        *e = (*e).max(d);
        let Some(r) = recipes.for_product(item) else {
            return;
        };
        if stack.len() >= MAX_DEPTH {
            return;
        }
        stack.push(item);
        for &(m, _) in &r.materials {
            if built.contains(&m) && !stack.contains(&m) {
                deepen(recipes, built, m, d + 1, stack, depth);
            }
        }
        stack.pop();
    }
    let mut depth = BTreeMap::new();
    deepen(recipes, &built, root.product, 0, &mut Vec::new(), &mut depth);
    let mut order: Vec<u32> = depth.keys().copied().collect();
    order.sort_by_key(|i| (depth[i], *i != root.product, *i));
    let bought_back: BTreeSet<u32> = plan.as_input.iter().filter_map(|p| p.rsplit('>').next()?.parse().ok()).collect();

    let mut need: BTreeMap<u32, u64> = BTreeMap::new();
    need.insert(root.product, plan.qty.max(1));
    let mut index: BTreeMap<u32, usize> = BTreeMap::new();
    let mut nodes: Vec<GNode> = Vec::new();
    let mut parents: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for item in order {
        let Some(&n) = need.get(&item) else { continue };
        let path = if item == root.product { root.path.clone() } else { format!("#{item}") };
        let Some(mut node) = stage(plan, recipes, own, item, n, path) else {
            continue;
        };
        let me = node.me;
        let i = nodes.len();
        for &(m, base) in &node.recipe.materials.clone() {
            let q = material_qty(base, node.runs, me);
            if built.contains(&m) && depth.get(&m).is_some_and(|&dm| dm > depth[&item]) {
                *need.entry(m).or_insert(0) += q;
                parents.entry(m).or_default().push(i);
            } else {
                let buildable = recipes.for_product(m).is_some();
                let owned = recipes.for_product(m).map(|r| own.of(r.blueprint_id)).unwrap_or(Owned::None);
                node.inputs.push(Input { type_id: m, qty: q, path: format!("#{m}"), buildable, as_input: bought_back.contains(&m), owned });
            }
        }
        index.insert(item, i);
        nodes.push(GNode { parents: parents.remove(&item).unwrap_or_default(), depth: depth[&item], node });
    }
    let _ = index;
    Some(Graph { nodes, merged: true })
}

/// Everything to buy across the tree, and the jobs it takes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shopping {
    /// (type ID, quantity, could be built but is bought), most first.
    pub items: Vec<(u32, u64, bool)>,
    /// PI products you're building with Planetary Interaction instead: (type ID, quantity), most first.
    pub pi: Vec<(u32, u64)>,
    pub jobs: usize,
    /// Seconds, all jobs added up.
    pub time: f64,
}

/// The shopping list as text to paste into EVE's multibuy, Janice and similar tools: one
/// "Item name<TAB>quantity" line per item (the same shape EVE uses when you copy from an inventory).
pub fn shopping_text(s: &Shopping, recipes: &Recipes) -> String {
    s.items.iter().map(|&(id, qty, _)| format!("{}\t{qty}", recipes.name(id))).collect::<Vec<_>>().join("\n")
}

impl Shopping {
    /// Moves the items you build with PI out of the list to buy.
    pub fn split_pi(mut self, pi_build: &BTreeSet<u32>) -> Self {
        self.pi = self.items.iter().filter(|(id, _, _)| pi_build.contains(id)).map(|&(id, q, _)| (id, q)).collect();
        self.items.retain(|(id, _, _)| !pi_build.contains(id));
        self
    }
}

pub fn shopping(g: &Graph) -> Shopping {
    let mut totals: HashMap<u32, (u64, bool)> = HashMap::new();
    let mut s = Shopping::default();
    for gn in &g.nodes {
        s.jobs += 1;
        s.time += gn.node.time;
        for i in &gn.node.inputs {
            let e = totals.entry(i.type_id).or_default();
            e.0 += i.qty;
            e.1 |= i.buildable;
        }
    }
    s.items = totals.into_iter().map(|(id, (q, b))| (id, q, b)).collect();
    s.items.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetherworks_core::recipes::Item;

    // A small chain: Widget ← Gear (manufactured, 10 per run) + Tritanium; Gear ← Tritanium + Alloy (reaction).
    const WIDGET: u32 = 1000;
    const GEAR: u32 = 2000;
    const ALLOY: u32 = 3000;
    const TRIT: u32 = 34;
    const ORE: u32 = 50;

    fn recipes() -> Recipes {
        let r = |bp, activity, product, qty, time, materials: Vec<(u32, u32)>| Recipe {
            blueprint_id: bp,
            activity,
            product_id: product,
            product_qty: qty,
            time,
            materials,
        };
        let mut items = HashMap::new();
        for (id, name) in [(WIDGET, "Widget"), (GEAR, "Gear"), (ALLOY, "Alloy"), (TRIT, "Tritanium"), (ORE, "Ore")] {
            items.insert(id, Item { name: name.into(), ..Default::default() });
        }
        Recipes::new(
            vec![
                r(1001, Activity::Manufacturing, WIDGET, 1, 600, vec![(GEAR, 3), (TRIT, 100)]),
                r(2001, Activity::Manufacturing, GEAR, 10, 300, vec![(TRIT, 50), (ALLOY, 2)]),
                r(3001, Activity::Reaction, ALLOY, 100, 3600, vec![(ORE, 100)]),
            ],
            items,
        )
    }

    type Owns = (HashMap<u32, (u8, u8)>, HashMap<u32, Vec<SyncedCopy>>);

    fn nothing_owned() -> Owns {
        (HashMap::new(), HashMap::new())
    }

    #[test]
    fn material_formula() {
        assert_eq!(material_qty(1100, 100, 10), 99_000);
        assert_eq!(material_qty(1, 10, 10), 10, "never below one per run");
        assert_eq!(material_qty(3, 7, 10), 19, "rounds up: 18.9 → 19");
        assert_eq!(material_qty(100, 1, 0), 100);
        assert!((job_time(600, 5, 20) - 2400.0).abs() < 1e-9);
    }

    #[test]
    fn collapsed_tree_buys_everything() {
        let (o, c) = nothing_owned();
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        let plan = Plan::new(1, WIDGET, "Widget × 5".into(), 5, 0);
        let t = tree(&plan, &recipes(), &own).unwrap();
        assert_eq!((t.runs, t.made, t.me), (5, 5, 0));
        assert!(t.kids.is_empty());
        assert_eq!(t.inputs.iter().map(|i| (i.type_id, i.qty, i.buildable)).collect::<Vec<_>>(), vec![(GEAR, 15, true), (TRIT, 500, false)]);
        let s = shopping(&flatten(&t));
        assert_eq!(s.jobs, 1);
        assert!((s.time - 3000.0).abs() < 1e-9);
    }

    #[test]
    fn expanding_multiplies_down_the_chain() {
        let (o, c) = nothing_owned();
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        let rec = recipes();
        let mut plan = Plan::new(1, WIDGET, "w".into(), 5, 0);
        plan.expand_all(&rec);
        let t = tree(&plan, &rec, &own).unwrap();
        let gear = &t.kids[0];
        // 15 gears at 10 per run → 2 runs, 5 left over
        assert_eq!((gear.need, gear.runs, gear.made), (15, 2, 20));
        let alloy = &gear.kids[0];
        // 2 runs × 2 alloy = 4 needed; 100 per run → 1 run
        assert_eq!((alloy.need, alloy.runs, alloy.me), (4, 1, 0));
        let s = shopping(&flatten(&t));
        assert_eq!(s.jobs, 3);
        // Tritanium: 500 for widgets + 100 for gears, added up
        assert!(s.items.contains(&(TRIT, 600, false)));
        assert!(s.items.contains(&(ORE, 100, false)));
        assert!(!s.items.iter().any(|i| i.0 == GEAR), "gears are built, not bought");
        // changing the quantity changes everything below
        plan.qty = 50;
        let t = tree(&plan, &rec, &own).unwrap();
        assert_eq!(t.kids[0].runs, 15);
        assert_eq!(t.kids[0].kids[0].need, 30);
    }

    #[test]
    fn as_input_collapses_a_branch() {
        let (o, c) = nothing_owned();
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        let rec = recipes();
        let mut plan = Plan::new(1, WIDGET, "w".into(), 5, 0);
        plan.expand_all(&rec);
        let gear_path = format!("{WIDGET}>{GEAR}");
        plan.set_as_input(&gear_path);
        assert!(plan.expanded.is_empty(), "the alloy under the gear goes too");
        let t = tree(&plan, &rec, &own).unwrap();
        let gear = t.inputs.iter().find(|i| i.type_id == GEAR).unwrap();
        assert!(gear.as_input && gear.buildable);
        let s = shopping(&flatten(&t));
        assert!(s.items.contains(&(GEAR, 15, true)), "bought, and marked as buildable");
        plan.expand(&gear_path);
        assert!(!plan.as_input.contains(&gear_path));
        assert_eq!(tree(&plan, &rec, &own).unwrap().kids.len(), 1);
    }

    #[test]
    fn ownership_sets_me_and_overrides_win() {
        let mut o = HashMap::new();
        o.insert(1001, (10, 20)); // Widget BPO
        let mut c = HashMap::new();
        c.insert(
            2001,
            vec![
                SyncedCopy { character: "A".into(), me: 8, te: 16, runs: 5, count: 2 },
                SyncedCopy { character: "B".into(), me: 10, te: 4, runs: 3, count: 1 },
            ],
        );
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        assert_eq!(own.of(1001), Owned::Original { me: 10, te: 20 });
        assert_eq!(own.of(2001), Owned::Copy { me: 10, te: 4, runs: 13 });
        assert_eq!(own.of(3001), Owned::None);
        let rec = recipes();
        let mut plan = Plan::new(1, WIDGET, "w".into(), 10, 0);
        let t = tree(&plan, &rec, &own).unwrap();
        assert_eq!((t.me, t.te), (10, 20));
        assert_eq!(t.inputs[0].qty, 27, "30 gears at ME 10");
        assert!((t.time - 600.0 * 10.0 * 0.8).abs() < 1e-6);
        plan.me.insert(WIDGET, 0);
        assert_eq!(tree(&plan, &rec, &own).unwrap().inputs[0].qty, 30, "the plan's ME choice wins");
        plan.expand_all(&rec);
        let t = tree(&plan, &rec, &own).unwrap();
        assert_eq!(t.kids[0].kids[0].me, 0, "reactions have no ME");
    }

    #[test]
    fn plans_round_trip() {
        let mut plan = Plan::new(7, WIDGET, "Widget × 5".into(), 5, 1234);
        plan.expand(&format!("{WIDGET}>{GEAR}"));
        plan.me.insert(GEAR, 9);
        let json = serde_json::to_string(&plan).unwrap();
        assert_eq!(serde_json::from_str::<Plan>(&json).unwrap(), plan);
        // older or hand-edited files may leave optional parts out
        let min: Plan = serde_json::from_str(r#"{"id":1,"name":"x","product_id":1000,"qty":3}"#).unwrap();
        assert!(min.expanded.is_empty() && min.me.is_empty());
    }

    #[test]
    fn te_override_changes_time() {
        let (o, c) = nothing_owned();
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        let mut plan = Plan::new(1, WIDGET, "w".into(), 5, 0);
        plan.te.insert(WIDGET, 20);
        let t = tree(&plan, &recipes(), &own).unwrap();
        assert_eq!(t.te, 20);
        assert!((t.time - 600.0 * 5.0 * 0.8).abs() < 1e-6);
    }

    // A chain where Tritanium-free "Gear" is used by two stages: Widget ← Gear + Frame; Frame ← Gear.
    fn shared_recipes() -> Recipes {
        let r = |bp, product, qty, materials: Vec<(u32, u32)>| Recipe {
            blueprint_id: bp,
            activity: Activity::Manufacturing,
            product_id: product,
            product_qty: qty,
            time: 60,
            materials,
        };
        const FRAME: u32 = 4000;
        Recipes::new(
            vec![r(1001, WIDGET, 1, vec![(GEAR, 3), (FRAME, 1)]), r(4001, FRAME, 1, vec![(GEAR, 4), (TRIT, 10)]), r(2001, GEAR, 10, vec![(TRIT, 50)])],
            HashMap::new(),
        )
    }

    #[test]
    fn merging_adds_up_shared_items() {
        let (o, c) = nothing_owned();
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        let rec = shared_recipes();
        let mut plan = Plan::new(1, WIDGET, "w".into(), 1, 0);
        plan.expand_all(&rec);
        // tree: Gear appears twice (3 for the widget, 4 for the frame), 1 run each
        let tree_g = graph(&plan, &rec, &own, false).unwrap();
        assert_eq!(tree_g.nodes.iter().filter(|n| n.node.product == GEAR).count(), 2);
        assert_eq!(shopping(&tree_g).items, vec![(TRIT, 110, false)]);
        // merged: one Gear stage needing 7 → still 1 run, feeding both the widget and the frame
        let m = graph(&plan, &rec, &own, true).unwrap();
        let gears: Vec<&GNode> = m.nodes.iter().filter(|n| n.node.product == GEAR).collect();
        assert_eq!(gears.len(), 1);
        assert_eq!((gears[0].node.need, gears[0].node.runs), (7, 1));
        assert_eq!(gears[0].parents.len(), 2);
        assert!(gears[0].depth > m.nodes.iter().find(|n| n.node.product == 4000).unwrap().depth, "sits left of the frame it feeds");
        assert_eq!(shopping(&m).items, vec![(TRIT, 60, false)], "one gear run instead of two");
        assert_eq!(shopping(&m).jobs, 3);
        assert_eq!(m.nodes[0].node.product, WIDGET);
    }

    #[test]
    fn item_wide_actions() {
        let (o, c) = nothing_owned();
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        let rec = shared_recipes();
        let mut plan = Plan::new(1, WIDGET, "w".into(), 1, 0);
        plan.expand(&format!("{WIDGET}>4000"));
        plan.expand_item(GEAR, &rec, &own);
        assert_eq!(plan.expanded.len(), 3, "the frame, and gears in both places");
        plan.set_item_as_input(GEAR);
        assert_eq!(plan.expanded.len(), 1, "only the frame is still built");
        let m = graph(&plan, &rec, &own, true).unwrap();
        assert!(m.nodes.iter().all(|n| n.node.product != GEAR));
        assert!(m.nodes[0].node.inputs.iter().any(|i| i.type_id == GEAR && i.as_input));
    }

    #[test]
    fn plans_view_lists_final_and_built_stages() {
        let (o, c) = nothing_owned();
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        let r = recipes();
        // Plan 1 builds the gear stage (but buys the alloy); plan 2 makes gears; plan 3 builds nothing.
        let mut a = Plan::new(1, WIDGET, "Widgets".into(), 5, 100);
        a.expand(&format!("{WIDGET}>{GEAR}"));
        let b = Plan::new(2, GEAR, "Gears".into(), 10, 50);
        let mut d = Plan::new(3, WIDGET, "Bought gears".into(), 1, 300);
        d.expand(&format!("{WIDGET}>{GEAR}"));
        d.set_as_input(&format!("{WIDGET}>{GEAR}"));
        let v = plans_view(&[a, b, d], &r, &own);
        let ids = |bp: u32| v.by_blueprint.get(&bp).map(|l| l.iter().map(|p| (p.id, p.final_product)).collect::<Vec<_>>()).unwrap_or_default();
        assert_eq!(ids(1001), vec![(3, true), (1, true)], "both widget plans, newest first");
        assert_eq!(ids(2001), vec![(2, true), (1, false)], "final first, then the built stage; As Input doesn't count");
        assert_eq!(ids(3001), vec![], "alloy is only bought");
    }

    fn orig(character: &str, me: u8, te: u8) -> SyncedOriginal {
        SyncedOriginal { character: character.into(), me, te, count: 1 }
    }

    fn copy(character: &str, me: u8, te: u8, runs: u32, count: u32) -> SyncedCopy {
        SyncedCopy { character: character.into(), me, te, runs, count }
    }

    #[test]
    fn options_list_originals_then_copies_best_first() {
        let o = HashMap::from([(1001, (10, 20))]);
        let d = HashMap::from([(1001, vec![orig("Alt", 8, 14), orig("Main", 10, 20)])]);
        let c = HashMap::from([(1001, vec![copy("Alt", 10, 20, 10, 3), copy("Alt", 10, 20, 5, 1), copy("Hauler", 9, 18, 400, 1)])]);
        let own = Ownership { originals: &o, copies: &c, details: &d };
        let v = own.options(1001);
        let got: Vec<_> = v.iter().map(|x| (x.kind, x.character.as_str(), x.me, x.te, x.runs)).collect();
        assert_eq!(
            got,
            vec![
                (BpKind::Bpo, "Main", 10, 20, None),
                (BpKind::Bpo, "Alt", 8, 14, None),
                (BpKind::Bpc, "Alt", 10, 20, Some(35)), // identical copies grouped: 10×3 + 5
                (BpKind::Bpc, "Hauler", 9, 18, Some(400)),
            ]
        );
        // a hand-ticked original only shows when nothing synced
        let none = HashMap::new();
        let own = Ownership { originals: &o, copies: &none, details: &HashMap::new() };
        assert_eq!(own.options(1001)[0].character, "Collection");
    }

    #[test]
    fn choosing_a_blueprint() {
        let o = HashMap::new();
        let d = HashMap::from([(1001, vec![orig("Main", 10, 20), orig("Alt", 6, 12)])]);
        let c = HashMap::from([(1001, vec![copy("Alt", 4, 8, 50, 1)])]);
        let own = Ownership { originals: &o, copies: &c, details: &d };
        let r = recipes();
        let mut plan = Plan::new(1, WIDGET, "W".into(), 10, 0);
        // default: the best one, locked
        let t = tree(&plan, &r, &own).unwrap();
        assert_eq!((t.me, t.te, t.chosen.as_ref().map(|c| c.character.as_str())), (10, 20, Some("Main")));
        // pick the copy
        let alt_copy = own.options(1001).into_iter().find(|x| x.kind == BpKind::Bpc).unwrap();
        plan.bp.insert(WIDGET, alt_copy.choice());
        let t = tree(&plan, &r, &own).unwrap();
        assert_eq!((t.me, t.te, t.fallback), (4, 8, false));
        assert_eq!(t.owned, Owned::Copy { me: 4, te: 8, runs: 50 });
        // Sim: hand-set values (0 / 0 until set), and they're kept while a blueprint is picked
        plan.bp.insert(WIDGET, BpChoice::Sim);
        assert_eq!(tree(&plan, &r, &own).map(|t| (t.me, t.te, t.chosen.is_none())), Some((0, 0, true)));
        plan.me.insert(WIDGET, 7);
        plan.te.insert(WIDGET, 14);
        assert_eq!(tree(&plan, &r, &own).map(|t| (t.me, t.te)), Some((7, 14)));
        plan.bp.insert(WIDGET, alt_copy.choice());
        assert_eq!(tree(&plan, &r, &own).map(|t| (t.me, t.te)), Some((4, 8)));
        plan.bp.insert(WIDGET, BpChoice::Sim);
        assert_eq!(tree(&plan, &r, &own).map(|t| (t.me, t.te)), Some((7, 14)));
        // a saved blueprint that's gone falls back to the best
        plan.bp.insert(WIDGET, BpChoice::Owned { kind: BpKind::Bpo, character: "Sold".into(), me: 10, te: 20 });
        let t = tree(&plan, &r, &own).unwrap();
        assert_eq!((t.me, t.fallback), (10, true));
        // older plans: ME/TE changed by hand with no choice saved = Sim with those numbers
        plan.bp.clear();
        assert_eq!(tree(&plan, &r, &own).map(|t| (t.me, t.te, t.chosen.is_none())), Some((7, 14, true)));
        // not owned: always simulated
        let empty = HashMap::new();
        let none = Ownership { originals: &empty, copies: &HashMap::new(), details: &HashMap::new() };
        let fresh = Plan::new(2, WIDGET, "W".into(), 1, 0);
        assert_eq!(tree(&fresh, &r, &none).map(|t| (t.me, t.chosen.is_none())), Some((0, true)));
    }

    #[test]
    fn extending_upwards_and_back() {
        let (o, c) = nothing_owned();
        let own = Ownership { originals: &o, copies: &c, details: &HashMap::new() };
        let r = recipes();
        // a plan making 30 gears (alloy built), extended up to widgets (3 gears per run)
        let mut plan = Plan::new(1, GEAR, "Gears".into(), 30, 0);
        plan.expand(&format!("{GEAR}>{ALLOY}"));
        assert_eq!(users_of(&plan, &r), vec![(WIDGET, 3)]);
        let qty = qty_to_use_up(plan.qty, 3, &r, WIDGET);
        assert_eq!(qty, 10);
        plan.extend_up(WIDGET, qty);
        assert_eq!(plan.product_id, WIDGET);
        assert!(plan.expanded.contains(&format!("{WIDGET}>{GEAR}")));
        assert!(plan.expanded.contains(&format!("{WIDGET}>{GEAR}>{ALLOY}")));
        let t = tree(&plan, &r, &own).unwrap();
        assert_eq!(t.kids.len(), 1, "gears still built");
        assert_eq!(t.kids[0].kids.len(), 1, "alloy still built");
        // nothing above widgets, and gears aren't offered again
        assert!(users_of(&plan, &r).is_empty());
        // back down: make gears the final output again, keeping its branch
        let paths = vec![format!("{WIDGET}>{GEAR}")];
        let need = t.kids[0].need;
        plan.reroot(&paths, GEAR, need);
        assert_eq!((plan.product_id, plan.qty), (GEAR, 30));
        assert_eq!(plan.expanded, BTreeSet::from([format!("{GEAR}>{ALLOY}")]));
        assert_eq!(plan.built_paths_of(ALLOY), vec![format!("{GEAR}>{ALLOY}")]);
    }

    #[test]
    fn shopping_list_as_text() {
        let s = Shopping { items: vec![(TRIT, 697_560, false), (GEAR, 1_350, true)], jobs: 2, time: 0.0, ..Default::default() };
        assert_eq!(shopping_text(&s, &recipes()), "Tritanium\t697560\nGear\t1350");
    }

    #[test]
    fn pi_built_items_leave_the_shopping_list() {
        let s = Shopping { items: vec![(9848, 100, false), (34, 5000, false), (2398, 400, false)], ..Default::default() };
        let s = s.split_pi(&BTreeSet::from([9848, 2398]));
        assert_eq!(s.items, [(34, 5000, false)], "only what you buy");
        assert_eq!(s.pi, [(9848, 100), (2398, 400)]);
        let old: Plan = serde_json::from_str(r#"{"id":1,"name":"x","product_id":1,"qty":1}"#).unwrap();
        assert!(old.pi_build.is_empty(), "plans saved before this load");
    }

}
