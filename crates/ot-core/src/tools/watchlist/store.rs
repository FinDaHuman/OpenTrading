//! The file of personal watchlists.

use indexmap::IndexMap;
use ot_base::lock::{HeldLock, LockOptions};
use ot_base::paths::Home;
use ot_base::re;
use ot_base::store::{Privacy, strip_bom, write_json};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watchlist {
    pub name: String,
    pub symbols: Vec<String>,
    #[serde(default)]
    pub updated_at: String,
}

type Store = IndexMap<String, Watchlist>;

#[derive(Clone)]
pub struct Watchlists(PathBuf);

/// "VCB, hpg;FPT" → VCB, HPG, FPT, and what is no symbol. Models often pass one comma-separated string. Taken:
/// Vietnamese tickers, indices, futures (VN30F1M), crypto pairs (BTCUSDT), Yahoo codes (GC=F, ^GSPC).
pub fn parse_symbols(items: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut symbols, mut invalid) = (Vec::new(), Vec::new());
    for raw in items
        .iter()
        .flat_map(|i| re!(r"[\s,;]+").split(i))
        .filter(|s| !s.is_empty())
    {
        let symbol = raw.to_uppercase();
        if !re!(r"^[A-Z0-9^][A-Z0-9.=^-]{0,19}$").is_match(&symbol) {
            invalid.push(raw.to_owned());
        } else if !symbols.contains(&symbol) {
            symbols.push(symbol);
        }
    }
    (symbols, invalid)
}

fn name_of(raw: &str) -> String {
    raw.trim().to_uppercase()
}

fn find<'a>(store: &'a mut Store, name: &str) -> Result<&'a mut Watchlist, String> {
    let names = store.keys().cloned().collect::<Vec<_>>().join(", ");
    let known = if names.is_empty() {
        String::new()
    } else {
        format!(" Existing: {names}.")
    };
    store
        .get_mut(name)
        .ok_or_else(|| format!("No watchlist \"{name}\".{known}"))
}

fn skipped(invalid: &[String]) -> String {
    if invalid.is_empty() {
        String::new()
    } else {
        format!(" (skipped invalid tickers: {})", invalid.join(", "))
    }
}

impl Watchlist {
    fn set(&mut self, mut symbols: Vec<String>) {
        symbols.sort();
        symbols.dedup();
        self.symbols = symbols;
        self.updated_at = crate::time::iso_now();
    }

    fn line(&self) -> String {
        let list = if self.symbols.is_empty() {
            "(empty)".into()
        } else {
            self.symbols.join(", ")
        };
        format!("\"{}\": {list}", self.name)
    }
}

impl Watchlists {
    pub fn new(home: &Home) -> Self {
        Self(home.dir().join("watchlists.json"))
    }

    /// A missing file is an empty store; an unreadable or malformed one is an error, never treated as empty, or
    /// the next save would wipe every list.
    pub fn read(&self) -> Result<Store, String> {
        let file = self.0.display();
        let text = match fs::read_to_string(&self.0) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Store::new()),
            Err(e) => return Err(format!("Could not read {file}: {e}")),
        };
        let kept = "Fix or rename it and try again; the old data has not been overwritten.";
        let parsed: serde_json::Value = serde_json::from_str(strip_bom(&text))
            .map_err(|_| format!("The watchlist file is damaged (invalid JSON): {file}. {kept}"))?;
        serde_json::from_value(parsed)
            .map_err(|_| format!("The watchlist file has the wrong structure: {file}. {kept}"))
    }

    /// Read-modify-write under the file's lock: tool calls of one step and other windows each keep their change.
    fn update(&self, change: impl FnOnce(&mut Store) -> Result<String, String>) -> Result<String, String> {
        let lock = HeldLock::acquire(&self.0, LockOptions::default()).map_err(|e| e.to_string())?;
        let mut store = self.read()?;
        let said = change(&mut store)?;
        let value = serde_json::to_value(&store).map_err(|e| e.to_string())?;
        // A lock taken over meanwhile means another process wrote: fail rather than overwrite it.
        write_json(&self.0, &value, Privacy::Normal, || lock.assert_held()).map_err(|e| e.to_string())?;
        Ok(said)
    }

    pub fn get(&self, name: &str) -> Result<Watchlist, String> {
        find(&mut self.read()?, &name_of(name)).cloned()
    }

    /// `items`: symbols to hold from the start.
    pub fn create(&self, name: &str, items: &[String]) -> Result<String, String> {
        let name = name_of(name);
        if name.is_empty() {
            return Err("A watchlist name is required.".into());
        }
        let (symbols, invalid) = parse_symbols(items);
        self.update(|store| {
            if store.contains_key(&name) {
                return Err(format!("Watchlist \"{name}\" already exists."));
            }
            let mut list = Watchlist {
                name: name.clone(),
                ..Watchlist::default()
            };
            list.set(symbols);
            let held = if list.symbols.is_empty() {
                " (empty)".into()
            } else {
                format!(": {}", list.symbols.join(", "))
            };
            let left = if invalid.is_empty() {
                String::new()
            } else {
                format!(" Skipped invalid tickers: {}.", invalid.join(", "))
            };
            store.insert(name.clone(), list);
            Ok(format!("Created watchlist \"{name}\"{held}.{left}"))
        })
    }

    pub fn add(&self, name: &str, items: &[String]) -> Result<String, String> {
        let (symbols, invalid) = parse_symbols(items);
        if symbols.is_empty() {
            let left = if invalid.is_empty() {
                String::new()
            } else {
                format!(" (skipped: {})", invalid.join(", "))
            };
            return Err(format!("No valid tickers{left}."));
        }
        self.update(|store| {
            let list = find(store, &name_of(name))?;
            list.set(list.symbols.iter().cloned().chain(symbols).collect());
            Ok(list.line() + &skipped(&invalid))
        })
    }

    pub fn remove(&self, name: &str, items: &[String]) -> Result<String, String> {
        let (drop, _) = parse_symbols(items);
        self.update(|store| {
            let list = find(store, &name_of(name))?;
            let missing: Vec<String> = drop
                .iter()
                .filter(|s| !list.symbols.contains(s))
                .cloned()
                .collect();
            list.set(
                list.symbols
                    .iter()
                    .filter(|s| !drop.contains(s))
                    .cloned()
                    .collect(),
            );
            let left = if missing.is_empty() {
                String::new()
            } else {
                format!(" (not in the list: {})", missing.join(", "))
            };
            Ok(list.line() + &left)
        })
    }

    pub fn rename(&self, name: &str, to: &str) -> Result<String, String> {
        let (name, to) = (name_of(name), name_of(to));
        if to.is_empty() {
            return Err("A new name is required.".into());
        }
        self.update(|store| {
            find(store, &name)?;
            if to != name && store.contains_key(&to) {
                return Err(format!("Watchlist \"{to}\" already exists."));
            }
            if let Some(mut list) = store.shift_remove(&name) {
                list.name.clone_from(&to);
                list.updated_at = crate::time::iso_now();
                store.insert(to.clone(), list);
            }
            Ok(format!("Renamed \"{name}\" to \"{to}\"."))
        })
    }

    pub fn delete(&self, name: &str) -> Result<String, String> {
        let name = name_of(name);
        self.update(|store| {
            find(store, &name)?;
            store.shift_remove(&name);
            Ok(format!("Deleted watchlist \"{name}\"."))
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/tools/watchlist/local", "parseSymbols", |a| {
            let (symbols, invalid) =
                parse_symbols(&serde_json::from_value::<Vec<String>>(a[0].clone()).unwrap());
            json!({ "symbols": symbols, "invalid": invalid })
        });
    }

    #[test]
    fn a_list_through_its_life() {
        let dir = tempfile::tempdir().unwrap();
        let lists = Watchlists::new(&Home::new(dir.path()));
        assert_eq!(
            lists.create("core", &[]).unwrap(),
            "Created watchlist \"CORE\" (empty)."
        );
        assert!(lists.create("Core", &[]).unwrap_err().contains("already exists"));
        assert_eq!(
            lists.add("core", &list(&["vcb;HPG", "VCB", "x!"])).unwrap(),
            "\"CORE\": HPG, VCB (skipped invalid tickers: x!)"
        );
        assert_eq!(
            lists.remove("core", &list(&["vCb", "FPT"])).unwrap(),
            "\"CORE\": HPG (not in the list: FPT)"
        );
        lists.rename("core", "dai han").unwrap();
        assert_eq!(lists.get("Dai Han").unwrap().symbols, ["HPG"]);
        assert_eq!(
            lists.get("core").unwrap_err(),
            "No watchlist \"CORE\". Existing: DAI HAN."
        );
        assert_eq!(
            lists.add("dai han", &list(&["!!"])).unwrap_err(),
            "No valid tickers (skipped: !!)."
        );
        lists.delete("dai han").unwrap();
        assert!(lists.read().unwrap().is_empty());
        for (text, why) in [
            (
                "{\"CORE\": {\"name\": \"CORE\", \"symbols\": [\"VCB\"]",
                "is damaged",
            ),
            ("[1]", "wrong structure"),
        ] {
            fs::write(&lists.0, text).unwrap();
            assert!(lists.create("moi", &[]).unwrap_err().contains(why));
            assert_eq!(fs::read_to_string(&lists.0).unwrap(), text);
        }
    }

    #[test]
    fn changes_at_once_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let lists = Watchlists::new(&Home::new(dir.path()));
        lists.create("qa", &[]).unwrap();
        std::thread::scope(|s| {
            for prefix in ["X", "Y", "Z"] {
                let lists = &lists;
                s.spawn(move || {
                    (0..8).for_each(|i| drop(lists.add("qa", &[format!("{prefix}{i}")]).unwrap()))
                });
            }
        });
        assert_eq!(lists.get("qa").unwrap().symbols.len(), 24);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
