//! EVE's map, as far as the PI tool's Locations tab needs it: every k-space and wormhole system
//! (name, security or wormhole class, region) and its planets (number, type). Built from the game
//! data (`mapSolarSystems`, `mapPlanets`, `mapConstellations`, `mapRegions`) and saved as `map.json`.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const MAP_FILE: &str = "map.json";

/// Wormhole space starts here; Abyssal and other special space (no PI) from `SPACE_END` on is left out.
const WSPACE_START: u32 = 31_000_000;
const SPACE_END: u32 = 32_000_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Map {
    /// K-space and wormhole systems that have planets, sorted by name.
    pub systems: Vec<System>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct System {
    pub id: u32,
    pub name: String,
    /// True security status (−1 … 1); see [`shown_security`] for what EVE displays.
    pub security: f32,
    pub region: String,
    /// Wormhole systems: their class (1–6 = C1–C6, 12 Thera, 13 shattered, 14–18 Drifter). None in k-space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<u8>,
    /// In orbit order.
    pub planets: Vec<Planet>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Planet {
    pub id: u32,
    /// Its number in the system (1 = innermost).
    pub index: u8,
    /// Planet type as the PI data names it, e.g. "Barren".
    pub kind: String,
    /// The rare planets with a name of their own; others are "<system> <roman number>".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unique_name: String,
}

/// Security band, as EVE groups systems.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Band {
    High,
    Low,
    Null,
    Wormhole,
}

impl Band {
    pub const ALL: [Band; 4] = [Band::High, Band::Low, Band::Null, Band::Wormhole];
    pub fn label(self) -> &'static str {
        match self {
            Band::High => "High",
            Band::Low => "Low",
            Band::Null => "Null",
            Band::Wormhole => "W-space",
        }
    }
}

/// "C3", "Thera", "Shattered", "Drifter".
pub fn class_name(c: u8) -> String {
    match c {
        12 => "Thera".into(),
        13 => "Shattered".into(),
        14..=18 => "Drifter".into(),
        0 => "W-space".into(),
        _ => format!("C{c}"),
    }
}

/// Security as EVE shows it: one decimal, except that anything just above 0.0 shows as 0.1.
pub fn shown_security(s: f32) -> f32 {
    if s > 0.0 && s < 0.05 { 0.1 } else { (s * 10.0).round() / 10.0 }
}

pub fn band(s: f32) -> Band {
    let shown = shown_security(s);
    if shown >= 0.5 {
        Band::High
    } else if shown > 0.0 {
        Band::Low
    } else {
        Band::Null
    }
}

pub fn roman(n: u8) -> String {
    const R: [(u8, &str); 6] = [(50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV")];
    let mut n = n;
    let mut out = String::new();
    for (v, s) in R {
        while n >= v {
            out.push_str(s);
            n -= v;
        }
    }
    out.push_str(&"I".repeat(n as usize));
    out
}

impl System {
    pub fn band(&self) -> Band {
        if self.class.is_some() { Band::Wormhole } else { band(self.security) }
    }

    /// What to show beside the name: security ("0.6") in k-space, the class ("C3") in wormholes.
    pub fn label(&self) -> String {
        match self.class {
            Some(c) => class_name(c),
            None => format!("{:.1}", shown_security(self.security)),
        }
    }

    pub fn planet_name(&self, p: &Planet) -> String {
        if p.unique_name.is_empty() { format!("{} {}", self.name, roman(p.index)) } else { p.unique_name.clone() }
    }
}

impl Map {
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(dir.join(MAP_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    pub fn system(&self, id: u32) -> Option<&System> {
        self.systems.iter().find(|s| s.id == id)
    }

    /// Systems whose name starts with `query` (then ones that contain it), in the given bands, up to `max`.
    pub fn search(&self, query: &str, bands: &[Band], max: usize) -> Vec<&System> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let ok = |s: &&System| bands.contains(&s.band());
        let starts = self.systems.iter().filter(ok).filter(|s| s.name.to_lowercase().starts_with(&q));
        let contains = self.systems.iter().filter(ok).filter(|s| {
            let n = s.name.to_lowercase();
            !n.starts_with(&q) && n.contains(&q)
        });
        starts.chain(contains).take(max).collect()
    }
}

/// Keeps the old map if the new one looks broken (rule 2: never replace good data with a partial build).
pub fn check_new(new: &Map, current: &Map) -> Result<(), String> {
    let (n, c) = (new.systems.len(), current.systems.len());
    if n == 0 && c == 0 {
        return Ok(()); // nothing either way (e.g. a local SDE zip without map files)
    }
    if n == 0 || (n as f64) < c as f64 * 0.8 {
        return Err(format!("The new map looks incomplete ({n} systems, you have {c}), so it was kept as it was."));
    }
    Ok(())
}

// ----------------------------------------------------------------------------- building from the SDE

/// One row of `mapSolarSystems.jsonl` (only what's needed).
#[derive(Deserialize)]
#[allow(non_snake_case)]
pub struct SystemRow {
    pub _key: u32,
    pub name: Option<crate::gamedata::Name>,
    #[serde(default)]
    pub regionID: u32,
    #[serde(default)]
    pub constellationID: u32,
    #[serde(default)]
    pub securityStatus: f32,
    #[serde(default)]
    pub wormholeClassID: Option<u8>,
}

/// A region or constellation: its name and wormhole class, if any.
#[derive(Clone, Debug, Default)]
pub struct Area {
    pub name: String,
    pub class: Option<u8>,
}

/// One row of `mapPlanets.jsonl` (only what's needed).
#[derive(Deserialize)]
#[allow(non_snake_case)]
pub struct PlanetRow {
    pub _key: u32,
    pub solarSystemID: u32,
    #[serde(default)]
    pub celestialIndex: u8,
    pub typeID: u32,
    #[serde(default)]
    pub uniqueName: Option<crate::gamedata::Name>,
}

/// Builds the map. `regions` and `constellations`: ID → name and wormhole class; `type_name`: a type's
/// name (planets are "Planet (Barren)" …).
pub fn build(
    systems: Vec<SystemRow>,
    planets: Vec<PlanetRow>,
    regions: &std::collections::HashMap<u32, Area>,
    constellations: &std::collections::HashMap<u32, Area>,
    type_name: impl Fn(u32) -> Option<String>,
) -> Map {
    let mut out: std::collections::HashMap<u32, System> = systems
        .into_iter()
        .filter(|s| s._key < SPACE_END)
        .map(|s| {
            let region = regions.get(&s.regionID);
            // a wormhole system's class: its own, else its constellation's, else its region's (0 if none says)
            let wormhole = s._key >= WSPACE_START;
            let class = wormhole.then(|| {
                s.wormholeClassID.or(constellations.get(&s.constellationID).and_then(|c| c.class)).or(region.and_then(|r| r.class)).unwrap_or(0)
            });
            let sys = System {
                id: s._key,
                name: s.name.map(crate::gamedata::Name::en).unwrap_or_default(),
                security: s.securityStatus,
                region: region.map(|r| r.name.clone()).unwrap_or_default(),
                class,
                planets: Vec::new(),
            };
            (s._key, sys)
        })
        .collect();
    for p in planets {
        let Some(sys) = out.get_mut(&p.solarSystemID) else { continue };
        let kind = type_name(p.typeID).and_then(|n| n.strip_prefix("Planet (")?.strip_suffix(')').map(str::to_string));
        let Some(kind) = kind else { continue };
        sys.planets.push(Planet { id: p._key, index: p.celestialIndex, kind, unique_name: p.uniqueName.map(crate::gamedata::Name::en).unwrap_or_default() });
    }
    let mut systems: Vec<System> = out.into_values().filter(|s| !s.planets.is_empty() && !s.name.is_empty()).collect();
    for s in &mut systems {
        s.planets.sort_by_key(|p| (p.index, p.id));
    }
    systems.sort_by_key(|s| s.name.to_lowercase());
    Map { systems }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;

    pub fn sample() -> Map {
        let sys = |key: u32, name: &str, region: u32, sec: f32| SystemRow {
            _key: key,
            name: Some(crate::gamedata::Name::Plain(name.into())),
            regionID: region,
            constellationID: if key == 31000006 { 21000002 } else { 0 },
            securityStatus: sec,
            wormholeClassID: (key == 31000005).then_some(12),
        };
        let planet = |key: u32, system: u32, index: u8, type_id: u32| PlanetRow {
            _key: key,
            solarSystemID: system,
            celestialIndex: index,
            typeID: type_id,
            uniqueName: None,
        };
        let area = |name: &str, class: Option<u8>| Area { name: name.into(), class };
        let regions: HashMap<u32, Area> = [
            (10000032, area("Sinq Laison", None)),
            (10000002, area("The Forge", None)),
            (11000001, area("A-R00001", Some(1))),
            (11000003, area("B-R00003", Some(4))),
        ]
        .into();
        let constellations: HashMap<u32, Area> = [(21000002, area("B-C00002", Some(5)))].into();
        let types: HashMap<u32, &str> =
            [(2016, "Planet (Barren)"), (13, "Planet (Gas)"), (2015, "Planet (Lava)"), (11, "Planet (Temperate)"), (2063, "Planet (Plasma)")].into();
        build(
            vec![
                sys(30003490, "Aere", 10000032, 0.62),
                sys(30000142, "Jita", 10000002, 0.946),
                sys(30003491, "Hulmate", 10000032, 0.04), // shows as 0.1: low-sec
                sys(30001000, "EC-P8R", 10000002, -0.21),
                sys(30009999, "Empty", 10000002, 0.5),    // no planets: left out
                sys(31000005, "Thera", 11000001, -1.0),   // class on the system itself
                sys(31000006, "J100001", 11000003, -1.0), // class from its constellation (C5), not its region (C4)
                sys(31000007, "J100002", 11000001, -1.0), // class from its region (C1)
                sys(32000001, "AD001", 12000001, -1.0),   // Abyssal: left out
            ],
            vec![
                planet(40221003, 30003490, 3, 2016),
                planet(40221001, 30003490, 1, 2016),
                planet(40221007, 30003490, 7, 13),
                planet(40221002, 30003490, 2, 2015),
                planet(40009000, 30000142, 4, 11),
                planet(40009001, 30003491, 1, 2063),
                planet(40009002, 30001000, 1, 13),
                planet(40009003, 30001000, 2, 99999), // not a planet type: skipped
                planet(40500000, 31000005, 1, 2016),
                planet(40500001, 31000006, 1, 2016),
                planet(40500002, 31000007, 1, 2016),
                planet(40600000, 32000001, 1, 2016),
            ],
            &regions,
            &constellations,
            |id| types.get(&id).map(|s| s.to_string()),
        )
    }

    #[test]
    fn builds_systems_with_planets() {
        let m = sample();
        let names: Vec<&str> = m.systems.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Aere", "EC-P8R", "Hulmate", "J100001", "J100002", "Jita", "Thera"], "sorted; no empty, Abyssal or planetless systems");
        let find = |n: &str| m.systems.iter().find(|s| s.name == n).unwrap();
        assert_eq!((find("Thera").class, find("J100001").class, find("J100002").class, find("Jita").class), (Some(12), Some(5), Some(1), None));
        assert_eq!((find("Thera").label(), find("J100001").label(), find("Jita").label()), ("Thera".to_string(), "C5".to_string(), "0.9".to_string()));
        let aere = &m.systems[0];
        assert_eq!(aere.region, "Sinq Laison");
        let kinds: Vec<(u8, &str)> = aere.planets.iter().map(|p| (p.index, p.kind.as_str())).collect();
        assert_eq!(kinds, [(1, "Barren"), (2, "Lava"), (3, "Barren"), (7, "Gas")], "in orbit order");
        assert_eq!(aere.planet_name(&aere.planets[3]), "Aere VII");
        assert_eq!(m.system(30001000).unwrap().planets.len(), 1);
    }

    #[test]
    fn security_and_search() {
        assert_eq!((shown_security(0.946), shown_security(0.04), shown_security(0.449), shown_security(-0.21)), (0.9, 0.1, 0.4, -0.2));
        assert_eq!((band(0.62), band(0.45), band(0.04), band(0.0), band(-0.5)), (Band::High, Band::High, Band::Low, Band::Null, Band::Null));
        let m = sample();
        let names = |q: &str, b: &[Band]| m.search(q, b, 8).iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("a", &Band::ALL), ["Aere", "Hulmate", "Jita", "Thera"], "starts-with first, then contains");
        assert_eq!(names("a", &[Band::High]), ["Aere", "Jita"]);
        assert_eq!(names("j", &[Band::Wormhole]), ["J100001", "J100002"], "wormholes by their own toggle, not by security");
        assert_eq!((class_name(3), class_name(13), class_name(15)), ("C3".to_string(), "Shattered".to_string(), "Drifter".to_string()));
        assert_eq!(names("ec", &[Band::Null]), ["EC-P8R"]);
        assert!(names("  ", &Band::ALL).is_empty());
        assert_eq!((roman(1), roman(4), roman(9), roman(14)), ("I".into(), "IV".into(), "IX".into(), "XIV".into()));
    }

    #[test]
    fn keeps_the_old_map_when_the_new_looks_broken() {
        let m = sample();
        assert!(check_new(&m, &Map::default()).is_ok());
        assert!(check_new(&Map::default(), &m).is_err());
        assert!(check_new(&Map::default(), &Map::default()).is_ok());
        let mut fewer = m.clone();
        fewer.systems.truncate(2);
        assert!(check_new(&fewer, &m).is_err(), "lost half the systems");
    }
}
