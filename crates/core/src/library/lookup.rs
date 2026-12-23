use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use snowcase_store::{ItemId, LinkedBy, StoreError, StoreKind, StoredLookup};

use super::{Library, StorePage};
use crate::lookup::{Lookup, LookupResult, LookupState, RULES, Status, query_of};

pub(super) fn restore(stored: StoredLookup) -> Option<(ItemId, LookupState)> {
    let status = Status::parse(&stored.status)?;
    let candidates = stored
        .candidates
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    Some((ItemId(stored.item_id), LookupState { title: stored.title, rules: stored.rules, status, candidates }))
}

impl Library {
    fn has_booth_source(&self, id: ItemId) -> bool {
        self.catalog.sources.iter().any(|source| source.item_id == id && source.store == StoreKind::Booth)
    }

    pub fn pending_lookups(&self) -> Vec<Lookup> {
        let decided: HashSet<ItemId> = self
            .catalog
            .sources
            .iter()
            .filter(|source| source.store == StoreKind::Booth)
            .map(|source| source.item_id)
            .collect();
        let hints: HashMap<&str, u64> = self
            .shortcuts
            .iter()
            .filter_map(|(key, booth_id)| Some((key.fingerprint.as_str(), (*booth_id)?)))
            .collect();
        self.items()
            .iter()
            .rev()
            .filter(|item| !decided.contains(&item.id))
            .filter_map(|item| {
                let files = self.item_files(item.id);
                let hint = files.iter().find_map(|file| hints.get(self.fingerprint(file.blob_id)?).copied());
                let query = query_of(&item.title);
                if query.is_none() && hint.is_none() {
                    return None;
                }
                if let Some(state) = self.lookups.get(&item.id) {
                    let fresh = state.title == item.title && state.rules == RULES;
                    let settled = match state.status {
                        Status::Failed | Status::Confirmed => false,
                        Status::Candidates | Status::NotFound => {
                            hint.is_none_or(|hint| state.candidates.iter().any(|card| card.id == hint))
                        }
                        Status::NeedsLogin | Status::Gone => true,
                    };
                    if fresh && settled {
                        return None;
                    }
                }
                let files = files
                    .iter()
                    .flat_map(|file| {
                        [Some(&file.file_name), file.display_name.as_ref(), file.extracted_from_path.as_ref()]
                    })
                    .flatten()
                    .cloned()
                    .collect();
                Some(Lookup { item_id: item.id, title: item.title.clone(), query, hint, files })
            })
            .collect()
    }

    pub fn apply_lookup(&mut self, lookup: Lookup, result: LookupResult) -> Result<(), StoreError> {
        let id = lookup.item_id;
        if self.item(id).is_none() {
            return Ok(());
        }
        let status = result.status();
        let candidates = match result {
            LookupResult::Confirmed { listing, cover, small } if !self.has_booth_source(id) => {
                let page = StorePage::new(&listing.item, &listing.images);
                self.link_store(id, &page, cover.as_ref(), small.as_ref(), LinkedBy::Auto)?;
                self.refresh_items(&[id])?;
                Vec::new()
            }
            LookupResult::Candidates(cards) => cards,
            _ => Vec::new(),
        };
        self.cache.save_lookup(&StoredLookup {
            item_id: id.0,
            title: lookup.title.clone(),
            rules: RULES,
            status: status.as_str().to_owned(),
            candidates: (!candidates.is_empty()).then(|| serde_json::to_string(&candidates).unwrap_or_default()),
        })?;
        Arc::make_mut(&mut Arc::make_mut(&mut self.snapshot).lookups)
            .insert(id, LookupState { title: lookup.title, rules: RULES, status, candidates });
        Ok(())
    }

    pub fn lookups_spent_today(&mut self, day: &str) -> Result<i32, StoreError> {
        self.cache.budget_used(day)
    }

    pub fn spend_lookups(&mut self, day: &str, requests: i32) -> Result<(), StoreError> {
        self.cache.spend_budget(day, requests)
    }
}

#[cfg(test)]
mod tests;
