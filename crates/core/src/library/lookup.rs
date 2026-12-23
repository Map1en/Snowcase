use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use snowcase_booth::Purchase;
use snowcase_store::{Cache, Item, ItemId, LinkedBy, StoreError, StoreKind, StoredLookup, StoredProduct};

use super::{Library, StorePage};
use crate::lookup::{Lookup, LookupResult, LookupState, RULES, Status, download_name, query_of};
use crate::purchases::{Purchases, local_keys};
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

pub(super) fn load_purchases(cache: &mut Cache) -> Result<Purchases, StoreError> {
    let mut files: HashMap<i64, Vec<String>> = HashMap::new();
    for (id, file) in cache.load_purchases()? {
        files.entry(id).or_default().push(file);
    }
    let mut products = cache.load_products()?;
    let named: HashSet<i64> = products.iter().map(|product| product.booth_id).collect();
    let unnamed = files.keys().filter(|id| !named.contains(id));
    products.extend(unnamed.map(|id| StoredProduct { booth_id: *id, name: String::new(), shop: String::new(), link: String::new() }));
    let purchases = products.into_iter().filter_map(|product| {
        Some(Purchase {
            id: u64::try_from(product.booth_id).ok()?,
            files: files.get(&product.booth_id).cloned().unwrap_or_default(),
            name: product.name,
            shop: product.shop,
            link: product.link,
        })
    });
    let orders = cache.load_orders()?.into_iter().filter_map(|(order, product)| Some((u64::try_from(order).ok()?, u64::try_from(product).ok()?)));
    Ok(Purchases::new(purchases, orders))
}

impl Snapshot {
    pub fn pending_lookup(&self, id: ItemId) -> Option<Lookup> {
        self.lookups_of(self.item(id)).pop()
    }

    pub fn pending_lookups(&self) -> Vec<Lookup> {
        self.lookups_of(self.items().iter().rev())
    }

    pub fn has_purchases(&self) -> bool {
        self.purchases.has_names()
    }

    pub fn unread_orders(&self, orders: &[u64]) -> Vec<u64> {
        self.purchases.unread_orders(orders)
    }

    pub fn missing_purchases(&self) -> Vec<Purchase> {
        let files = || self.catalog.files.iter().filter(|file| self.is_present(file.blob_id));
        let here: HashSet<ItemId> = files().map(|file| file.item_id).collect();
        let items = || self.items().iter().filter(|item| here.contains(&item.id));
        let linked = items().filter_map(|item| self.booth_id(item.id)).collect();
        let names = files().flat_map(|file| [Some(&file.file_name), file.display_name.as_ref(), file.extracted_from_path.as_ref()]);
        self.purchases.missing(&linked, &local_keys(names.flatten(), items().map(|item| &item.title)))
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
                let unpacked = names.iter().all(|name| download_name(name).is_none());
                let title = unpacked.then(|| format!("{}.zip", item.title));
                let purchase = self.purchases.product_of(title.as_ref().map_or(names.as_slice(), std::slice::from_ref));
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
                self.keep_page(&listing.page).ok();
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
        let products: Vec<StoredProduct> = purchases
            .iter()
            .filter_map(|purchase| {
                Some(StoredProduct {
                    booth_id: i64::try_from(purchase.id).ok()?,
                    name: purchase.name.clone(),
                    shop: purchase.shop.clone(),
                    link: purchase.link.clone(),
                })
            })
            .collect();
        self.cache.replace_purchases(&products, &files)?;
        self.reload_purchases()?;
        Arc::make_mut(&mut self.snapshot).reindex();
        let pending = self.snapshot.pending_lookups().into_iter();
        Ok(pending.filter(|lookup| lookup.purchased).map(|lookup| lookup.item_id).collect())
    }

    pub fn save_order(&mut self, order: u64, products: &[u64]) -> Result<(), StoreError> {
        let products: Vec<i64> = products.iter().filter_map(|product| i64::try_from(*product).ok()).collect();
        self.cache.save_order(i64::try_from(order).unwrap_or_default(), &products)
    }

    pub fn reload_purchases(&mut self) -> Result<(), StoreError> {
        Arc::make_mut(&mut self.snapshot).purchases = Arc::new(load_purchases(&mut self.cache)?);
        Ok(())
    }

    pub fn forget_purchases(&mut self) -> Result<(), StoreError> {
        self.cache.forget_orders()?;
        self.set_purchases(&[]).map(|_| ())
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
