//! Manufacturing and reaction recipes (`recipes.json`), built from the SDE alongside the blueprint
//! list: what each blueprint consumes and makes per run, and how long a run takes. Also the names of
//! every item that appears in a recipe, so tools can show materials as well as blueprints.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Manufacturing,
    Reaction,
}

impl Activity {
    pub fn label(self) -> &'static str {
        match self {
            Activity::Manufacturing => "Manufacturing",
            Activity::Reaction => "Reaction",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    /// The blueprint (or reaction formula) type.
    pub blueprint_id: u32,
    pub activity: Activity,
    pub product_id: u32,
    /// Items made per run.
    pub product_qty: u32,
    /// Seconds per run, before any time efficiency.
    pub time: u32,
    /// (type ID, quantity per run), before any material efficiency.
    pub materials: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub category: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Recipes {
    pub recipes: Vec<Recipe>,
    /// Every product and material, by type ID.
    pub items: HashMap<u32, Item>,
    #[serde(skip)]
    by_product: HashMap<u32, usize>,
    #[serde(skip)]
    by_blueprint: HashMap<u32, usize>,
}

impl Recipes {
    pub fn new(recipes: Vec<Recipe>, items: HashMap<u32, Item>) -> Self {
        let mut r = Self { recipes, items, ..Default::default() };
        r.index();
        r
    }

    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let mut r: Self = serde_json::from_str(&text).ok()?;
        r.index();
        Some(r)
    }

    fn index(&mut self) {
        self.by_product.clear();
        self.by_blueprint.clear();
        for (i, r) in self.recipes.iter().enumerate() {
            self.by_blueprint.insert(r.blueprint_id, i);
            // If two blueprints make the same item, prefer manufacturing, then the first one listed.
            match self.by_product.get(&r.product_id) {
                Some(&j) if !(self.recipes[j].activity == Activity::Reaction && r.activity == Activity::Manufacturing) => {}
                _ => {
                    self.by_product.insert(r.product_id, i);
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.recipes.is_empty()
    }

    /// How to make `type_id`, if it can be made at all. None means a raw material (or something
    /// bought: planetary materials, ice products, loot).
    pub fn for_product(&self, type_id: u32) -> Option<&Recipe> {
        self.by_product.get(&type_id).map(|&i| &self.recipes[i])
    }

    pub fn for_blueprint(&self, blueprint_id: u32) -> Option<&Recipe> {
        self.by_blueprint.get(&blueprint_id).map(|&i| &self.recipes[i])
    }

    pub fn name(&self, type_id: u32) -> &str {
        self.items.get(&type_id).map(|i| i.name.as_str()).unwrap_or("Unknown item")
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        crate::gamedata::atomic_write(path, &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe(bp: u32, activity: Activity, product: u32) -> Recipe {
        Recipe { blueprint_id: bp, activity, product_id: product, product_qty: 1, time: 60, materials: vec![(34, 10)] }
    }

    #[test]
    fn lookups_and_round_trip() {
        let mut items = HashMap::new();
        items.insert(587, Item { name: "Rifter".into(), group: "Frigate".into(), category: "Ship".into() });
        let r = Recipes::new(
            vec![recipe(691, Activity::Manufacturing, 587), recipe(9000, Activity::Reaction, 500), recipe(9001, Activity::Manufacturing, 500)],
            items,
        );
        assert_eq!(r.for_product(587).unwrap().blueprint_id, 691);
        assert_eq!(r.for_product(500).unwrap().blueprint_id, 9001, "manufacturing preferred over a reaction");
        assert!(r.for_product(34).is_none(), "Tritanium is raw");
        assert_eq!(r.for_blueprint(9000).unwrap().product_id, 500);
        assert_eq!(r.name(587), "Rifter");
        assert_eq!(r.name(1), "Unknown item");

        let dir = std::env::temp_dir().join(format!("tetherworks-recipes-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        r.save(&dir.join("recipes.json")).unwrap();
        let back = Recipes::load(&dir.join("recipes.json")).unwrap();
        assert_eq!(back.recipes, r.recipes);
        assert_eq!(back.for_product(500).unwrap().blueprint_id, 9001, "index rebuilt on load");
    }
}
