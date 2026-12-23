use std::collections::{BTreeSet, HashMap};

use snowcase_store::{ItemId, Tag, TagId};

use super::Snapshot;
use crate::ingest::names::tag_key;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagUse {
    pub tag: Tag,
    pub items: usize,
    pub files: usize,
    pub last_use: i64,
    pub near: Vec<Tag>,
}

pub(super) fn title_words(title: &str) -> BTreeSet<String> {
    title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= if word.is_ascii() { 3 } else { 2 })
        .map(str::to_owned)
        .collect()
}

fn near(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.chars().count() >= 2 && long.contains(short)
}

impl Snapshot {
    pub fn tags(&self) -> &[Tag] {
        &self.catalog.tags
    }

    pub fn tag_with_name(&self, name: &str) -> Option<&Tag> {
        let key = tag_key(name);
        self.catalog.tags.iter().find(|tag| tag.key == key)
    }

    pub fn tag_uses(&self) -> Vec<TagUse> {
        let tags = &self.catalog.tags;
        let mut used: HashMap<TagId, (BTreeSet<ItemId>, usize, i64)> = HashMap::new();
        for link in &self.catalog.node_tags {
            let (items, files, last_use) = used.entry(link.tag_id).or_default();
            items.insert(link.item_id);
            *files += usize::from(link.blob_id.is_some());
            *last_use = link.id.0.max(*last_use);
        }
        tags.iter()
            .map(|tag| {
                let (items, files, last_use) = used.remove(&tag.id).unwrap_or_default();
                TagUse {
                    tag: tag.clone(),
                    items: items.len(),
                    files,
                    last_use,
                    near: tags.iter().filter(|other| other.id != tag.id && near(&other.key, &tag.key)).cloned().collect(),
                }
            })
            .collect()
    }

    pub fn suggest_tags(&self, draft: &str, id: ItemId) -> Vec<(&Tag, usize)> {
        let key = tag_key(draft);
        let mut related: HashMap<TagId, usize> = HashMap::new();
        for item in self.related_items(id) {
            for tag in self.facts.get(&item).into_iter().flat_map(|facts| &facts.all_tags) {
                *related.entry(*tag).or_default() += 1;
            }
        }
        let mut tags: Vec<(&Tag, usize)> = self
            .tag_counts()
            .into_iter()
            .filter(|(tag, _)| {
                key.is_empty()
                    || tag.key != key
                        && (tag.key.contains(&key) && key.chars().count() >= 2 || key.contains(&tag.key))
            })
            .collect();
        let rank = |(tag, count): &(&Tag, usize)| std::cmp::Reverse((related.get(&tag.id).copied().unwrap_or_default(), *count));
        tags.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.0.name.cmp(&b.0.name)));
        tags
    }

    fn related_items(&self, id: ItemId) -> BTreeSet<ItemId> {
        let shop = self.facts.get(&id).and_then(|facts| self.index.shops.get(facts.shop.as_ref()?));
        let words = self.item(id).map(|item| title_words(&item.title)).unwrap_or_default();
        let named = words.iter().filter_map(|word| self.index.words.get(word));
        shop.into_iter().chain(named).flatten().copied().filter(|other| *other != id).collect()
    }
}
