use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use snowcase_booth::{Purchase, order_url};
use unicode_normalization::UnicodeNormalization;

use crate::ingest::names::title_of;
use crate::lookup::{download_key, download_name, loose};

mod sync;

pub use sync::{AccountReader, SyncError};

type Owners = HashMap<String, Option<u64>>;

#[derive(Debug, Default)]
pub(crate) struct Purchases {
    products: BTreeMap<u64, Purchase>,
    orders: HashMap<u64, u64>,
    exact: Owners,
    close: Owners,
}

fn name_key(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or(name).nfkc().collect::<String>().to_lowercase()
}

pub(crate) fn local_keys<'a>(files: impl Iterator<Item = &'a String>, titles: impl Iterator<Item = &'a String>) -> HashSet<String> {
    let unpacked = |name: &str| loose(&title_of(name));
    let files = files.flat_map(|name| {
        let model = name.to_lowercase().ends_with(".fbx").then(|| unpacked(name));
        [Some(name_key(name)), download_key(name), model]
    });
    files.flatten().chain(titles.map(|title| unpacked(title))).collect()
}

impl Purchases {
    pub(crate) fn new(products: impl Iterator<Item = Purchase>, orders: impl Iterator<Item = (u64, u64)>) -> Self {
        let mut purchases = Self { orders: orders.map(|(order, product)| (product, order)).collect(), ..Self::default() };
        let own = |known: &mut Owners, key: String, id: u64| {
            known.entry(key).and_modify(|owner| *owner = owner.filter(|owner| *owner == id)).or_insert(Some(id));
        };
        for product in products {
            for file in &product.files {
                own(&mut purchases.exact, name_key(file), product.id);
                if let Some(key) = download_key(file) {
                    own(&mut purchases.close, key, product.id);
                }
            }
            purchases.products.insert(product.id, product);
        }
        purchases
    }

    pub(crate) fn files_of(&self, product: u64) -> Option<&[String]> {
        self.products.get(&product).map(|product| product.files.as_slice())
    }

    pub(crate) fn has_names(&self) -> bool {
        self.products.values().any(|product| !product.name.is_empty())
    }

    pub(crate) fn unread_orders(&self, orders: &[u64]) -> Vec<u64> {
        let known: HashSet<&u64> = self.orders.values().collect();
        orders.iter().copied().filter(|order| !known.contains(order)).collect()
    }

    pub(crate) fn product_of(&self, names: &[String]) -> Option<u64> {
        let only = |known: &Owners, key: fn(&str) -> Option<String>| {
            let mut found = names.iter().filter_map(|name| known.get(&key(name)?));
            let first = found.next()?;
            found.all(|other| other == first).then_some(*first)?
        };
        only(&self.exact, |name| download_name(name).map(name_key)).or_else(|| only(&self.close, download_key))
    }

    pub(crate) fn missing(&self, linked: &HashSet<u64>, local: &HashSet<String>) -> Vec<Purchase> {
        let found = |known: &Owners, key: Option<String>, id: u64| {
            let key = key.filter(|key| local.contains(key))?;
            Some(known.get(&key) == Some(&Some(id)))
        };
        let is_here = |product: &Purchase| {
            let hits: Vec<Option<bool>> = product
                .files
                .iter()
                .map(|file| found(&self.exact, Some(name_key(file)), product.id).max(found(&self.close, download_key(file), product.id)))
                .collect();
            hits.contains(&Some(true)) || hits.iter().all(Option::is_some)
        };
        let mut missing: Vec<Purchase> = self
            .products
            .values()
            .filter(|product| !product.name.is_empty() && !linked.contains(&product.id) && !is_here(product))
            .cloned()
            .collect();
        missing.sort_by_key(|product| Reverse(self.orders.get(&product.id)));
        for product in &mut missing {
            if let Some(order) = self.orders.get(&product.id) {
                product.link = order_url(*order);
            }
        }
        missing
    }
}
