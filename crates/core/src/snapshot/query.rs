
use std::borrow::Cow;
use std::collections::HashMap;

use snowcase_formats::FileKind;
use snowcase_store::{BlobId, ConditionId, FacetKey, FacetNode, FolderId, Item, ItemFile, ItemId, NodeTag, ProjectId, RootId, Tag, TagId};

use super::conditions::Wanted;
use super::{LicenseCondition, Snapshot, shown_name};
use super::facts::tally;
use crate::ingest::avatars::spellings;
use crate::disk::natural_cmp;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Recent,
    Unsorted,
    Folder(FolderId),
    Root(RootId),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub scope: Scope,
    pub search: String,
    pub shop: Option<String>,
    pub tag: Option<TagId>,
    pub unlinked: bool,
    pub maybe_on_booth: bool,
    pub updates: bool,
    pub attribute: Option<(FacetKey, String)>,
    pub project: Option<ProjectId>,
    pub unused: bool,
    pub license: Vec<LicenseCondition>,
    pub conditions: Vec<ConditionId>,
}

impl Filter {
    pub fn search(search: &str) -> Self {
        Self {
            search: search.to_owned(),
            ..Self::default()
        }
    }

    pub fn scope(scope: Scope) -> Self {
        Self {
            scope,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    File(String),
    Package { file: String, package: String, path: String },
    PackageFolder { package: String, folder: String },
    Tag { name: String, file: Option<String> },
    Attribute(String),
    Note(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub node: FacetNode,
    pub path: String,
    pub preview: Option<String>,
    pub stands_alone: bool,
    pub tags: Vec<String>,
}

impl Part {
    pub fn name(&self) -> &str {
        base_name(&self.path)
    }
}

pub(super) fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SortKey {
    #[default]
    Added,
    Name,
    Shop,
    Version,
    Kind,
    Size,
    Booth,
}

pub struct Listed {
    pub rows: Vec<ItemId>,
    pub parts: Option<Vec<Vec<Part>>>,
}

impl Snapshot {
    pub fn query(&self, filter: &Filter, sort: SortKey) -> Vec<&Item> {
        let wanted = self.wanted(filter);
        let mut found: Vec<&Item> = self
            .catalog
            .items
            .iter()
            .filter(|item| self.matches(item, filter, &wanted))
            .collect();
        match sort {
            SortKey::Added => found.sort_by_key(|item| std::cmp::Reverse((item.created_at, item.id))),
            SortKey::Name => found.sort_by_key(|item| (item.title.to_lowercase(), item.id)),
            SortKey::Size => found.sort_by_key(|item| {
                std::cmp::Reverse((self.facts.get(&item.id).map_or(0, |facts| facts.size), item.id))
            }),
            SortKey::Shop => found.sort_by_cached_key(|item| {
                let shop = self.facts.get(&item.id).and_then(|facts| facts.shop.as_deref());
                (missing_last(shop), item.title.to_lowercase(), item.id)
            }),
            SortKey::Version => found.sort_by_cached_key(|item| {
                let version = self.facts.get(&item.id).and_then(|facts| facts.attribute(FacetKey::Version));
                (missing_last(version), item.title.to_lowercase(), item.id)
            }),
            SortKey::Kind => found.sort_by_cached_key(|item| {
                (missing_last(self.main_extension(item.id).as_deref()), item.title.to_lowercase(), item.id)
            }),
            SortKey::Booth => found.sort_by_cached_key(|item| {
                (self.booth_page(item.id).is_some(), item.title.to_lowercase(), item.id)
            }),
        }
        found
    }

    pub fn count(&self, scope: &Scope) -> usize {
        self.catalog
            .items
            .iter()
            .filter(|item| self.in_scope(item, scope))
            .count()
    }

    fn in_scope(&self, item: &Item, scope: &Scope) -> bool {
        let Some(facts) = self.facts.get(&item.id) else {
            return false;
        };
        match scope {
            Scope::All => true,
            Scope::Recent => item.created_at >= self.index.recent_since,
            Scope::Unsorted => facts.all_tags.is_empty() && facts.folders.is_empty(),
            Scope::Folder(folder) => facts.folders.contains(folder),
            Scope::Root(root) => facts.roots.contains(root),
        }
    }

    fn matches(&self, item: &Item, filter: &Filter, wanted: &Wanted) -> bool {
        let Some(facts) = self.facts.get(&item.id) else {
            return false;
        };
        self.in_scope(item, &filter.scope)
            && !(filter.unlinked && self.booth_page(item.id).is_some())
            && (!filter.maybe_on_booth || self.may_be_on_booth(item.id))
            && (!filter.updates || self.update_of(item.id).is_some())
            && filter.shop.as_ref().is_none_or(|shop| facts.shop.as_ref() == Some(shop))
            && filter.tag.is_none_or(|tag| facts.all_tags.contains(&tag))
            && filter.project.is_none_or(|project| self.uses(item.id).iter().any(|used| used.project == project))
            && (!filter.unused || self.usage_is_known() && self.is_unused(item.id))
            && filter.attribute.as_ref().is_none_or(|wanted| facts.attributes.contains(wanted))
            && self.license_fit(item.id, filter).is_some()
            && self.words_fit(item, wanted)
    }

    pub fn list(&self, filter: &Filter, sort: SortKey, reversed: bool) -> Listed {
        let mut rows: Vec<ItemId> = self.query(filter, sort).into_iter().map(|item| item.id).collect();
        if reversed {
            rows.reverse();
        }
        if !self.looks_for_parts(filter) {
            return Listed { rows, parts: None };
        }
        let mut found: Vec<(ItemId, Vec<Part>)> = rows.into_iter().map(|id| (id, self.parts(id, filter))).collect();
        if !filter.search.trim().is_empty() {
            found.sort_by_cached_key(|(id, parts)| self.relevance(*id, &filter.search, parts));
        }
        let (rows, parts) = found.into_iter().unzip();
        Listed { rows, parts: Some(parts) }
    }

    pub(crate) fn relevance(&self, id: ItemId, search: &str, parts: &[Part]) -> u8 {
        let needle = search.trim().to_lowercase();
        match self.item(id) {
            Some(item) if item.title.to_lowercase().contains(&needle) => 0,
            _ if parts.iter().any(|part| part.stands_alone) => 1,
            _ if !parts.is_empty() => 2,
            _ => 3,
        }
    }

    pub fn hit(&self, id: ItemId, search: &str) -> Option<Hit> {
        let needle = search.trim().to_lowercase();
        let facts = self.facts.get(&id)?;
        if needle.is_empty() {
            return None;
        }
        let found = |text: &str| text.to_lowercase().contains(&needle);
        let any_tag = facts.all_tags.iter().any(|tag| self.tag(*tag).is_some_and(|tag| found(&tag.name)));
        let tagged = self
            .node_tags_of(id)
            .filter(|_| any_tag)
            .find_map(|link| {
                self.tag(link.tag_id).filter(|tag| found(&tag.name)).map(|tag| self.tag_hit(tag, link))
            });
        let packaged = || {
            self.item_files(id).iter().find_map(|file| {
                let own = self.package_of(file).map(|summary| (shown_name(file), summary));
                let inside = self
                    .packages_in(file.blob_id)
                    .into_iter()
                    .map(|(member, summary)| (member.rsplit('/').next().unwrap_or(member), summary));
                own.into_iter().chain(inside).find_map(|(package, summary)| {
                    let mut matching = summary.paths.iter().zip(&summary.lower).filter(|(_, lower)| lower.contains(&needle));
                    let first = matching.next()?;
                    let named = |lower: &str| base_name(lower).contains(&needle);
                    if !named(first.1) && !matching.clone().any(|(_, lower)| named(lower)) {
                        let folder = first.0.split('/').find(|folder| folder.to_lowercase().contains(&needle)).unwrap_or(first.0);
                        return Some(Hit::PackageFolder { package: package.to_owned(), folder: folder.to_owned() });
                    }
                    let (path, _) = std::iter::once(first)
                        .chain(matching)
                        .filter(|(_, lower)| named(lower))
                        .find(|(_, lower)| lower.ends_with(".prefab"))
                        .unwrap_or(first);
                    Some(Hit::Package {
                        file: shown_name(file).to_owned(),
                        package: package.to_owned(),
                        path: path.clone(),
                    })
                })
            })
        };
        tagged
            .or_else(|| facts.file_names.iter().find(|name| found(name)).cloned().map(Hit::File))
            .or_else(packaged)
            .or_else(|| {
                facts
                    .attributes
                    .iter()
                    .find(|(_, value)| found(value) || spellings(value).contains(&needle.as_str()))
                    .map(|(_, value)| Hit::Attribute(value.clone()))
            })
            .or_else(|| self.item(id).filter(|item| found(&item.note)).map(|item| Hit::Note(item.note.clone())))
    }

    pub(super) fn tag_hit(&self, tag: &Tag, link: &NodeTag) -> Hit {
        let file = link.blob_id.and_then(|blob| {
            let file = self.item_file(link.item_id, blob)?;
            Some(link.inner_path.clone().unwrap_or_else(|| shown_name(file).to_owned()))
        });
        Hit::Tag { name: tag.name.clone(), file }
    }

    pub(crate) fn parts_with(&self, id: ItemId, found: impl Fn(&str) -> bool) -> Vec<Part> {
        self.parts_where(id, |name, tags| found(name) || tags.iter().any(|tag| found(&tag.to_lowercase())))
    }

    pub(super) fn parts_where(&self, id: ItemId, keep: impl Fn(&str, &[&str]) -> bool) -> Vec<Part> {
        let mut tagged: HashMap<(BlobId, Option<&str>), Vec<&str>> = HashMap::new();
        for link in self.node_tags_of(id) {
            if let (Some(blob), Some(tag)) = (link.blob_id, self.tag(link.tag_id)) {
                tagged.entry((blob, link.inner_path.as_deref())).or_default().push(&tag.name);
            }
        }
        let mut inside: HashMap<&str, usize> = HashMap::new();
        let mut parts: Vec<Part> = Vec::new();
        let part = |blob, inner: Option<Cow<str>>, path: &str, lower: &str, preview: Option<&String>, stands_alone| {
            let tags: Vec<&str> = tagged.get(&(blob, inner.as_deref())).cloned().unwrap_or_default();
            keep(base_name(lower), &tags).then(|| Part {
                tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
                node: FacetNode { item_id: id, blob_id: Some(blob), inner_path: inner.map(Cow::into_owned) },
                path: path.to_owned(),
                preview: preview.cloned(),
                stands_alone,
            })
        };
        for file in self.item_files(id) {
            let kind = self.blob(file.blob_id).map(|blob| FileKind::from(blob.kind));
            if let Some(kind @ (FileKind::Image | FileKind::Model)) = kind {
                let (blob, member) = self.home_of(file);
                let name = shown_name(file);
                parts.extend(part(blob, member.map(Cow::Borrowed), name, &name.to_lowercase(), None, kind == FileKind::Model));
            }
        }
        for (blob, member, summary) in self.located_packages(id) {
            for ((path, lower), preview) in summary.paths.iter().zip(&summary.lower).zip(&summary.previews) {
                let inner = match member {
                    Some(member) => Cow::Owned(format!("{member}!/{path}")),
                    None => Cow::Borrowed(path.as_str()),
                };
                let Some(part) = part(blob, Some(inner), path, lower, preview.as_ref(), lower.ends_with(".prefab")) else {
                    continue;
                };
                match inside.get(path.as_str()) {
                    None => {
                        inside.insert(path, parts.len());
                        parts.push(part);
                    }
                    Some(ix) if parts[*ix].tags.is_empty() && !part.tags.is_empty() => parts[*ix] = part,
                    Some(_) => {}
                }
            }
        }
        parts.sort_by(|a, b| {
            (!a.stands_alone, a.preview.is_none())
                .cmp(&(!b.stands_alone, b.preview.is_none()))
                .then_with(|| natural_cmp(a.name(), b.name()))
                .then_with(|| a.path.cmp(&b.path))
        });
        parts
    }

    pub fn main_file(&self, id: ItemId) -> Option<&ItemFile> {
        let size = |file: &ItemFile| self.blob(file.blob_id).map_or(0, |blob| blob.size);
        self.item_files(id)
            .iter()
            .max_by_key(|file| (file.extracted_from_blob_id.is_none(), size(file), std::cmp::Reverse(file.blob_id)))
    }

    pub fn main_extension(&self, id: ItemId) -> Option<String> {
        let name = shown_name(self.main_file(id)?);
        name.rsplit_once('.').map(|(_, extension)| extension.to_uppercase())
    }

    pub fn attribute_values(&self, key: FacetKey) -> impl Iterator<Item = &String> {
        self.facts.values().flat_map(|facts| &facts.attributes).filter(move |(known, _)| *known == key).map(|(_, value)| value)
    }

    pub fn avatars(&self) -> Vec<(String, usize)> {
        tally(self.attribute_values(FacetKey::Target).cloned())
    }

    pub fn shops(&self) -> Vec<(String, usize)> {
        tally(self.facts.values().filter_map(|facts| facts.shop.clone()))
    }
}

fn missing_last(value: Option<&str>) -> (bool, String) {
    (value.is_none(), value.unwrap_or_default().to_lowercase())
}
