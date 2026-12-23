use std::collections::HashMap;

use snowcase_store::ItemId;

use super::Snapshot;
use crate::ingest::names::{title_of, version_of};
use crate::lookup::{download_name, loose};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub have: String,
    pub latest: String,
    pub file: String,
}

#[derive(Clone)]
struct Release {
    numbers: Vec<u64>,
    version: String,
    file: String,
}

fn release_of(name: &str) -> Option<(String, Release)> {
    let name = download_name(name)?;
    let version = version_of(name)?;
    let released = version.split(|c: char| c != '.' && !c.is_ascii_digit()).next()?;
    let mut numbers: Vec<u64> = released.split('.').filter_map(|part| part.parse().ok()).collect();
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    let is_date = numbers.first().is_some_and(|first| *first >= 2000);
    (!is_date).then(|| (loose(&title_of(name)), Release { numbers, version, file: name.to_owned() }))
}

fn newest<'a>(names: impl IntoIterator<Item = &'a String>) -> HashMap<String, Release> {
    let mut newest: HashMap<String, Release> = HashMap::new();
    for (title, release) in names.into_iter().filter_map(|name| release_of(name)) {
        let known = newest.entry(title).or_insert_with(|| release.clone());
        if known.numbers < release.numbers {
            *known = release;
        }
    }
    newest
}

impl Snapshot {
    pub fn update_of(&self, id: ItemId) -> Option<&Update> {
        self.index.updates.get(&id)
    }

    pub fn update_count(&self) -> usize {
        self.index.updates.len()
    }

    pub(super) fn find_updates(&self) -> HashMap<ItemId, Update> {
        let mut owned: HashMap<u64, Vec<ItemId>> = HashMap::new();
        for id in self.index.booth.keys() {
            if let Some(product) = self.booth_id(*id).filter(|product| self.purchases.files_of(*product).is_some()) {
                owned.entry(product).or_default().push(*id);
            }
        }
        let mut updates = HashMap::new();
        for (product, items) in owned {
            let sold = newest(self.purchases.files_of(product).unwrap_or_default());
            let mine: Vec<(ItemId, HashMap<String, Release>)> =
                items.into_iter().map(|id| (id, newest(&self.download_names(id)))).collect();
            let have = |title: &String| mine.iter().filter_map(|(_, files)| files.get(title)).map(|release| &release.numbers).max();
            for (id, files) in &mine {
                let mut newer: Vec<(&String, Update)> = files
                    .iter()
                    .filter_map(|(title, own)| {
                        let latest = sold.get(title).filter(|latest| Some(&latest.numbers) > have(title))?.clone();
                        Some((title, Update { have: own.version.clone(), latest: latest.version, file: latest.file }))
                    })
                    .collect();
                newer.sort_by_key(|(title, _)| *title);
                updates.extend(newer.into_iter().next().map(|(_, update)| (*id, update)));
            }
        }
        updates
    }
}
