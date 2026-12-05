//! Planetary Interaction colonies, read from EVE when characters sync (the PI tool's Colonies tab,
//! later the Industry Planner's "your colonies make about N/day").
//!
//! EVE only refreshes a colony's data when its owner opens it in game (`last_update`): extractor end
//! times are set when the extractor is programmed, so they count down correctly, but factory state
//! and storage are as of that visit. The tool says so.

use crate::esi::{ESI_BASE, esi_headers, parse_time};
use crate::net::{self, EsiError};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One colony (a planet with a command center) as of its owner's last visit in game.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Colony {
    pub planet_id: u64,
    /// e.g. "Ostingele V" (EVE names planets after their system).
    pub name: String,
    /// e.g. "Temperate", as the PI data names planet types.
    pub planet_type: String,
    pub system_id: u32,
    /// Command center upgrade level (0–5).
    pub upgrade_level: u8,
    /// Unix seconds of the owner's last visit in game.
    pub last_update: i64,
    pub pins: Vec<Pin>,
}

/// One building on a colony.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub type_id: u32,
    /// The schematic a factory is set to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schematic_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_cycle_start: Option<i64>,
    /// Extractors: when the extraction program ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry_time: Option<i64>,
    /// Extractors: when the program was set up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_time: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor: Option<Extractor>,
    /// What's stored in it (type ID, amount).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contents: Vec<(u32, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Extractor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<u32>,
    /// Seconds.
    #[serde(default)]
    pub cycle_time: u32,
    #[serde(default)]
    pub qty_per_cycle: u32,
    #[serde(default)]
    pub heads: u32,
}

impl Pin {
    /// Seconds of extraction left at `now` (0 once finished); None for anything that isn't a programmed extractor.
    pub fn extract_left(&self, now: i64) -> Option<i64> {
        self.extractor.as_ref()?;
        Some((self.expiry_time? - now).max(0))
    }
}

// ----------------------------------------------------------------------------- reading a colony

/// One factory on a colony, as of the last visit.
#[derive(Clone, Debug, PartialEq)]
pub struct Facility {
    pub kind: crate::pi::Factory,
    /// What its schematic makes (material type ID), if it has one.
    pub makes: Option<u32>,
    /// A cycle was in progress at the last visit. Idle = waiting for inputs, or no schematic set.
    pub active: bool,
}

/// One extractor: what it pulls and how long its program has left.
#[derive(Clone, Debug, PartialEq)]
pub struct Extraction {
    pub product: Option<u32>,
    /// Seconds left at `now` (0 = finished).
    pub left: i64,
    /// Seconds the whole program runs.
    pub total: i64,
}

/// A colony read against the PI game data: the Colonies tab draws this.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub facilities: Vec<Facility>,
    pub extractors: Vec<Extraction>,
    /// m³ stored and m³ room in launchpads and storage, if it has any.
    pub storage: Option<(f64, f64)>,
}

/// Storage counts as full from here (share of room used).
pub const FULL: f64 = 0.9;

impl Status {
    pub fn active(&self) -> usize {
        self.facilities.iter().filter(|f| f.active).count()
    }
    pub fn idle(&self) -> usize {
        self.facilities.len() - self.active()
    }
    pub fn finished(&self) -> usize {
        self.extractors.iter().filter(|e| e.left == 0).count()
    }
    pub fn full(&self) -> f64 {
        self.storage.map_or(0.0, |(used, room)| if room > 0.0 { used / room } else { 0.0 })
    }
    /// Something to sort out: idle factories, a finished extractor or full storage.
    pub fn needs_attention(&self) -> bool {
        self.idle() > 0 || self.finished() > 0 || self.full() >= FULL
    }
    /// Distinct products of the active factories, in building order.
    pub fn making(&self) -> Vec<u32> {
        let mut out: Vec<u32> = Vec::new();
        for m in self.facilities.iter().filter(|f| f.active).filter_map(|f| f.makes) {
            if !out.contains(&m) {
                out.push(m);
            }
        }
        out
    }
}

/// Reads a colony against the PI game data at `now` (Unix seconds). Factories come first, highest
/// tier first, so the lamps read like the chain.
pub fn status(pi: &crate::pi::PiData, c: &Colony, now: i64) -> Status {
    use crate::pi::{Factory, PinKind};
    let mut facilities = Vec::new();
    let mut extractors = Vec::new();
    let (mut used, mut room) = (0.0, 0.0);
    for p in &c.pins {
        let Some(info) = pi.pins.get(&p.type_id) else { continue };
        match info.kind {
            PinKind::Factory(kind) => {
                let s = p.schematic_id.and_then(|id| pi.schematics.iter().find(|s| s.id == id));
                let active = match (s, p.last_cycle_start) {
                    (Some(s), Some(start)) => start + s.cycle as i64 >= c.last_update,
                    _ => false,
                };
                facilities.push(Facility { kind, makes: s.map(|s| s.output), active });
            }
            PinKind::Extractor => {
                if let (Some(left), Some(e)) = (p.extract_left(now), &p.extractor) {
                    let total = p.expiry_time.zip(p.install_time).map_or(left, |(x, i)| (x - i).max(left));
                    extractors.push(Extraction { product: e.product, left, total });
                }
            }
            PinKind::Launchpad | PinKind::Storage => {
                room += info.capacity;
                used += p.contents.iter().map(|(t, n)| pi.materials.get(t).map_or(0.0, |m| m.volume) * *n as f64).sum::<f64>();
            }
            PinKind::CommandCenter => {}
        }
    }
    let rank = |k: Factory| match k {
        Factory::HighTech => 0,
        Factory::Advanced => 1,
        Factory::Basic => 2,
    };
    facilities.sort_by_key(|f| (rank(f.kind), !f.active));
    Status { facilities, extractors, storage: (room > 0.0).then_some((used, room)) }
}

// ----------------------------------------------------------------------------- what colonies make, by item

/// What one character's colonies are doing for one item: factories making it, or extractors
/// pulling it. Drives the live cards in the PI Plans canvas.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemActivity {
    /// Factories on a schematic that makes this item, mid-cycle at the last visit.
    pub active: u32,
    /// Factories on such a schematic, active or not.
    pub set_up: u32,
    /// Extractors pulling this raw material: seconds left on each running one.
    pub extracting: Vec<i64>,
    /// Extractors pulling it whose program has finished.
    pub finished: u32,
    /// One line per colony for the hover: (text, needs attention).
    pub places: Vec<(String, bool)>,
}

impl ItemActivity {
    pub fn running(&self) -> bool {
        self.active > 0 || !self.extracting.is_empty()
    }
    /// Set up for this item, but nothing working on it (idle factories or finished extractors).
    pub fn stalled(&self) -> bool {
        !self.running() && (self.set_up > 0 || self.finished > 0)
    }
}

/// Time left, short: "2d 4h", "5h", "40m".
pub fn short_left(secs: i64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h")
    } else {
        format!("{}m", m.max(1))
    }
}

/// Roughly how many of each item all your colonies make a day: active factories (as of each
/// colony's last visit) × what one makes per hour × 24. The Industry Planner's "Producing ~X/day".
pub fn producing_per_day<'a>(pi: &crate::pi::PiData, colonies: impl IntoIterator<Item = &'a Vec<Colony>>, now: i64) -> HashMap<u32, f64> {
    let mut out: HashMap<u32, f64> = HashMap::new();
    for list in colonies {
        for (item, a) in activity(pi, list, now) {
            if a.active > 0
                && let Some(s) = pi.recipe(item)
            {
                *out.entry(item).or_default() += a.active as f64 * s.out_per_hour() * 24.0;
            }
        }
    }
    out
}

/// Which characters are making each item right now under a PI plan for it: the plan's top card
/// is active (a factory on that character's colonies is mid-cycle making it). The Industry
/// Planner's "Producing now · <name>'s plan". `plans`: product → characters with a plan for it.
pub fn producing_now(
    pi: &crate::pi::PiData,
    colonies: &HashMap<u64, Vec<Colony>>,
    plans: &std::collections::BTreeMap<u32, Vec<(u64, u64, u32)>>,
    now: i64,
) -> HashMap<u32, Vec<u64>> {
    let mut by_char: HashMap<u64, HashMap<u32, ItemActivity>> = HashMap::new();
    let mut out: HashMap<u32, Vec<u64>> = HashMap::new();
    for (product, list) in plans {
        for &(character, _, _) in list {
            let act = by_char.entry(character).or_insert_with(|| activity(pi, colonies.get(&character).map_or(&[][..], |v| v.as_slice()), now));
            if act.get(product).is_some_and(|a| a.active > 0) {
                let who = out.entry(*product).or_default();
                if !who.contains(&character) {
                    who.push(character);
                }
            }
        }
    }
    out
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// For each item, what these colonies (one character's) are doing for it at `now`.
pub fn activity(pi: &crate::pi::PiData, colonies: &[Colony], now: i64) -> HashMap<u32, ItemActivity> {
    use crate::pi::{Factory, PinKind};
    let mut out: HashMap<u32, ItemActivity> = HashMap::new();
    for c in colonies {
        // per item on this colony
        #[derive(Default)]
        struct Here {
            kind: Option<Factory>,
            active: u32,
            idle: u32,
            left: Vec<i64>,
            finished: u32,
        }
        let mut here: std::collections::BTreeMap<u32, Here> = Default::default();
        for p in &c.pins {
            let Some(info) = pi.pins.get(&p.type_id) else { continue };
            match info.kind {
                PinKind::Factory(kind) => {
                    let Some(s) = p.schematic_id.and_then(|id| pi.schematics.iter().find(|s| s.id == id)) else { continue };
                    let active = p.last_cycle_start.is_some_and(|start| start + s.cycle as i64 >= c.last_update);
                    let e = here.entry(s.output).or_default();
                    e.kind = Some(kind);
                    if active { e.active += 1 } else { e.idle += 1 }
                }
                PinKind::Extractor => {
                    if let (Some(left), Some(product)) = (p.extract_left(now), p.extractor.as_ref().and_then(|e| e.product)) {
                        let e = here.entry(product).or_default();
                        if left > 0 { e.left.push(left) } else { e.finished += 1 }
                    }
                }
                _ => {}
            }
        }
        for (item, Here { kind, active, idle, left, finished }) in here {
            let a = out.entry(item).or_default();
            a.active += active;
            a.set_up += active + idle;
            a.extracting.extend(&left);
            a.finished += finished;
            let kind = kind.map_or("", |k| k.label());
            if active > 0 {
                a.places.push((format!("{} · {}, active", c.name, plural(active, &format!("{kind} facility"), &format!("{kind} facilities"))), false));
            }
            if idle > 0 {
                a.places.push((format!("{} · {}, idle", c.name, plural(idle, &format!("{kind} facility"), &format!("{kind} facilities"))), true));
            }
            if let Some(min) = left.iter().min() {
                let n = left.len() as u32;
                a.places.push((format!("{} · {}, {} left", c.name, plural(n, "extractor", "extractors"), short_left(*min)), false));
            }
            if finished > 0 {
                a.places.push((format!("{} · {} finished", c.name, plural(finished, "extractor", "extractors")), true));
            }
        }
    }
    for a in out.values_mut() {
        a.extracting.sort();
    }
    out
}

// ----------------------------------------------------------------------------- ESI

#[derive(Deserialize)]
struct EsiPlanet {
    planet_id: u64,
    #[serde(default)]
    planet_type: String,
    #[serde(default)]
    solar_system_id: u32,
    #[serde(default)]
    upgrade_level: u8,
    #[serde(default)]
    last_update: String,
}

#[derive(Deserialize)]
struct EsiLayout {
    #[serde(default)]
    pins: Vec<EsiPin>,
}

#[derive(Deserialize)]
struct EsiPin {
    type_id: u32,
    #[serde(default)]
    schematic_id: Option<u32>,
    #[serde(default)]
    factory_details: Option<EsiFactory>,
    #[serde(default)]
    last_cycle_start: Option<String>,
    #[serde(default)]
    expiry_time: Option<String>,
    #[serde(default)]
    install_time: Option<String>,
    #[serde(default)]
    extractor_details: Option<EsiExtractor>,
    #[serde(default)]
    contents: Vec<EsiContent>,
}

#[derive(Deserialize)]
struct EsiFactory {
    schematic_id: u32,
}

#[derive(Deserialize)]
struct EsiExtractor {
    #[serde(default)]
    product_type_id: Option<u32>,
    #[serde(default)]
    cycle_time: Option<u32>,
    #[serde(default)]
    qty_per_cycle: Option<u32>,
    #[serde(default)]
    heads: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct EsiContent {
    type_id: u32,
    amount: u64,
}

#[derive(Deserialize)]
struct EsiPlanetName {
    name: String,
}

/// "temperate" → "Temperate".
fn planet_type_name(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn parse_list(text: &str) -> Result<Vec<EsiPlanet>, String> {
    serde_json::from_str(text).map_err(|e| format!("Unexpected colony list from ESI: {e}"))
}

fn parse_layout(text: &str) -> Result<Vec<Pin>, String> {
    let l: EsiLayout = serde_json::from_str(text).map_err(|e| format!("Unexpected colony layout from ESI: {e}"))?;
    let t = |s: &Option<String>| s.as_deref().and_then(parse_time);
    Ok(l.pins
        .into_iter()
        .map(|p| Pin {
            type_id: p.type_id,
            schematic_id: p.schematic_id.or(p.factory_details.map(|f| f.schematic_id)),
            last_cycle_start: t(&p.last_cycle_start),
            expiry_time: t(&p.expiry_time),
            install_time: t(&p.install_time),
            extractor: p.extractor_details.map(|e| Extractor {
                product: e.product_type_id,
                cycle_time: e.cycle_time.unwrap_or(0),
                qty_per_cycle: e.qty_per_cycle.unwrap_or(0),
                heads: e.heads.len() as u32,
            }),
            contents: p.contents.into_iter().map(|c| (c.type_id, c.amount)).collect(),
        })
        .collect())
}

fn get_text(url: &str, bearer: Option<&str>) -> Result<String, EsiError> {
    let mut resp = match bearer {
        Some(b) => net::esi_get(url, &esi_headers(b))?,
        None => net::esi_get(url, &esi_headers("")[1..])?,
    };
    resp.body_mut().read_to_string().map_err(|e| EsiError::Other(net::describe(&e, "EVE's API")))
}

/// Every colony of one character, with its layout. `names` holds planet names already known (from
/// the last sync); new ones are looked up on EVE's public API and added.
pub fn fetch_colonies(character_id: u64, access_token: &str, names: &mut HashMap<u64, String>) -> Result<Vec<Colony>, EsiError> {
    let bearer = format!("Bearer {access_token}");
    let list = parse_list(&get_text(&format!("{ESI_BASE}/characters/{character_id}/planets"), Some(&bearer))?).map_err(EsiError::Other)?;
    let mut out = Vec::new();
    for p in list {
        let layout = get_text(&format!("{ESI_BASE}/characters/{character_id}/planets/{}", p.planet_id), Some(&bearer))?;
        let pins = parse_layout(&layout).map_err(EsiError::Other)?;
        if let std::collections::hash_map::Entry::Vacant(slot) = names.entry(p.planet_id) {
            // a missing name isn't worth failing the sync over: fall back to the ID
            let named = get_text(&format!("{ESI_BASE}/universe/planets/{}", p.planet_id), None)
                .ok()
                .and_then(|t| serde_json::from_str::<EsiPlanetName>(&t).ok());
            if let Some(n) = named {
                slot.insert(n.name);
            }
        }
        out.push(Colony {
            planet_id: p.planet_id,
            name: names.get(&p.planet_id).cloned().unwrap_or_else(|| format!("Planet {}", p.planet_id)),
            planet_type: planet_type_name(&p.planet_type),
            system_id: p.solar_system_id,
            upgrade_level: p.upgrade_level.min(5),
            last_update: parse_time(&p.last_update).unwrap_or(0),
            pins,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

// ----------------------------------------------------------------------------- saved cache

pub fn colonies_path(dir: &Path) -> PathBuf {
    dir.join("colonies.json")
}

/// Colonies from the last sync, by character ID (a cache: a sync rebuilds it, so no set-aside needed).
pub fn load(path: &Path) -> HashMap<u64, Vec<Colony>> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(path: &Path, colonies: &HashMap<u64, Vec<Colony>>) {
    if let Ok(json) = serde_json::to_vec(colonies) {
        let _ = crate::gamedata::atomic_write(path, &json);
    }
}

/// Planet names already known, so a sync only looks up new ones.
pub fn known_names(colonies: &HashMap<u64, Vec<Colony>>) -> HashMap<u64, String> {
    colonies.values().flatten().filter(|c| !c.name.starts_with("Planet ")).map(|c| (c.planet_id, c.name.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_colony_list_and_layout() {
        let list = parse_list(
            r#"[{"last_update":"2026-12-01T18:00:00Z","num_pins":9,"owner_id":1,"planet_id":40001234,"planet_type":"temperate","solar_system_id":30000142,"upgrade_level":5}]"#,
        )
        .unwrap();
        assert_eq!((list[0].planet_id, planet_type_name(&list[0].planet_type), list[0].upgrade_level), (40001234, "Temperate".to_string(), 5));
        let pins = parse_layout(
            r#"{"links":[],"routes":[],"pins":[
              {"pin_id":1,"type_id":2848,"latitude":0.1,"longitude":0.2,"install_time":"2026-12-01T18:00:00Z","expiry_time":"2026-12-04T18:00:00Z",
               "last_cycle_start":"2026-12-01T18:00:00Z","extractor_details":{"cycle_time":1800,"head_radius":0.01,"heads":[{"head_id":0,"latitude":0,"longitude":0},{"head_id":1,"latitude":0,"longitude":0}],"product_type_id":2267,"qty_per_cycle":6000}},
              {"pin_id":2,"type_id":2470,"latitude":0,"longitude":0,"schematic_id":121,"last_cycle_start":"2026-12-01T17:45:00Z"},
              {"pin_id":3,"type_id":2472,"latitude":0,"longitude":0,"factory_details":{"schematic_id":73}},
              {"pin_id":4,"type_id":2544,"latitude":0,"longitude":0,"contents":[{"type_id":2398,"amount":1200}]}]}"#,
        )
        .unwrap();
        let e = pins[0].extractor.as_ref().unwrap();
        assert_eq!((e.product, e.cycle_time, e.qty_per_cycle, e.heads), (Some(2267), 1800, 6000, 2));
        let start = parse_time("2026-12-01T18:00:00Z").unwrap();
        assert_eq!(pins[0].extract_left(start), Some(3 * 86400));
        assert_eq!(pins[0].extract_left(start + 4 * 86400), Some(0), "finished");
        assert_eq!(pins[1].schematic_id, Some(121));
        assert_eq!(pins[2].schematic_id, Some(73), "from factory_details");
        assert_eq!(pins[1].extract_left(start), None, "not an extractor");
        assert_eq!(pins[3].contents, [(2398, 1200)]);
        assert!(parse_layout("{\"pins\":\"nope\"}").is_err());
    }

    #[test]
    fn reads_a_colony_against_the_game_data() {
        let pi = crate::pi::tests::sample();
        let visit = 1_000_000;
        let pin =
            |type_id: u32, schematic: Option<u32>, start: Option<i64>| Pin { type_id, schematic_id: schematic, last_cycle_start: start, ..Default::default() };
        let c = Colony {
            last_update: visit,
            pins: vec![
                pin(2470, Some(121), Some(visit - 600)),  // basic, 30 min cycle, mid-cycle: active
                pin(2470, Some(121), Some(visit - 7200)), // finished a cycle long ago: idle
                pin(2472, Some(73), Some(visit - 3599)),  // advanced, 1 h cycle: active
                pin(2470, None, None),                    // no schematic: idle
                Pin {
                    type_id: 2848,
                    install_time: Some(visit - 86400),
                    expiry_time: Some(visit + 2 * 86400),
                    extractor: Some(Extractor { product: Some(2267), ..Default::default() }),
                    ..Default::default()
                },
                Pin { type_id: 2544, contents: vec![(2398, 25_000)], ..Default::default() }, // 25,000 × 0.38 m³ in a 10,000 m³ launchpad
                pin(2524, None, None),
                pin(99999, None, None), // unknown building: skipped
            ],
            ..Default::default()
        };
        let s = status(&pi, &c, visit);
        assert_eq!((s.facilities.len(), s.active(), s.idle()), (4, 2, 2));
        assert_eq!(s.facilities[0], Facility { kind: crate::pi::Factory::Advanced, makes: Some(3689), active: true }, "advanced first");
        assert_eq!(s.making(), [3689, 2398]);
        assert_eq!(s.extractors, [Extraction { product: Some(2267), left: 2 * 86400, total: 3 * 86400 }]);
        assert!((s.full() - 0.95).abs() < 1e-9);
        assert!(s.needs_attention());
        let later = status(&pi, &c, visit + 3 * 86400);
        assert_eq!(later.finished(), 1, "extractors count down from now");
        let calm = Colony { pins: c.pins[..1].to_vec(), ..c.clone() };
        assert!(!status(&pi, &calm, visit).needs_attention());
    }

    #[test]
    fn what_colonies_make_by_item() {
        let pi = crate::pi::tests::sample();
        let visit = 1_000_000;
        let pin = |type_id: u32, schematic: Option<u32>, start: Option<i64>| Pin { type_id, schematic_id: schematic, last_cycle_start: start, ..Default::default() };
        let ext = |product: u32, left: i64| Pin {
            type_id: 2848,
            install_time: Some(visit - 86400),
            expiry_time: Some(visit + left),
            extractor: Some(Extractor { product: Some(product), ..Default::default() }),
            ..Default::default()
        };
        let a = Colony {
            name: "Aere I".into(),
            last_update: visit,
            pins: vec![pin(2470, Some(121), Some(visit - 600)), pin(2470, Some(121), Some(visit - 600)), pin(2472, Some(73), Some(visit - 9000)), ext(2267, 3600), ext(2267, 7200)],
            ..Default::default()
        };
        let b = Colony { name: "Aere III".into(), last_update: visit, pins: vec![pin(2470, Some(121), None), ext(2270, -10)], ..Default::default() };
        let act = activity(&pi, &[a, b], visit);
        let reactive = &act[&2398]; // Reactive Metals (schematic 121): 2 active on Aere I, 1 idle on Aere III
        assert_eq!((reactive.active, reactive.set_up), (2, 3));
        assert!(reactive.running() && !reactive.stalled());
        assert_eq!(reactive.places, [("Aere I · 2 basic facilities, active".to_string(), false), ("Aere III · 1 basic facility, idle".to_string(), true)]);
        let mech = &act[&3689]; // Mechanical Parts: set up but idle
        assert!(mech.stalled());
        assert_eq!(act[&2267].extracting, [3600, 7200], "Base Metals: two extractors running, soonest first");
        assert_eq!(act[&2267].places[0].0, "Aere I · 2 extractors, 1h left");
        let noble = &act[&2270];
        assert_eq!((noble.finished, noble.stalled()), (1, true), "Noble Metals: extractor finished");
        assert!(!act.contains_key(&9848), "nothing makes Robotics");
    }

    #[test]
    fn producing_per_day_and_now() {
        let pi = crate::pi::tests::sample();
        let visit = 1_000_000;
        let pin = |type_id: u32, schematic: u32, active: bool| Pin {
            type_id,
            schematic_id: Some(schematic),
            last_cycle_start: Some(if active { visit - 60 } else { visit - 99_999 }),
            ..Default::default()
        };
        let colony = |pins: Vec<Pin>| Colony { name: "Aere I".into(), last_update: visit, pins, ..Default::default() };
        let mut all: HashMap<u64, Vec<Colony>> = HashMap::new();
        all.insert(1, vec![colony(vec![pin(2470, 121, true), pin(2470, 121, true), pin(2472, 97, false)])]); // Reactive Metals ×2; Robotics idle
        all.insert(2, vec![colony(vec![pin(2470, 121, true), pin(2472, 97, true)])]); // Reactive Metals; Robotics active
        let day = producing_per_day(&pi, all.values(), visit);
        assert_eq!(day[&2398], 3.0 * 40.0 * 24.0, "three basic facilities, 40 an hour each");
        assert_eq!(day[&9848], 3.0 * 24.0, "only the active Robotics factory counts");
        let mut plans = std::collections::BTreeMap::new();
        plans.insert(9848u32, vec![(1u64, 10u64, 3u32), (2, 11, 3)]); // both characters plan Robotics
        plans.insert(2398, vec![(3, 12, 40)]); // a character with no colonies
        let now = producing_now(&pi, &all, &plans, visit);
        assert_eq!(now.get(&9848), Some(&vec![2]), "only character 2's Robotics is running");
        assert!(!now.contains_key(&2398), "a plan without a running colony isn't producing");
    }

    #[test]
    fn colonies_round_trip_and_names() {
        let dir = std::env::temp_dir().join(format!("tetherworks-test-colonies-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut all = HashMap::new();
        all.insert(
            7u64,
            vec![Colony { planet_id: 1, name: "Jita IV".into(), ..Default::default() }, Colony { planet_id: 2, name: "Planet 2".into(), ..Default::default() }],
        );
        save(&colonies_path(&dir), &all);
        assert_eq!(load(&colonies_path(&dir)), all);
        let names = known_names(&all);
        assert_eq!(names.get(&1).map(String::as_str), Some("Jita IV"));
        assert!(!names.contains_key(&2), "placeholder names are looked up again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
