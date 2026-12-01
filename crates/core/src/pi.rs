//! Planetary Interaction game data and maths, shared by the PI tool (and later the Industry
//! Planner's "Make with PI").
//!
//! Everything comes from the Static Data Export where it holds it (resilience rule 1): schematics
//! (recipes, cycle times, which factories run them), tiers (worked out from the recipes), which
//! planet types host each factory and extract each raw material, and building CPU/power (dogma
//! attributes looked up by name). Figures the SDE doesn't hold are built-in, labelled values, listed
//! in [`PiData::builtin`] so the tool can say so.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

pub const PI_FILE: &str = "pi.json";

/// What a PI factory is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Factory {
    /// Raw → P1.
    Basic,
    /// P1 → P2, P2 → P3.
    Advanced,
    /// → P4.
    HighTech,
}

impl Factory {
    pub fn label(self) -> &'static str {
        match self {
            Factory::Basic => "basic",
            Factory::Advanced => "advanced",
            Factory::HighTech => "high-tech",
        }
    }
}

/// CPU (tf) and power grid (MW) a building uses, or a command center provides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fig {
    pub cpu: u32,
    pub pg: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    /// 0 = raw (P0) … 4 = advanced (P4).
    pub tier: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Schematic {
    pub id: u32,
    pub name: String,
    /// Seconds per cycle.
    pub cycle: u32,
    pub output: u32,
    pub output_qty: u32,
    /// (material, quantity per cycle)
    pub inputs: Vec<(u32, u32)>,
    pub factory: Factory,
    /// Planet types whose factories can run it.
    pub planets: Vec<String>,
}

impl Schematic {
    pub fn out_per_hour(&self) -> f64 {
        self.output_qty as f64 * 3600.0 / self.cycle.max(1) as f64
    }
    pub fn in_per_hour(&self, qty: u32) -> f64 {
        qty as f64 * 3600.0 / self.cycle.max(1) as f64
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Buildings {
    pub ecu: Fig,
    pub head: Fig,
    pub basic: Fig,
    pub advanced: Fig,
    pub high_tech: Fig,
    pub launchpad: Fig,
    pub storage: Fig,
}

impl Buildings {
    pub fn factory(&self, f: Factory) -> Fig {
        match f {
            Factory::Basic => self.basic,
            Factory::Advanced => self.advanced,
            Factory::HighTech => self.high_tech,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PiData {
    pub materials: BTreeMap<u32, Material>,
    pub schematics: Vec<Schematic>,
    /// Planet types that host PI ("Barren", "Gas", …), in a stable order.
    pub planet_types: Vec<String>,
    /// Raw material → planet types that have it.
    pub raw_planets: BTreeMap<u32, Vec<String>>,
    pub buildings: Buildings,
    /// Command center CPU and power per upgrade level, 0..=5.
    pub command_center: Vec<Fig>,
    /// Which figures are built-in rather than from the game data ("command center levels", …).
    pub builtin: Vec<String>,
}

impl PiData {
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(dir.join(PI_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.schematics.is_empty()
    }

    pub fn name(&self, id: u32) -> &str {
        self.materials.get(&id).map_or("Unknown", |m| m.name.as_str())
    }

    pub fn tier(&self, id: u32) -> u8 {
        self.materials.get(&id).map_or(0, |m| m.tier)
    }

    /// The schematic that makes `id` (none for raw materials).
    pub fn recipe(&self, id: u32) -> Option<&Schematic> {
        self.schematics.iter().find(|s| s.output == id)
    }

    /// Everything a plan can make (P1–P4), by tier then name.
    pub fn products(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.schematics.iter().map(|s| s.output).collect();
        v.sort_by(|a, b| self.tier(*a).cmp(&self.tier(*b)).then_with(|| self.name(*a).cmp(self.name(*b))));
        v.dedup();
        v
    }

    /// Command center at an upgrade level (clamped to what's known).
    pub fn command_center(&self, level: u8) -> Fig {
        self.command_center.get(level as usize).or(self.command_center.last()).copied().unwrap_or_default()
    }
}

// ----------------------------------------------------------------------------- built-in values
/// Command center CPU / power by upgrade level. The SDE doesn't hold the upgrade levels.
pub const BUILTIN_COMMAND_CENTER: [Fig; 6] = [
    Fig { cpu: 1675, pg: 6000 },
    Fig { cpu: 7057, pg: 9000 },
    Fig { cpu: 12136, pg: 12000 },
    Fig { cpu: 17215, pg: 15000 },
    Fig { cpu: 21315, pg: 17000 },
    Fig { cpu: 25415, pg: 19000 },
];
/// Used only for a building whose figures aren't found in the game data.
const BUILTIN_BUILDINGS: Buildings = Buildings {
    ecu: Fig { cpu: 400, pg: 2600 },
    head: Fig { cpu: 110, pg: 550 },
    basic: Fig { cpu: 200, pg: 800 },
    advanced: Fig { cpu: 500, pg: 700 },
    high_tech: Fig { cpu: 1100, pg: 400 },
    launchpad: Fig { cpu: 3600, pg: 700 },
    storage: Fig { cpu: 500, pg: 700 },
};
/// Used only if the game data doesn't say which planets have which raw materials.
const BUILTIN_RAW_PLANETS: [(&str, &[&str]); 15] = [
    ("Aqueous Liquids", &["Barren", "Gas", "Ice", "Oceanic", "Storm", "Temperate"]),
    ("Autotrophs", &["Temperate"]),
    ("Base Metals", &["Barren", "Gas", "Lava", "Plasma", "Storm"]),
    ("Carbon Compounds", &["Barren", "Oceanic", "Temperate"]),
    ("Complex Organisms", &["Oceanic", "Temperate"]),
    ("Felsic Magma", &["Lava"]),
    ("Heavy Metals", &["Ice", "Lava", "Plasma"]),
    ("Ionic Solutions", &["Gas", "Storm"]),
    ("Micro Organisms", &["Barren", "Ice", "Oceanic", "Temperate"]),
    ("Noble Gas", &["Gas", "Ice", "Storm"]),
    ("Noble Metals", &["Barren", "Plasma"]),
    ("Non-CS Crystals", &["Lava", "Plasma"]),
    ("Planktic Colonies", &["Ice", "Oceanic"]),
    ("Reactive Gas", &["Gas"]),
    ("Suspended Plasma", &["Lava", "Plasma", "Storm"]),
];

// ----------------------------------------------------------------------------- building from the SDE
/// One type from the SDE, with its group and category names.
#[derive(Clone, Debug, Default)]
pub struct SdeType {
    pub name: String,
    pub group: String,
    pub category: String,
    pub published: bool,
}

/// One row of `planetSchematics.jsonl`.
#[derive(Clone, Debug, Deserialize)]
#[allow(non_snake_case)]
pub struct SchematicRow {
    pub _key: u32,
    #[serde(default)]
    pub cycleTime: u32,
    #[serde(default)]
    pub name: Option<crate::gamedata::Name>,
    #[serde(default)]
    pub pins: Vec<u32>,
    #[serde(default)]
    pub types: Vec<SchematicType>,
}

#[derive(Clone, Debug, Deserialize)]
#[allow(non_snake_case)]
pub struct SchematicType {
    pub _key: u32,
    #[serde(default)]
    pub isInput: bool,
    #[serde(default)]
    pub quantity: u32,
}

/// The category PI buildings are in.
pub const PI_CATEGORY: &str = "Planetary Interaction";

/// Builds the PI data. `types` covers every type; `dogma` holds the dogma attributes (by name) of
/// the PI buildings only.
pub fn build(types: &HashMap<u32, SdeType>, dogma: &HashMap<u32, HashMap<String, f64>>, rows: Vec<SchematicRow>) -> PiData {
    let mut builtin = Vec::new();
    let name_of = |id: u32| types.get(&id).map(|t| t.name.clone()).unwrap_or_else(|| format!("Type {id}"));

    // planet types: "Planet (Barren)" → "Barren", kept if some PI building is named after it
    let pi_names: Vec<&str> = types.values().filter(|t| t.category == PI_CATEGORY).map(|t| t.name.as_str()).collect();
    let mut planet_types: Vec<String> = types
        .values()
        .filter_map(|t| t.name.strip_prefix("Planet (")?.strip_suffix(')').map(str::to_string))
        .filter(|p| pi_names.iter().any(|n| n.starts_with(&format!("{p} "))))
        .collect();
    planet_types.sort();
    planet_types.dedup();
    // longest first, so "Scorched Barren …" would never be read as "Barren"
    let mut by_len = planet_types.clone();
    by_len.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let planet_of = |name: &str| by_len.iter().find(|p| name.starts_with(&format!("{p} "))).cloned();

    // recipes and tiers (raw = never made by a schematic; then 1 + the highest input tier)
    let made: HashMap<u32, &SchematicRow> =
        rows.iter().filter_map(|r| r.types.iter().find(|t| !t.isInput).map(|o| (o._key, r))).collect();
    fn tier_of(id: u32, made: &HashMap<u32, &SchematicRow>, depth: u8) -> u8 {
        match made.get(&id) {
            None => 0,
            Some(_) if depth > 6 => 0, // a loop in the data: stop rather than recurse forever
            Some(r) => 1 + r.types.iter().filter(|t| t.isInput).map(|t| tier_of(t._key, made, depth + 1)).max().unwrap_or(0),
        }
    }
    let mut materials = BTreeMap::new();
    for r in &rows {
        for t in &r.types {
            materials.entry(t._key).or_insert_with(|| Material { name: name_of(t._key), tier: tier_of(t._key, &made, 0) });
        }
    }

    let fig = |id: u32| -> Option<Fig> {
        let d = dogma.get(&id)?;
        Some(Fig { cpu: *d.get("cpuLoad")? as u32, pg: *d.get("powerLoad")? as u32 })
    };
    let mut schematics: Vec<Schematic> = Vec::new();
    let mut factory_fig: HashMap<Factory, Fig> = HashMap::new();
    for r in &rows {
        let Some(out) = r.types.iter().find(|t| !t.isInput) else { continue };
        let tier = materials.get(&out._key).map_or(0, |m| m.tier);
        let factory = match tier {
            0 | 1 => Factory::Basic,
            2 | 3 => Factory::Advanced,
            _ => Factory::HighTech,
        };
        for p in &r.pins {
            if let Some(f) = fig(*p) {
                factory_fig.entry(factory).or_insert(f);
            }
        }
        let mut planets: Vec<String> = r.pins.iter().filter_map(|p| types.get(p).and_then(|t| planet_of(&t.name))).collect();
        planets.sort();
        planets.dedup();
        schematics.push(Schematic {
            id: r._key,
            name: r.name.clone().map(crate::gamedata::Name::en).unwrap_or_else(|| name_of(out._key)),
            cycle: r.cycleTime,
            output: out._key,
            output_qty: out.quantity.max(1),
            inputs: r.types.iter().filter(|t| t.isInput).map(|t| (t._key, t.quantity)).collect(),
            factory,
            planets,
        });
    }
    schematics.sort_by_key(|s| s.id);

    // raw material → planet types, from the extractors' "harvesterType"
    let mut raw_planets: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for (id, d) in dogma {
        if let (Some(h), Some(t)) = (d.get("harvesterType"), types.get(id))
            && let Some(p) = planet_of(&t.name)
            && materials.contains_key(&(*h as u32))
        {
            raw_planets.entry(*h as u32).or_default().insert(p);
        }
    }
    let mut raw_planets: BTreeMap<u32, Vec<String>> = raw_planets.into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect();
    if raw_planets.is_empty() {
        builtin.push("which planets have which raw materials".to_string());
        for (id, m) in &materials {
            if let Some((_, ps)) = BUILTIN_RAW_PLANETS.iter().find(|(n, _)| *n == m.name) {
                raw_planets.insert(*id, ps.iter().map(|s| s.to_string()).collect());
            }
        }
    }

    // buildings: from dogma where the game data has them, else built-in (and say so)
    let group_fig = |group: &str| {
        types.iter().filter(|(_, t)| t.category == PI_CATEGORY && t.group == group && t.published).find_map(|(id, _)| fig(*id))
    };
    let mut b = BUILTIN_BUILDINGS;
    let mut pick = |slot: &mut Fig, found: Option<Fig>, what: &str| match found {
        Some(f) => *slot = f,
        None => builtin.push(what.to_string()),
    };
    pick(&mut b.ecu, group_fig("Extractor Control Units"), "extractor control unit");
    pick(&mut b.launchpad, group_fig("Spaceports"), "launchpad");
    pick(&mut b.storage, group_fig("Storage Facilities"), "storage");
    pick(&mut b.basic, factory_fig.get(&Factory::Basic).copied(), "basic facility");
    pick(&mut b.advanced, factory_fig.get(&Factory::Advanced).copied(), "advanced facility");
    pick(&mut b.high_tech, factory_fig.get(&Factory::HighTech).copied(), "high-tech plant");
    builtin.push("extractor head".to_string());
    builtin.push("command center upgrade levels".to_string());

    PiData { materials, schematics, planet_types, raw_planets, buildings: b, command_center: BUILTIN_COMMAND_CENTER.to_vec(), builtin }
}

/// Checks fresh PI data before it replaces the current one (as `gamedata::check_new_data`).
pub fn check_new(new: &PiData, current: &PiData) -> Result<(), String> {
    let (n, c) = (new.schematics.len(), current.schematics.len());
    if n == 0 || n * 5 < c * 4 {
        return Err(format!("The new Planetary Interaction data looks incomplete ({n} schematics, you have {c}), so it was kept as it was."));
    }
    Ok(())
}

// ----------------------------------------------------------------------------- chains
/// One card in a chain: an item, how many per hour it's needed (or made), and the factories.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainNode {
    pub item: u32,
    pub tier: u8,
    /// Needed per hour (raw), or made per hour by `factories` (P1+).
    pub per_hour: f64,
    pub factories: u32,
    pub factory: Option<Factory>,
    pub parent: Option<usize>,
    pub kids: Vec<usize>,
    /// Horizontal slot for drawing: leaves get 0, 1, 2…; a parent sits over the middle of its inputs.
    pub x: f32,
}

/// The full chain for making `rate` of `product` per hour, product first.
pub fn chain(pi: &PiData, product: u32, rate: f64) -> Vec<ChainNode> {
    let mut nodes = Vec::new();
    let mut leaf = 0.0;
    fn walk(pi: &PiData, item: u32, need: f64, parent: Option<usize>, depth: u8, nodes: &mut Vec<ChainNode>, leaf: &mut f32) -> usize {
        let id = nodes.len();
        nodes.push(ChainNode { item, tier: pi.tier(item), per_hour: need, factories: 0, factory: None, parent, kids: vec![], x: 0.0 });
        match pi.recipe(item).filter(|_| depth < 8) {
            Some(s) => {
                let f = (need / s.out_per_hour() - 1e-9).ceil().max(1.0) as u32;
                nodes[id].factories = f;
                nodes[id].factory = Some(s.factory);
                nodes[id].per_hour = f as f64 * s.out_per_hour();
                let kids: Vec<usize> =
                    s.inputs.iter().map(|&(m, q)| walk(pi, m, f as f64 * s.in_per_hour(q), Some(id), depth + 1, nodes, leaf)).collect();
                nodes[id].x = kids.iter().map(|k| nodes[*k].x).sum::<f32>() / kids.len().max(1) as f32;
                nodes[id].kids = kids;
            }
            None => {
                nodes[id].x = *leaf;
                *leaf += 1.0;
            }
        }
        id
    }
    if pi.recipe(product).is_some() {
        walk(pi, product, rate.max(0.0), None, 0, &mut nodes, &mut leaf);
    }
    nodes
}

/// Factories of each kind in a chain.
pub fn factory_totals(nodes: &[ChainNode]) -> BTreeMap<u8, (Factory, u32)> {
    let mut m: BTreeMap<u8, (Factory, u32)> = BTreeMap::new();
    for n in nodes {
        if let Some(f) = n.factory {
            let key = match f {
                Factory::Basic => 0,
                Factory::Advanced => 1,
                Factory::HighTech => 2,
            };
            m.entry(key).or_insert((f, 0)).1 += n.factories;
        }
    }
    m
}

/// Raw materials a chain needs, per hour (each counted once however many times it appears).
pub fn raw_needs(nodes: &[ChainNode]) -> BTreeMap<u32, f64> {
    let mut m = BTreeMap::new();
    for n in nodes.iter().filter(|n| n.tier == 0) {
        *m.entry(n.item).or_insert(0.0) += n.per_hour;
    }
    m
}

// ----------------------------------------------------------------------------- planets and fit
/// One planet in a plan's layout.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanetPlan {
    pub name: String,
    /// Raw materials extracted here (extraction planets).
    pub raws: Vec<u32>,
    /// Planet types that would work.
    pub types: Vec<String>,
    pub ecus: u32,
    pub heads: u32,
    pub basic: u32,
    pub advanced: u32,
    pub high_tech: u32,
    pub launchpads: u32,
    pub storage: u32,
}

impl PlanetPlan {
    /// CPU and power used by the buildings (no links).
    pub fn usage(&self, b: &Buildings) -> Fig {
        let parts =
            [(b.ecu, self.ecus), (b.head, self.heads), (b.basic, self.basic), (b.advanced, self.advanced), (b.high_tech, self.high_tech), (b.launchpad, self.launchpads), (b.storage, self.storage)];
        parts.iter().fold(Fig::default(), |a, (f, n)| Fig { cpu: a.cpu + f.cpu * n, pg: a.pg + f.pg * n })
    }

    /// A short list of what's on the planet: "2 extractors · 12 heads · 4 basic · 1 launchpad".
    pub fn summary(&self) -> String {
        let mut v = Vec::new();
        let mut add = |n: u32, one: &str, many: &str| {
            if n > 0 {
                v.push(format!("{n} {}", if n == 1 { one } else { many }));
            }
        };
        add(self.ecus, "extractor", "extractors");
        add(self.heads, "head", "heads");
        add(self.basic, "basic", "basic");
        add(self.advanced, "advanced", "advanced");
        add(self.high_tech, "high-tech", "high-tech");
        add(self.launchpads, "launchpad", "launchpads");
        add(self.storage, "storage", "storage");
        v.join(" · ")
    }
}

/// Splits a chain across planets: raw materials in pairs that share a planet type (one extraction
/// planet each, with the basic facilities that refine them), plus one factory planet for the
/// advanced and high-tech steps. A simple first rule, which can be refined later.
pub fn planets(pi: &PiData, nodes: &[ChainNode], heads_per_ecu: u32) -> Vec<PlanetPlan> {
    let raws: Vec<u32> = raw_needs(nodes).keys().copied().collect();
    let types_of = |r: u32| pi.raw_planets.get(&r).cloned().unwrap_or_default();
    // basic facilities refining each raw
    let mut basics: BTreeMap<u32, u32> = BTreeMap::new();
    for n in nodes.iter().filter(|n| n.factory == Some(Factory::Basic)) {
        for k in &n.kids {
            if nodes[*k].tier == 0 {
                *basics.entry(nodes[*k].item).or_insert(0) += n.factories;
            }
        }
    }
    // pair raws greedily by a shared planet type
    let mut left = raws.clone();
    let mut groups: Vec<(Vec<u32>, Vec<String>)> = Vec::new();
    while let Some(a) = left.first().copied() {
        left.remove(0);
        let ta = types_of(a);
        let partner = left.iter().position(|b| types_of(*b).iter().any(|t| ta.contains(t)));
        match partner {
            Some(i) => {
                let b = left.remove(i);
                let tb = types_of(b);
                groups.push((vec![a, b], ta.into_iter().filter(|t| tb.contains(t)).collect()));
            }
            None => groups.push((vec![a], ta)),
        }
    }
    let mut out: Vec<PlanetPlan> = groups
        .into_iter()
        .enumerate()
        .map(|(i, (rs, types))| PlanetPlan {
            name: format!("Extraction {}", i + 1),
            ecus: rs.len() as u32,
            heads: rs.len() as u32 * heads_per_ecu,
            basic: rs.iter().map(|r| basics.get(r).copied().unwrap_or(0)).sum(),
            raws: rs,
            types,
            advanced: 0,
            high_tech: 0,
            launchpads: 1,
            storage: 0,
        })
        .collect();
    let adv: u32 = nodes.iter().filter(|n| n.factory == Some(Factory::Advanced)).map(|n| n.factories).sum();
    let ht: u32 = nodes.iter().filter(|n| n.factory == Some(Factory::HighTech)).map(|n| n.factories).sum();
    if adv + ht > 0 {
        // planet types able to run every advanced / high-tech step
        let mut types: Option<Vec<String>> = None;
        for n in nodes.iter().filter(|n| matches!(n.factory, Some(Factory::Advanced | Factory::HighTech))) {
            if let Some(s) = pi.recipe(n.item) {
                types = Some(match types {
                    None => s.planets.clone(),
                    Some(t) => t.into_iter().filter(|p| s.planets.contains(p)).collect(),
                });
            }
        }
        out.push(PlanetPlan {
            name: "Factory".into(),
            raws: vec![],
            types: types.unwrap_or_default(),
            ecus: 0,
            heads: 0,
            basic: 0,
            advanced: adv,
            high_tech: ht,
            launchpads: 1,
            storage: 1,
        });
    }
    out
}

/// How one planet fares against a command center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub used: Fig,
    /// Used plus the margin kept for links.
    pub with_links: Fig,
    pub cap: Fig,
}

impl Fit {
    pub fn fits(&self) -> bool {
        self.with_links.cpu <= self.cap.cpu && self.with_links.pg <= self.cap.pg
    }
    /// Within 8% of a limit.
    pub fn tight(&self) -> bool {
        self.fits() && (self.with_links.cpu as f64 > self.cap.cpu as f64 * 0.92 || self.with_links.pg as f64 > self.cap.pg as f64 * 0.92)
    }
}

/// A planet's buildings against the command center at `cc_level`, keeping `link_margin` (0.10 =
/// 10%) for links, whose real cost depends on how far apart the buildings are placed.
pub fn fit(pi: &PiData, planet: &PlanetPlan, cc_level: u8, link_margin: f64) -> Fit {
    let used = planet.usage(&pi.buildings);
    let m = 1.0 + link_margin.max(0.0);
    let with_links = Fig { cpu: (used.cpu as f64 * m).round() as u32, pg: (used.pg as f64 * m).round() as u32 };
    Fit { used, with_links, cap: pi.command_center(cc_level) }
}

/// Planets a character can run: 1 + Interplanetary Consolidation.
pub fn planet_cap(interplanetary_consolidation: u8) -> u32 {
    1 + interplanetary_consolidation.min(5) as u32
}

pub const SKILL_COMMAND_CENTER: &str = "Command Center Upgrades";
pub const SKILL_PLANETS: &str = "Interplanetary Consolidation";

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small but real-shaped PI data set: Robotics (P3) from two P2s, four P1s and four raws,
    /// plus a P4 that needs a P3 and a P1.
    pub fn sample() -> PiData {
        let mut types: HashMap<u32, SdeType> = HashMap::new();
        let mut t = |id: u32, name: &str, group: &str, category: &str| {
            types.insert(id, SdeType { name: name.into(), group: group.into(), category: category.into(), published: true });
        };
        for (id, p) in [(11, "Temperate"), (12, "Ice"), (13, "Gas"), (2014, "Oceanic"), (2015, "Lava"), (2016, "Barren"), (2017, "Storm"), (2063, "Plasma"), (30889, "Shattered")] {
            t(id, &format!("Planet ({p})"), "Planet", "Celestial");
        }
        for (id, n) in [(2267, "Base Metals"), (2270, "Noble Metals"), (2272, "Heavy Metals"), (2306, "Non-CS Crystals")] {
            t(id, n, "Raw", "Planetary Resources");
        }
        for (id, n) in [(2398, "Reactive Metals"), (2399, "Precious Metals"), (2400, "Toxic Metals"), (2401, "Chiral Structures")] {
            t(id, n, "P1", "Planetary Commodities");
        }
        t(3689, "Mechanical Parts", "P2", "Planetary Commodities");
        t(9836, "Consumer Electronics", "P2", "Planetary Commodities");
        t(9848, "Robotics", "P3", "Planetary Commodities");
        t(2867, "Broadcast Node", "P4", "Planetary Commodities");
        // factories (pins) and buildings, named after their planet type
        t(2469, "Lava Basic Industry Facility", "Processors", PI_CATEGORY);
        t(2470, "Barren Basic Industry Facility", "Processors", PI_CATEGORY);
        t(2471, "Plasma Advanced Industry Facility", "Processors", PI_CATEGORY);
        t(2472, "Barren Advanced Industry Facility", "Processors", PI_CATEGORY);
        t(2475, "Barren High-Tech Production Plant", "Processors", PI_CATEGORY);
        t(2482, "Temperate High-Tech Production Plant", "Processors", PI_CATEGORY);
        t(2848, "Barren Extractor Control Unit", "Extractor Control Units", PI_CATEGORY);
        t(2544, "Barren Launchpad", "Spaceports", PI_CATEGORY);
        t(2541, "Barren Storage Facility", "Storage Facilities", PI_CATEGORY);
        t(3060, "Barren Base Metals Extractor", "Extractors", PI_CATEGORY);
        t(3061, "Plasma Base Metals Extractor", "Extractors", PI_CATEGORY);
        t(3062, "Plasma Noble Metals Extractor", "Extractors", PI_CATEGORY);
        t(3063, "Lava Heavy Metals Extractor", "Extractors", PI_CATEGORY);
        t(3064, "Lava Non-CS Crystals Extractor", "Extractors", PI_CATEGORY);
        t(3065, "Plasma Heavy Metals Extractor", "Extractors", PI_CATEGORY);
        let mut dogma: HashMap<u32, HashMap<String, f64>> = HashMap::new();
        let mut d = |id: u32, kv: &[(&str, f64)]| {
            dogma.insert(id, kv.iter().map(|(k, v)| (k.to_string(), *v)).collect());
        };
        d(2469, &[("cpuLoad", 200.0), ("powerLoad", 800.0)]);
        d(2471, &[("cpuLoad", 500.0), ("powerLoad", 700.0)]);
        d(2475, &[("cpuLoad", 1100.0), ("powerLoad", 400.0)]);
        d(2848, &[("cpuLoad", 400.0), ("powerLoad", 2600.0)]);
        d(2544, &[("cpuLoad", 3600.0), ("powerLoad", 700.0)]);
        d(2541, &[("cpuLoad", 500.0), ("powerLoad", 700.0)]);
        for (id, h) in [(3060, 2267.0), (3061, 2267.0), (3062, 2270.0), (3063, 2272.0), (3064, 2306.0), (3065, 2272.0)] {
            d(id, &[("harvesterType", h)]);
        }
        let row = |key: u32, cycle: u32, pins: &[u32], ins: &[(u32, u32)], out: (u32, u32)| SchematicRow {
            _key: key,
            cycleTime: cycle,
            name: None,
            pins: pins.to_vec(),
            types: ins
                .iter()
                .map(|&(k, q)| SchematicType { _key: k, isInput: true, quantity: q })
                .chain([SchematicType { _key: out.0, isInput: false, quantity: out.1 }])
                .collect(),
        };
        let basic = [2469, 2470];
        let adv = [2471, 2472];
        let rows = vec![
            row(121, 1800, &basic, &[(2267, 3000)], (2398, 20)),
            row(122, 1800, &basic, &[(2270, 3000)], (2399, 20)),
            row(123, 1800, &basic, &[(2272, 3000)], (2400, 20)),
            row(124, 1800, &basic, &[(2306, 3000)], (2401, 20)),
            row(73, 3600, &adv, &[(2398, 40), (2399, 40)], (3689, 5)),
            row(74, 3600, &adv, &[(2400, 40), (2401, 40)], (9836, 5)),
            row(97, 3600, &adv, &[(3689, 10), (9836, 10)], (9848, 3)),
            row(110, 3600, &[2475, 2482], &[(9848, 6), (2398, 40)], (2867, 1)),
        ];
        build(&types, &dogma, rows)
    }

    #[test]
    fn builds_from_game_data() {
        let pi = sample();
        assert_eq!(pi.planet_types, ["Barren", "Lava", "Plasma", "Temperate"], "planet types named on PI buildings only");
        assert_eq!(pi.tier(2267), 0);
        assert_eq!(pi.tier(2398), 1);
        assert_eq!(pi.tier(3689), 2);
        assert_eq!(pi.tier(9848), 3);
        assert_eq!(pi.tier(2867), 4, "P4 from a P3 and a P1");
        let r = pi.recipe(9848).unwrap();
        assert_eq!((r.factory, r.out_per_hour()), (Factory::Advanced, 3.0));
        assert_eq!(pi.recipe(2398).unwrap().out_per_hour(), 40.0);
        assert_eq!(pi.recipe(2867).unwrap().factory, Factory::HighTech);
        assert_eq!(pi.recipe(2867).unwrap().planets, ["Barren", "Temperate"], "high-tech plants only on these");
        assert_eq!(pi.raw_planets[&2267], ["Barren", "Plasma"]);
        assert_eq!(pi.raw_planets[&2272], ["Lava", "Plasma"]);
        assert_eq!(pi.buildings.basic, Fig { cpu: 200, pg: 800 });
        assert_eq!(pi.buildings.high_tech, Fig { cpu: 1100, pg: 400 });
        assert_eq!(pi.buildings.launchpad, Fig { cpu: 3600, pg: 700 });
        assert!(pi.builtin.iter().any(|b| b == "command center upgrade levels"));
        assert!(!pi.builtin.iter().any(|b| b.contains("raw materials")), "raw planets came from the game data");
        assert_eq!(pi.name(pi.products()[0]), "Chiral Structures", "P1 first, then by name");
    }

    #[test]
    fn falls_back_when_the_game_data_lacks_figures() {
        let mut types = HashMap::new();
        types.insert(2267, SdeType { name: "Base Metals".into(), ..Default::default() });
        types.insert(2398, SdeType { name: "Reactive Metals".into(), ..Default::default() });
        let rows = vec![SchematicRow {
            _key: 1,
            cycleTime: 1800,
            name: None,
            pins: vec![],
            types: vec![SchematicType { _key: 2267, isInput: true, quantity: 3000 }, SchematicType { _key: 2398, isInput: false, quantity: 20 }],
        }];
        let pi = build(&types, &HashMap::new(), rows);
        assert_eq!(pi.buildings.basic, BUILTIN_BUILDINGS.basic);
        assert!(pi.builtin.iter().any(|b| b == "basic facility"));
        assert!(pi.builtin.iter().any(|b| b.contains("raw materials")));
        assert_eq!(pi.raw_planets[&2267], ["Barren", "Gas", "Lava", "Plasma", "Storm"]);
    }

    #[test]
    fn robotics_chain() {
        let pi = sample();
        let c = chain(&pi, 9848, 3.0);
        assert_eq!(c.len(), 11, "P3, 2 × P2, 4 × P1, 4 raws");
        assert_eq!((c[0].factories, c[0].per_hour), (1, 3.0));
        let mech = c.iter().find(|n| n.item == 3689).unwrap();
        assert_eq!((mech.factories, mech.per_hour), (2, 10.0));
        let reactive = c.iter().find(|n| n.item == 2398).unwrap();
        assert_eq!((reactive.factories, reactive.per_hour), (2, 80.0));
        assert_eq!(raw_needs(&c)[&2267], 12_000.0);
        let t = factory_totals(&c);
        assert_eq!(t[&0], (Factory::Basic, 8));
        assert_eq!(t[&1], (Factory::Advanced, 5));
        // rounding up: 4 Robotics/h needs 2 factories, which make 6
        let c4 = chain(&pi, 9848, 4.0);
        assert_eq!((c4[0].factories, c4[0].per_hour), (2, 6.0));
        // parents sit over the middle of their inputs
        assert_eq!(c[0].x, 1.5);
    }

    #[test]
    fn splits_robotics_over_planets_and_checks_fit() {
        let pi = sample();
        let c = chain(&pi, 9848, 3.0);
        let p = planets(&pi, &c, 6);
        assert_eq!(p.len(), 3, "two extraction planets and a factory planet");
        assert!(p.iter().take(2).all(|e| e.ecus == 2 && e.heads == 12 && e.basic == 4 && e.launchpads == 1));
        let names: Vec<Vec<&str>> = p.iter().take(2).map(|e| e.raws.iter().map(|r| pi.name(*r)).collect()).collect();
        assert_eq!(names, [vec!["Base Metals", "Noble Metals"], vec!["Heavy Metals", "Non-CS Crystals"]]);
        assert_eq!(p[0].types, ["Plasma"], "the planet types both raws share (Noble Metals: Plasma only in this sample)");
        assert_eq!((p[2].advanced, p[2].storage), (5, 1));
        // 2 ECU + 12 heads + 4 basic + launchpad = 6,520 CPU / 15,700 MW; +10% links
        let f = fit(&pi, &p[0], 4, 0.10);
        assert_eq!(f.used, Fig { cpu: 6520, pg: 15700 });
        assert_eq!(f.with_links, Fig { cpu: 7172, pg: 17270 });
        assert!(!f.fits(), "over 17,000 MW at Command Center Upgrades 4");
        assert!(fit(&pi, &p[0], 5, 0.10).fits());
        assert!(fit(&pi, &p[2], 4, 0.10).fits());
        assert_eq!(planet_cap(5), 6);
        assert_eq!(p[0].summary(), "2 extractors · 12 heads · 4 basic · 1 launchpad");
    }

    #[test]
    fn p4_factory_planet_is_barren_or_temperate() {
        let pi = sample();
        let c = chain(&pi, 2867, 1.0);
        let p = planets(&pi, &c, 6);
        let factory = p.last().unwrap();
        assert_eq!(factory.high_tech, 1);
        assert_eq!(factory.types, ["Barren"], "both Barren and Temperate host high-tech plants, but the advanced steps' pins narrow it");
    }

    #[test]
    fn keeps_old_data_when_new_looks_broken() {
        let good = sample();
        assert!(check_new(&good, &PiData::default()).is_ok());
        assert!(check_new(&PiData::default(), &good).is_err());
        assert!(check_new(&good, &good).is_ok());
    }
}
