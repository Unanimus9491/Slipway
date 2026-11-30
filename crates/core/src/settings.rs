//! `settings.json`: one file shared by the shell and every tool. Each part reads and writes its
//! own keys; keys nobody recognises are kept, so an older or newer version can't wipe them.

use super::gamedata::atomic_write;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub struct Settings {
    path: PathBuf,
    map: Map<String, Value>,
}

impl Settings {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("settings.json");
        let map = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        Self { path, map }
    }

    /// The value under `key`, or None if it's missing or doesn't fit `T`.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.map.get(key).and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    pub fn set<T: Serialize>(&mut self, key: &str, value: T) {
        if let Ok(v) = serde_json::to_value(value) {
            self.map.insert(key.to_string(), v);
        }
    }

    pub fn save(&self) {
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.map) {
            let _ = atomic_write(&self.path, &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tetherworks-settings-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::remove_file(dir.join("settings.json"));
        dir
    }

    #[test]
    fn round_trip_and_keeps_unknown_keys() {
        let dir = temp_dir("rt");
        // a 0.5.7 settings file, plus a key from some future version
        std::fs::write(
            dir.join("settings.json"),
            r#"{"collapsed":[["Ship","Frigate"]],"open_groups":false,"card_style":"machined","animations":true,"future":42}"#,
        )
        .unwrap();
        let mut s = Settings::load(&dir);
        assert_eq!(s.get::<String>("card_style").as_deref(), Some("machined"));
        assert_eq!(s.get::<bool>("open_groups"), Some(false));
        assert_eq!(s.get::<Vec<(String, String)>>("collapsed").unwrap()[0].1, "Frigate");
        assert_eq!(s.get::<String>("last_tool"), None);
        s.set("last_tool", "collection");
        s.save();
        let s = Settings::load(&dir);
        assert_eq!(s.get::<String>("last_tool").as_deref(), Some("collection"));
        assert_eq!(s.get::<i64>("future"), Some(42), "unknown keys survive a save");
        assert_eq!(s.get::<String>("card_style").as_deref(), Some("machined"));
    }

    #[test]
    fn missing_or_broken_file_is_empty() {
        let dir = temp_dir("broken");
        assert_eq!(Settings::load(&dir).get::<bool>("animations"), None);
        std::fs::write(dir.join("settings.json"), "not json").unwrap();
        assert_eq!(Settings::load(&dir).get::<bool>("animations"), None);
    }
}
