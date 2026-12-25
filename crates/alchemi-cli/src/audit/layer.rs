//! A snapshot that differs from another one in some files. All commits of a
//! change share what they have in common with its base.
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Layer<'a, T> {
    below: &'a BTreeMap<String, T>,
    /// The files that differ. A file without a value is gone.
    edits: BTreeMap<String, Option<T>>,
}

/// The text of every file in one snapshot.
pub(super) type Tree<'a> = Layer<'a, String>;

impl<'a, T> Layer<'a, T> {
    pub fn new(below: &'a BTreeMap<String, T>) -> Self {
        Self::edited(below, BTreeMap::new())
    }

    pub fn edited(below: &'a BTreeMap<String, T>, edits: BTreeMap<String, Option<T>>) -> Self {
        Self { below, edits }
    }

    /// Replace what is known about these files. One without a value is gone.
    pub fn updated(
        below: &'a BTreeMap<String, T>,
        files: &BTreeSet<String>,
        values: BTreeMap<String, T>,
    ) -> Self {
        let mut edits: BTreeMap<_, _> = files.iter().map(|file| (file.clone(), None)).collect();
        edits.extend(values.into_iter().map(|(file, value)| (file, Some(value))));
        Self::edited(below, edits)
    }

    pub fn get(&self, file: &str) -> Option<&T> {
        match self.edits.get(file) {
            Some(edit) => edit.as_ref(),
            None => self.below.get(file),
        }
    }

    pub fn contains_key(&self, file: &str) -> bool {
        self.get(file).is_some()
    }

    /// Everything in path order.
    pub fn all(&self) -> BTreeMap<&String, &T> {
        let mut all: BTreeMap<_, _> = self.below.iter().collect();
        for (file, edit) in &self.edits {
            match edit {
                Some(value) => all.insert(file, value),
                None => all.remove(file),
            };
        }
        all
    }
}

impl Tree<'_> {
    /// The files that only one of the two has or that have another text there.
    pub fn changed(&self, other: &Self) -> BTreeSet<String> {
        let files: BTreeSet<_> = if std::ptr::eq(self.below, other.below) {
            self.edits.keys().chain(other.edits.keys()).collect()
        } else {
            let (one, two) = (self.all(), other.all());
            one.into_keys().chain(two.into_keys()).collect()
        };
        files
            .into_iter()
            .filter(|file| self.get(file) != other.get(file))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
impl Tree<'static> {
    /// A snapshot with nothing below it.
    pub fn alone(files: &[(&str, &str)]) -> Self {
        static NOTHING: BTreeMap<String, String> = BTreeMap::new();
        let files = files.iter().map(|(file, text)| {
            let text = Some((*text).to_owned());
            ((*file).to_owned(), text)
        });
        Self::edited(&NOTHING, files.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    #[test]
    fn edits_hide_the_layer_below_and_a_comparison_finds_only_real_changes() {
        let below = map(&[("a", "1"), ("b", "2"), ("c", "3")]);
        let same = map(&[("a", "1"), ("b", "2"), ("c", "3")]);
        let touched = ["a", "b", "d", "gone"].map(str::to_owned).into();
        let next = Tree::updated(&below, &touched, map(&[("a", "1"), ("d", "4")]));
        let found: Vec<_> = next.all().into_iter().collect();
        let expected = map(&[("a", "1"), ("c", "3"), ("d", "4")]);
        assert_eq!(found, expected.iter().collect::<Vec<_>>());
        assert!(next.contains_key("d") && next.get("b").is_none());
        // "a" was replaced with the same text and "gone" never existed.
        let changed = BTreeSet::from(["b".to_owned(), "d".to_owned()]);
        for base in [&below, &same] {
            assert_eq!(Tree::new(base).changed(&next), changed);
            assert_eq!(next.changed(&Tree::new(base)), changed);
        }
        assert_eq!(Tree::new(&below).changed(&Tree::new(&same)), [].into());
        assert_eq!(next.changed(&Tree::new(&expected)), [].into());
    }
}
