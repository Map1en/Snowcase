use snowcase_formats::FileKind;
use snowcase_store::{ConditionId, ConditionKind, Item, ItemId, StoredCondition};

use crate::ingest::avatars::spellings;
use super::query::base_name;
use super::{Filter, Hit, LicenseCondition, LicenseMarks, Part, Snapshot, shown_name};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    Words(Vec<String>),
    License(Vec<LicenseCondition>),
}

impl Rule {
    pub(crate) fn cleaned(self) -> Self {
        let Self::Words(words) = self else {
            return self;
        };
        let mut kept: Vec<String> = Vec::new();
        for word in words.iter().map(|word| word.trim()).filter(|word| !word.is_empty()) {
            if !kept.iter().any(|seen| seen.to_lowercase() == word.to_lowercase()) {
                kept.push(word.to_owned());
            }
        }
        Self::Words(kept)
    }

    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Words(words) => words.is_empty(),
            Self::License(terms) => terms.is_empty(),
        }
    }

    pub(crate) fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    pub id: ConditionId,
    pub kind: ConditionKind,
    pub name: String,
    pub rule: Rule,
}

impl Condition {
    pub(crate) fn restore(stored: StoredCondition) -> Option<Self> {
        let rule = serde_json::from_str(&stored.rule).ok()?;
        Some(Self { id: stored.id, kind: stored.kind, name: stored.name, rule })
    }
}

#[derive(Default)]
pub(super) struct Wanted {
    search: Option<String>,
    wearers: Vec<String>,
    parts: Vec<String>,
    tag: Option<String>,
}

impl Wanted {
    fn names_parts(&self) -> bool {
        self.search.is_some() || !self.parts.is_empty()
    }
}

impl Snapshot {
    pub fn conditions(&self) -> &[Condition] {
        &self.conditions
    }

    fn active<'a>(&'a self, filter: &'a Filter) -> impl Iterator<Item = &'a Condition> {
        self.conditions.iter().filter(|condition| filter.conditions.contains(&condition.id))
    }

    pub(super) fn wanted(&self, filter: &Filter) -> Wanted {
        let search = filter.search.trim().to_lowercase();
        let words = |kind| {
            self.active(filter)
                .filter(|condition| condition.kind == kind)
                .filter_map(|condition| match &condition.rule {
                    Rule::Words(words) => Some(words),
                    Rule::License(_) => None,
                })
                .flatten()
                .map(|word| word.to_lowercase())
                .collect::<Vec<_>>()
        };
        Wanted {
            search: (!search.is_empty()).then_some(search),
            wearers: words(ConditionKind::Wearer),
            parts: words(ConditionKind::Part),
            tag: filter.tag.and_then(|tag| self.tag(tag)).map(|tag| tag.name.clone()),
        }
    }

    pub(crate) fn looks_for_parts(&self, filter: &Filter) -> bool {
        let on_file = |tag| self.catalog.node_tags.iter().any(|link| link.tag_id == tag && link.blob_id.is_some());
        self.wanted(filter).names_parts() || filter.tag.is_some_and(on_file)
    }

    pub(crate) fn parts(&self, id: ItemId, filter: &Filter) -> Vec<Part> {
        let wanted = self.wanted(filter);
        self.item(id).map(|item| self.wanted_parts(item, &wanted)).unwrap_or_default()
    }

    fn wanted_parts(&self, item: &Item, wanted: &Wanted) -> Vec<Part> {
        let Some(tag) = &wanted.tag else {
            return self.named_parts(item, wanted);
        };
        let tagged = self.parts_where(item.id, |_, tags| tags.contains(&tag.as_str()));
        if !wanted.names_parts() {
            return tagged;
        }
        if tagged.is_empty() || self.tags_whole_item(item, tag) {
            return self.named_parts(item, wanted);
        }
        let called = |part: &Part, word: &String| {
            part.name().to_lowercase().contains(word) || part.tags.iter().any(|tag| tag.to_lowercase().contains(word))
        };
        let search: &[String] = wanted.search.as_slice();
        let fits = |part: &Part, whole: [bool; 2]| {
            [search, &wanted.parts]
                .into_iter()
                .zip(whole)
                .all(|(words, whole)| whole || words.is_empty() || words.iter().any(|word| called(part, word)))
        };
        let exact: Vec<Part> = tagged.iter().filter(|part| fits(part, [false; 2])).cloned().collect();
        if !exact.is_empty() {
            return exact;
        }
        let whole = [search, &wanted.parts].map(|words| words.iter().any(|word| self.names_whole_item(item, word)));
        tagged.into_iter().filter(|part| fits(part, whole)).collect()
    }

    fn tags_whole_item(&self, item: &Item, tag: &String) -> bool {
        self.item_tags(item.id).iter().any(|own| own.name == *tag)
    }

    fn words_name_whole_item(&self, item: &Item, wanted: &Wanted) -> bool {
        wanted.search.as_ref().is_none_or(|search| self.names_whole_item(item, search))
            && (wanted.parts.is_empty() || wanted.parts.iter().any(|word| self.names_whole_item(item, word)))
    }

    fn named_parts(&self, item: &Item, wanted: &Wanted) -> Vec<Part> {
        let in_kinds = |text: &str| wanted.parts.iter().any(|word| text.contains(word));
        match &wanted.search {
            None if wanted.parts.is_empty() => Vec::new(),
            None => self.parts_with(item.id, in_kinds),
            Some(search) if wanted.parts.is_empty() => self.parts_with(item.id, |text| text.contains(search)),
            Some(search) => {
                let kinds = self.parts_with(item.id, in_kinds);
                let both: Vec<Part> = kinds
                    .iter()
                    .filter(|part| {
                        part.name().to_lowercase().contains(search) || part.tags.iter().any(|tag| tag.to_lowercase().contains(search))
                    })
                    .cloned()
                    .collect();
                if !both.is_empty() {
                    both
                } else if !kinds.is_empty() && self.names_whole_item(item, search) {
                    kinds
                } else if wanted.parts.iter().any(|word| self.names_whole_item(item, word)) {
                    self.parts_with(item.id, |text| text.contains(search))
                } else {
                    Vec::new()
                }
            }
        }
    }

    pub(super) fn words_fit(&self, item: &Item, wanted: &Wanted) -> bool {
        let any = |words: &[String]| words.is_empty() || words.iter().any(|word| self.mentions(item, word));
        let search = wanted.search.as_ref();
        if !any(&wanted.wearers) || !any(&wanted.parts) || !search.is_none_or(|search| self.mentions(item, search)) {
            return false;
        }
        let on_part = wanted.tag.as_ref().is_some_and(|tag| {
            wanted.names_parts()
                && !self.tags_whole_item(item, tag)
                && !self.parts_where(item.id, |_, tags| tags.contains(&tag.as_str())).is_empty()
        });
        let both_words = search.is_some() && !wanted.parts.is_empty();
        !(on_part || both_words)
            || !self.wanted_parts(item, wanted).is_empty()
            || !on_part && self.words_name_whole_item(item, wanted)
    }

    pub fn reason(&self, id: ItemId, filter: &Filter) -> Option<Hit> {
        let wanted = self.wanted(filter);
        wanted.search.iter().chain(&wanted.parts).find_map(|word| self.hit(id, word)).or_else(|| {
            let tag = self.tag(filter.tag?)?;
            self.node_tags_of(id).find(|link| link.tag_id == tag.id).map(|link| self.tag_hit(tag, link))
        })
    }

    pub fn license_fit(&self, id: ItemId, filter: &Filter) -> Option<LicenseMarks> {
        let mut marks = match filter.license.as_slice() {
            [] => LicenseMarks::default(),
            terms => self.license_marks(id, terms)?,
        };
        let saved: Vec<&[LicenseCondition]> = self
            .active(filter)
            .filter_map(|condition| match &condition.rule {
                Rule::License(terms) => Some(terms.as_slice()),
                Rule::Words(_) => None,
            })
            .collect();
        if !saved.is_empty() {
            let fits = saved.iter().filter_map(|terms| self.license_marks(id, terms)).min_by_key(|marks| marks.unsure)?;
            marks.unsure |= fits.unsure;
            marks.notes |= fits.notes;
            marks.multiple |= fits.multiple;
        }
        Some(marks)
    }

    fn mentions(&self, item: &Item, word: &str) -> bool {
        self.titled(item, word) || self.hit(item.id, word).is_some()
    }

    fn titled(&self, item: &Item, word: &str) -> bool {
        let found = |text: &str| text.to_lowercase().contains(word);
        found(&item.title)
            || self.facts(item.id).is_some_and(|facts| {
                facts.shop.as_deref().is_some_and(found) || facts.store_titles.iter().any(|title| found(title))
            })
    }

    fn names_whole_item(&self, item: &Item, word: &str) -> bool {
        let found = |text: &str| text.to_lowercase().contains(word);
        let container = |file| {
            let kind = self.blob(file).map(|blob| FileKind::from(blob.kind));
            !matches!(kind, Some(FileKind::Image | FileKind::Model))
        };
        self.titled(item, word)
            || found(&item.note)
            || self.item_tags(item.id).iter().any(|tag| found(&tag.name))
            || self.facts(item.id).is_some_and(|facts| facts.attributes.iter().any(|(_, value)| found(value) || spellings(value).contains(&word)))
            || self.item_files(item.id).iter().any(|file| container(file.blob_id) && found(shown_name(file)))
            || self.located_packages(item.id).iter().any(|(_, _, summary)| {
                summary.lower.iter().any(|path| path.contains(word) && !base_name(path).contains(word))
            })
    }
}

#[cfg(test)]
mod tests;
