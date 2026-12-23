use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use snowcase_booth::Purchase;
use snowcase_store::{Item, ItemId, LinkedBy, StoreError, StoreKind, StoredLookup};

use super::{Library, StorePage};
use crate::lookup::{Lookup, LookupResult, LookupState, Purchases, RULES, Status, query_of};
use crate::snapshot::Snapshot;

pub(super) fn restore(stored: StoredLookup) -> Option<(ItemId, LookupState)> {
    let status = Status::parse(&stored.status)?;
    let candidates = stored
        .candidates
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    Some((ItemId(stored.item_id), LookupState { title: stored.title, rules: stored.rules, status, candidates }))
}

pub(super) fn purchases_of(files: Vec<(i64, String)>) -> Purchases {
    Purchases::new(files.into_iter().filter_map(|(id, file)| Some((u64::try_from(id).ok()?, file))))
}

impl Snapshot {
    pub fn pending_lookup(&self, id: ItemId) -> Option<Lookup> {
        self.lookups_of(self.item(id)).pop()
    }

    pub fn pending_lookups(&self) -> Vec<Lookup> {
        self.lookups_of(self.items().iter().rev())
    }

    pub(crate) fn download_names(&self, id: ItemId) -> Vec<String> {
        self.item_files(id)
            .iter()
            .flat_map(|file| [Some(&file.file_name), file.display_name.as_ref(), file.extracted_from_path.as_ref()])
            .flatten()
            .cloned()
            .collect()
    }

    fn lookups_of<'a>(&'a self, items: impl IntoIterator<Item = &'a Item>) -> Vec<Lookup> {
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
        items
            .into_iter()
            .filter(|item| !decided.contains(&item.id))
            .filter_map(|item| {
                let files = self.item_files(item.id);
                let names = self.download_names(item.id);
                let purchase = self.purchases.product_of(&names);
                let hint = purchase
                    .or_else(|| files.iter().find_map(|file| hints.get(self.fingerprint(file.blob_id)?).copied()));
                let folder = self.package_roots(item.id).into_iter().min().and_then(|root| root.split('/').nth(2));
                let mut queries: Vec<String> = [Some(item.title.as_str()), folder].into_iter().flatten().filter_map(query_of).collect();
                queries.dedup();
                if queries.is_empty() && hint.is_none() {
                    return None;
                }
                let mut lookup = Lookup {
                    item_id: item.id,
                    title: item.title.clone(),
                    queries,
                    shop: self.facts(item.id).and_then(|facts| facts.shop.clone()),
                    hint,
                    purchased: purchase.is_some(),
                    files: names,
                    others: Vec::new(),
                };
                if let Some(state) = self.lookups.get(&item.id) {
                    let fresh = state.title == lookup.key() && state.rules == RULES;
                    let settled = match state.status {
                        Status::Failed | Status::Confirmed => false,
                        _ => true,
                    };
                    if fresh && settled {
                        if state.status != Status::Candidates || state.candidates.len() < 2 {
                            return None;
                        }
                        lookup.others = state.candidates.clone();
                    }
                }
                Some(lookup)
            })
            .collect()
    }
}

impl Library {
    pub fn apply_lookup(&mut self, lookup: Lookup, result: LookupResult) -> Result<bool, StoreError> {
        let id = lookup.item_id;
        if !self.still_wants(&lookup) {
            return Ok(false);
        }
        let linked = matches!(result, LookupResult::Confirmed { .. });
        let status = result.status();
        let candidates = match result {
            LookupResult::Confirmed { listing, cover, small } => {
                let page = StorePage::new(&listing.item, &listing.images);
                self.link_store(id, &page, cover.as_ref(), small.as_ref(), LinkedBy::Auto)?;
                self.refresh_items(&[id])?;
                Vec::new()
            }
            LookupResult::Candidates(cards) | LookupResult::Compared(cards) => cards,
            _ => Vec::new(),
        };
        self.cache.save_lookup(&StoredLookup {
            item_id: id.0,
            title: lookup.key(),
            rules: RULES,
            status: status.as_str().to_owned(),
            candidates: (!candidates.is_empty()).then(|| serde_json::to_string(&candidates).unwrap_or_default()),
        })?;
        Arc::make_mut(&mut Arc::make_mut(&mut self.snapshot).lookups)
            .insert(id, LookupState { title: lookup.key(), rules: RULES, status, candidates });
        Ok(linked)
    }

    pub fn forget_lookup(&mut self, id: ItemId) -> Result<(), StoreError> {
        if self.booth_page(id).is_some() {
            return Ok(());
        }
        self.store.forget_declined_source(id, StoreKind::Booth)?;
        self.cache.forget_lookup(id.0)?;
        Arc::make_mut(&mut Arc::make_mut(&mut self.snapshot).lookups).remove(&id);
        self.refresh_items(&[id])
    }

    pub fn set_purchases(&mut self, purchases: &[Purchase]) -> Result<Vec<ItemId>, StoreError> {
        let files: Vec<(i64, String)> = purchases
            .iter()
            .filter_map(|purchase| Some((i64::try_from(purchase.id).ok()?, &purchase.files)))
            .flat_map(|(id, files)| files.iter().map(move |file| (id, file.clone())))
            .collect();
        self.cache.replace_purchases(&files)?;
        let snapshot = Arc::make_mut(&mut self.snapshot);
        snapshot.purchases = Arc::new(purchases_of(files));
        snapshot.reindex();
        let pending = self.snapshot.pending_lookups().into_iter();
        Ok(pending.filter(|lookup| lookup.purchased).map(|lookup| lookup.item_id).collect())
    }

    pub fn lookups_stopped_until(&mut self) -> Result<Option<SystemTime>, StoreError> {
        let until = self.cache.lookups_stopped_until()?;
        Ok(until.and_then(|until| Some(UNIX_EPOCH + Duration::from_secs(u64::try_from(until).ok()?))))
    }

    pub fn stop_lookups(&mut self, until: SystemTime) -> Result<(), StoreError> {
        let until = until.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        self.cache.stop_lookups(i64::try_from(until).unwrap_or(i64::MAX))
    }
}

#[cfg(test)]
mod tests;
