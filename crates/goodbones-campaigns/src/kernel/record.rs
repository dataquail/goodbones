//! A JavaScript object of one type of value, as the family's ledgers and residues are: its keys
//! iterate integer-like ones first, ascending, then in the order they were added. That is the
//! order `JSON.stringify` writes a ledger's sectors in, so it is the order the files are in.

use goodbones_core::kernel::value::{Object, Value, number_to_serde};
use indexmap::IndexMap;
use serde::ser::{Serialize, SerializeMap, Serializer};

#[derive(Debug, Clone)]
pub struct Record<T> {
    entries: IndexMap<String, T>,
}

impl<T> Default for Record<T> {
    fn default() -> Self {
        Self {
            entries: IndexMap::new(),
        }
    }
}

/// The same entries in the same order: the order is what a file is written in.
impl<T: PartialEq> PartialEq for Record<T> {
    fn eq(&self, other: &Self) -> bool {
        self.entries.iter().eq(other.entries.iter())
    }
}

/// Whether a key is an array index.
fn index_of(key: &str) -> Option<u32> {
    let canonical =
        key == "0" || (!key.starts_with('0') && key.bytes().all(|one| one.is_ascii_digit()));
    canonical
        .then(|| key.parse::<u32>().ok())
        .flatten()
        .filter(|index| *index != u32::MAX)
}

impl<T> Record<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// `record[key] = value`: a key already there keeps its place.
    pub fn insert(&mut self, key: impl Into<String>, value: T) {
        let key = key.into();
        if let Some(held) = self.entries.get_mut(&key) {
            *held = value;
            return;
        }
        // The integer-like keys come first, ascending, so the place of another is a search.
        let at = index_of(&key).map(|index| {
            self.entries
                .partition_point(|one, _| index_of(one).is_some_and(|other| other < index))
        });
        match at {
            Some(at) if at < self.entries.len() => {
                self.entries.shift_insert(at, key, value);
            }
            _ => {
                self.entries.insert(key, value);
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<&T> {
        self.entries.get(key)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut T> {
        self.entries.get_mut(key)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value))
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.entries.values()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn to_value(&self, item: impl Fn(&T) -> Value) -> Value {
        Value::Object(
            self.entries
                .iter()
                .map(|(key, value)| (key.clone(), item(value)))
                .collect::<Object>(),
        )
    }
}

impl<T> FromIterator<(String, T)> for Record<T> {
    fn from_iter<I: IntoIterator<Item = (String, T)>>(items: I) -> Self {
        let mut out = Self::new();
        for (key, value) in items {
            out.insert(key, value);
        }
        out
    }
}

/// Numbers by name, as a residue is reported.
impl Serialize for Record<f64> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (key, value) in self.iter() {
            map.serialize_entry(key, &number_to_serde(*value))?;
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::Record;

    #[test]
    fn its_keys_iterate_as_a_javascript_objects_do() {
        let mut record: Record<f64> = Record::new();
        for key in ["z", "10", "01", "2", "4294967295", "a", "0"] {
            record.insert(key, 1.0);
        }
        record.insert("z", 2.0);
        assert_eq!(
            record.keys().collect::<Vec<_>>(),
            ["0", "2", "10", "z", "01", "4294967295", "a"]
        );
        assert_eq!(record.get("z"), Some(&2.0));
    }
}
