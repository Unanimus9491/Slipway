//! "My blueprints": every blueprint you own that the planner can build with, grouped per
//! blueprint (one row per original you hold, and per group of identical copies), with filters.

use crate::plan::{BpKind, BpOption, Ownership};
use tetherworks_core::gamedata::Entry;
use tetherworks_core::recipes::Recipes;
use std::collections::{BTreeSet, HashMap};

/// One blueprint type you own, and each original / copy group of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub blueprint: u32,
    pub product: u32,
    /// The blueprint's name ("Strip Miner I Blueprint").
    pub name: String,
    pub product_name: String,
    /// The product's item group ("Exhumer"), shown after "Makes …"; empty when unknown.
    pub item_group: String,
    /// Lower-case name, product, tab, category, group, tech and market path, for the search.
    pub haystack: String,
    pub rows: Vec<BpOption>,
}

/// Which rows the list shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub search: String,
    /// None = originals and copies.
    pub kind: Option<BpKind>,
    pub character: Option<String>,
    pub busy_only: bool,
    pub sort: Sort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    Name,
    /// Best ME, then TE, first.
    Research,
    /// Most copy runs left first.
    Runs,
}

/// Every owned blueprint with a recipe, by name. `entries` supply blueprint names (else
/// "<product> Blueprint") and the groups the search matches.
pub fn groups(recipes: &Recipes, own: &Ownership, entries: &[Entry]) -> Vec<Group> {
    let by_id: HashMap<u32, &Entry> = entries.iter().map(|e| (e.id, e)).collect();
    let ids: BTreeSet<u32> = own.details.keys().chain(own.originals.keys()).chain(own.copies.keys()).copied().collect();
    let mut out: Vec<Group> = ids
        .into_iter()
        .filter_map(|bp| {
            let r = recipes.for_blueprint(bp)?;
            let rows = own.options(bp);
            if rows.is_empty() {
                return None;
            }
            let product_name = recipes.name(r.product_id).to_string();
            let e = by_id.get(&bp);
            let name = e.map_or_else(|| format!("{product_name} Blueprint"), |e| e.name.clone());
            let mut words = vec![name.as_str(), product_name.as_str()];
            if let Some(e) = e {
                words.extend([e.tab.as_str(), e.category.as_str(), e.group.as_str(), e.tech.as_str()]);
                words.extend(e.market_path.iter().map(String::as_str));
            }
            let haystack = words.join(" \u{1f} ").to_lowercase();
            let item_group = e.map(|e| e.group.clone()).unwrap_or_default();
            Some(Group { blueprint: bp, product: r.product_id, name, product_name, item_group, haystack, rows })
        })
        .collect();
    out.sort_by_key(|g| g.name.to_lowercase());
    out
}

/// The groups and rows that pass `f`, sorted. `busy(bp, row)` says whether a row's blueprint is in
/// a running job.
pub fn filtered(all: &[Group], f: &Filter, busy: impl Fn(u32, &BpOption) -> bool) -> Vec<Group> {
    // Every word must appear somewhere in the name or groups ("mining frigate").
    let q = f.search.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut out: Vec<Group> = all
        .iter()
        .filter(|g| words.iter().all(|w| g.haystack.contains(w)))
        .filter_map(|g| {
            let rows: Vec<BpOption> = g
                .rows
                .iter()
                .filter(|r| f.kind.is_none_or(|k| r.kind == k))
                .filter(|r| f.character.as_ref().is_none_or(|c| &r.character == c))
                .filter(|r| !f.busy_only || busy(g.blueprint, r))
                .cloned()
                .collect();
            (!rows.is_empty()).then(|| Group { rows, ..g.clone() })
        })
        .collect();
    let best = |g: &Group| g.rows.iter().map(|r| (r.me, r.te)).max().unwrap_or((0, 0));
    let runs = |g: &Group| g.rows.iter().map(|r| r.runs.unwrap_or(0)).sum::<u64>();
    match f.sort {
        Sort::Name => {}
        Sort::Research => out.sort_by_key(|g| std::cmp::Reverse(best(g))),
        Sort::Runs => out.sort_by_key(|g| std::cmp::Reverse(runs(g))),
    }
    out
}

/// Characters holding any of these blueprints, for the filter dropdown.
pub fn characters(all: &[Group]) -> Vec<String> {
    let set: BTreeSet<&str> = all.iter().flat_map(|g| g.rows.iter().map(|r| r.character.as_str())).collect();
    set.into_iter().map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetherworks_core::esi::{SyncedCopy, SyncedOriginal};
    use tetherworks_core::recipes::{Activity, Item, Recipe};

    fn recipes() -> Recipes {
        let r = |bp, product| Recipe {
            blueprint_id: bp,
            activity: Activity::Manufacturing,
            product_id: product,
            product_qty: 1,
            time: 60,
            materials: vec![(34, 1)],
        };
        let mut items = HashMap::new();
        for (id, name) in [(101, "Strip Miner I"), (201, "Miner Component"), (34, "Tritanium")] {
            items.insert(id, Item { name: name.into(), ..Default::default() });
        }
        Recipes::new(vec![r(1001, 101), r(2001, 201)], items)
    }

    #[test]
    fn groups_and_filters() {
        let o = HashMap::from([(9999, (1, 2))]); // no recipe: left out
        let d = HashMap::from([(1001, vec![SyncedOriginal { character: "Main".into(), me: 10, te: 20, count: 1 }])]);
        let c = HashMap::from([
            (1001, vec![SyncedCopy { character: "Alt".into(), me: 10, te: 20, runs: 50, count: 1 }]),
            (2001, vec![SyncedCopy { character: "Alt".into(), me: 8, te: 16, runs: 20, count: 3 }]),
        ]);
        let own = Ownership { originals: &o, copies: &c, details: &d };
        let all = groups(&recipes(), &own, &[]);
        assert_eq!(all.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), vec!["Miner Component Blueprint", "Strip Miner I Blueprint"]);
        assert_eq!(all[1].rows.len(), 2);
        assert_eq!(characters(&all), vec!["Alt", "Main"]);
        let none = |_: u32, _: &BpOption| false;
        let f = Filter { kind: Some(BpKind::Bpo), ..Default::default() };
        let v = filtered(&all, &f, none);
        assert_eq!((v.len(), v[0].rows.len()), (1, 1));
        let f = Filter { search: "component".into(), ..Default::default() };
        assert_eq!(filtered(&all, &f, none).len(), 1);
        let f = Filter { search: "  ".into(), ..Default::default() };
        assert_eq!(filtered(&all, &f, none).len(), 2);
        let f = Filter { sort: Sort::Runs, ..Default::default() };
        assert_eq!(filtered(&all, &f, none)[0].blueprint, 2001, "60 runs beats 50");
        let f = Filter { busy_only: true, ..Default::default() };
        assert_eq!(filtered(&all, &f, |bp, r| bp == 1001 && r.character == "Main")[0].rows.len(), 1);
    }

    #[test]
    fn searching_by_group() {
        let d = HashMap::from([(1001, vec![SyncedOriginal { character: "Main".into(), me: 10, te: 20, count: 1 }])]);
        let c = HashMap::from([(2001, vec![SyncedCopy { character: "Alt".into(), me: 8, te: 16, runs: 20, count: 3 }])]);
        let o = HashMap::new();
        let own = Ownership { originals: &o, copies: &c, details: &d };
        let e = |id, name: &str, tab: &str, group: &str, path: &[&str]| Entry {
            id,
            name: name.into(),
            product_id: 0,
            product_name: String::new(),
            tab: tab.into(),
            category: String::new(),
            group: group.into(),
            tech: "Tech I".into(),
            market: true,
            kind: "manufacturing".into(),
            researchable: true,
            market_path: path.iter().map(|s| s.to_string()).collect(),
            section: String::new(),
        };
        let entries = [
            e(1001, "Strip Miner I Blueprint", "Modules", "Strip Miner", &["Ship Equipment", "Mining Equipment"]),
            e(2001, "Venture Blueprint", "Ships", "Frigate", &["Ships", "Mining Frigates"]),
        ];
        let all = groups(&recipes(), &own, &entries);
        assert_eq!(all[1].item_group, "Frigate");
        let none = |_: u32, _: &BpOption| false;
        let hits = |q: &str| filtered(&all, &Filter { search: q.into(), ..Default::default() }, none).iter().map(|g| g.blueprint).collect::<Vec<_>>();
        assert_eq!(hits("mining"), vec![1001, 2001]);
        assert_eq!(hits("Ship"), vec![1001, 2001], "Ship Equipment and Ships");
        assert_eq!(hits("ships"), vec![2001]);
        assert_eq!(hits("mining frigate"), vec![2001]);
        assert_eq!(hits("modules strip"), vec![1001]);
        assert_eq!(hits("frigate modules"), Vec::<u32>::new());
    }
}
