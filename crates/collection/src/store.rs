//! The user's blueprint collection (`collection.json`): ownership, quantity, ME/TE,
//! favourites, ignores and notes, plus CSV export. Same file format as the Python version.

use tetherworks_core::esi::Owned;
use tetherworks_core::gamedata::{Entry, ME_MAX, TE_MAX, atomic_write};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

// ----------------------------------------------------------------------------- collection
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    #[serde(skip_serializing_if = "is_false")]
    pub owned: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub qty: u32,
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub me: u8,
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub te: u8,
    #[serde(skip_serializing_if = "is_false")]
    pub fav: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub ignored: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Owned/qty/ME/TE came from an EVE character sync (and will be updated by the next one).
    #[serde(skip_serializing_if = "is_false")]
    pub synced: bool,
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &u32) -> bool {
    *n == 0
}
fn is_zero_u8(n: &u8) -> bool {
    *n == 0
}

impl State {
    pub fn fully_researched(&self) -> bool {
        self.owned && self.me >= ME_MAX && self.te >= TE_MAX
    }
}

pub enum Edit {
    Owned(bool),
    Qty(u32),
    Me(u8),
    Te(u8),
    MaxResearch,
    ResetResearch,
    Fav(bool),
    Ignored(bool),
    Notes(String),
}

pub struct Collection {
    path: PathBuf,
    /// Keyed by blueprint type ID (written as strings in JSON, as before).
    pub states: BTreeMap<u32, State>,
    default: State,
    dirty_since: Option<Instant>,
    /// Bumped on every change, so views can tell when to refresh.
    pub revision: u64,
}

impl Collection {
    pub fn load(path: PathBuf) -> Self {
        let mut states = BTreeMap::new();
        if let Ok(text) = fs::read_to_string(&path) {
            match serde_json::from_str(&text) {
                Ok(s) => states = s,
                Err(_) => {
                    let _ = fs::copy(&path, path.with_extension("corrupt.json"));
                }
            }
        }
        Self { path, states, default: State::default(), dirty_since: None, revision: 0 }
    }

    pub fn get(&self, id: u32) -> &State {
        self.states.get(&id).unwrap_or(&self.default)
    }

    pub fn edit(&mut self, id: u32, edit: Edit) {
        let mut s = self.get(id).clone();
        match edit {
            Edit::Owned(v) => {
                s.owned = v;
                if v && s.qty < 1 {
                    s.qty = 1;
                }
                if !v {
                    s.qty = 0;
                }
            }
            Edit::Qty(q) => {
                s.qty = q;
                s.owned = q > 0;
            }
            Edit::Me(v) => s.me = v,
            Edit::Te(v) => s.te = v,
            Edit::MaxResearch => {
                s.owned = true;
                s.qty = s.qty.max(1);
                s.me = ME_MAX;
                s.te = TE_MAX;
            }
            Edit::ResetResearch => {
                s.me = 0;
                s.te = 0;
            }
            Edit::Fav(v) => s.fav = v,
            Edit::Ignored(v) => s.ignored = v,
            Edit::Notes(n) => s.notes = n,
        }
        if !s.owned {
            s.me = 0;
            s.te = 0;
            s.synced = false;
        }
        s.me = s.me.min(ME_MAX);
        s.te = s.te.min(TE_MAX);
        if s == State::default() {
            self.states.remove(&id);
        } else {
            self.states.insert(id, s);
        }
        self.revision += 1;
        self.dirty_since.get_or_insert_with(Instant::now);
    }

    /// Apply blueprint originals read from EVE. Synced data wins for what EVE reports;
    /// anything a previous sync marked owned that's no longer there is marked missing.
    /// Manually ticked blueprints, favourites, notes and ignores are left alone.
    /// Returns (newly owned, updated, no longer owned).
    /// `keep`: blueprint types EVE didn't list because they're in a research or copy job.
    pub fn apply_sync(
        &mut self,
        owned: &HashMap<u32, Owned>,
        keep: &std::collections::HashSet<u32>,
    ) -> (usize, usize, usize) {
        let (mut added, mut changed, mut removed) = (0, 0, 0);
        for (id, o) in owned {
            let old = self.get(*id).clone();
            let mut s = old.clone();
            s.owned = true;
            s.qty = o.qty.max(1);
            s.me = o.me.min(ME_MAX);
            s.te = o.te.min(TE_MAX);
            s.synced = true;
            if s != old {
                if old.owned { changed += 1 } else { added += 1 }
                self.states.insert(*id, s);
            }
        }
        let gone: Vec<u32> =
            self.states
            .iter()
            .filter(|(id, s)| s.synced && !owned.contains_key(id) && !keep.contains(id))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some(s) = self.states.get_mut(&id) {
                s.owned = false;
                s.qty = 0;
                s.me = 0;
                s.te = 0;
                s.synced = false;
                removed += 1;
                if *s == State::default() {
                    self.states.remove(&id);
                }
            }
        }
        self.revision += 1;
        self.dirty_since.get_or_insert_with(Instant::now);
        (added, changed, removed)
    }

    pub fn replace_all(&mut self, states: BTreeMap<u32, State>) {
        self.states = states;
        self.revision += 1;
        self.save();
    }

    pub fn save(&mut self) {
        if let Ok(json) = serde_json::to_vec_pretty(&self.states) {
            let _ = atomic_write(&self.path, &json);
        }
        self.dirty_since = None;
    }

    /// Save a little after the last change, so rapid clicking doesn't hammer the disk.
    pub fn save_if_due(&mut self) {
        if self.dirty_since.is_some_and(|t| t.elapsed().as_millis() > 400) {
            self.save();
        }
    }

    pub fn has_unsaved(&self) -> bool {
        self.dirty_since.is_some()
    }
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn export_csv(path: &Path, entries: &[Entry], coll: &Collection) -> std::io::Result<()> {
    let mut out = String::from(
        "Blueprint,Type ID,Product,Tab,Group,Tech,Market listed,Owned,Quantity,ME,TE,Favourite,Ignored,Notes\r\n",
    );
    for e in entries {
        let s = coll.get(e.id);
        let row = [
            csv_field(&e.name),
            e.id.to_string(),
            csv_field(&e.product_name),
            csv_field(&e.tab),
            csv_field(&e.group),
            csv_field(&e.tech),
            e.market.to_string(),
            s.owned.to_string(),
            s.qty.to_string(),
            s.me.to_string(),
            s.te.to_string(),
            s.fav.to_string(),
            s.ignored.to_string(),
            csv_field(&s.notes),
        ];
        out.push_str(&row.join(","));
        out.push_str("\r\n");
    }
    fs::write(path, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collection_rules() {
        let dir = std::env::temp_dir().join("bpo-test-coll");
        let _ = fs::create_dir_all(&dir);
        let _ = fs::remove_file(dir.join("c.json"));
        let mut c = Collection::load(dir.join("c.json"));
        c.edit(1, Edit::Me(5));
        assert_eq!(c.get(1).me, 0, "can't research what you don't own");
        c.edit(1, Edit::Owned(true));
        assert_eq!(c.get(1).qty, 1);
        c.edit(1, Edit::Me(50));
        assert_eq!(c.get(1).me, ME_MAX);
        c.edit(1, Edit::Qty(0));
        assert!(!c.get(1).owned && c.get(1).me == 0);
        assert!(c.states.is_empty(), "default states are dropped");
        c.edit(2, Edit::MaxResearch);
        assert!(c.get(2).fully_researched());
        c.save();
        let text = fs::read_to_string(dir.join("c.json")).unwrap();
        assert!(text.contains("\"2\"") && !text.contains("notes"));
    }

    #[test]
    fn sync_rules() {
        use Owned;
        let dir = std::env::temp_dir().join("bpo-test-sync");
        let _ = fs::create_dir_all(&dir);
        let _ = fs::remove_file(dir.join("c.json"));
        let mut c = Collection::load(dir.join("c.json"));
        c.edit(1, Edit::Owned(true)); // ticked by hand
        c.edit(2, Edit::Fav(true));
        c.edit(2, Edit::Notes("keep".into()));
        let mut owned = HashMap::new();
        owned.insert(2, Owned { qty: 2, me: 10, te: 20 });
        owned.insert(3, Owned { qty: 1, me: 5, te: 0 });
        assert_eq!(c.apply_sync(&owned, &Default::default()), (2, 0, 0));
        assert!(c.get(1).owned && !c.get(1).synced, "manual ticks untouched");
        assert!(c.get(2).fully_researched() && c.get(2).fav && c.get(2).notes == "keep");
        owned.remove(&3);
        owned.insert(2, Owned { qty: 1, me: 10, te: 20 });
        assert_eq!(c.apply_sync(&owned, &Default::default()), (0, 1, 1));
        assert!(!c.get(3).owned, "sold/moved blueprints drop out");
        assert!(c.get(1).owned, "still untouched");
        assert_eq!(c.apply_sync(&owned, &Default::default()), (0, 0, 0));
        // a blueprint away in a research job isn't listed by EVE, but is still owned
        owned.remove(&2);
        let keep = [2u32].into_iter().collect();
        assert_eq!(c.apply_sync(&owned, &keep), (0, 0, 0));
        assert!(c.get(2).owned);
    }

    #[test]
    fn reads_python_era_collection() {
        let dir = std::env::temp_dir().join("bpo-test-py");
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("c.json"), r#"{"1001": {"owned": true, "qty": 1, "me": 10, "te": 20, "fav": true}, "1057": {"ignored": true}}"#).unwrap();
        let c = Collection::load(dir.join("c.json"));
        assert!(c.get(1001).fully_researched() && c.get(1001).fav);
        assert!(c.get(1057).ignored);
    }

    #[test]
    fn csv_quoting() {
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
    }
}
