use std::collections::HashMap;
use std::sync::Arc;

use snowcase_store::{BlobId, ItemFile, ItemId, PackageKey};

use super::Snapshot;
use crate::ingest::vn3::{Vn3Answer, Vn3Item, Vn3License, Vn3Term};

pub(super) type Licenses = HashMap<String, Vec<(String, Option<Arc<Vn3License>>)>>;

pub(super) fn record(licenses: &mut Licenses, key: PackageKey, license: Option<Arc<Vn3License>>) {
    let rows = licenses.entry(key.fingerprint).or_default();
    rows.retain(|(member, _)| *member != key.member);
    rows.push((key.member, license));
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemLicense<'a> {
    pub license: &'a Vn3License,
    pub file: &'a ItemFile,
    pub member: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LicenseCondition {
    pub item: Vn3Item,
    pub accepted: Vec<Vn3Answer>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LicenseMarks {
    pub unsure: bool,
    pub notes: bool,
    pub multiple: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Allow,
    Conditional,
    Deny,
    Unsure,
    Neutral,
}

impl Vn3Answer {
    pub fn tone(self) -> Tone {
        match self {
            Self::Allow | Self::AnyPurpose | Self::PublicAllowed | Self::DistributeAnyPurpose => Tone::Allow,
            Self::NonCommercialOnly
            | Self::NonCommercialOrCostRecovery
            | Self::LimitedAudience
            | Self::AllowSegregated
            | Self::BetweenUsers
            | Self::FreeOnly
            | Self::BoundByTerms
            | Self::FreeOnlyBoundByTerms
            | Self::FreeOnlyBetweenUsers
            | Self::AllowIfDistinguishable
            | Self::PrivateSelfOnly
            | Self::DistributeNonCommercial
            | Self::DistributeNonCommercialOrCostRecovery => Tone::Conditional,
            Self::Deny | Self::DenyExceptPrivate | Self::CreationDenied | Self::DistributionDenied => Tone::Deny,
            Self::AskOwner | Self::Unknown => Tone::Unsure,
            Self::NotApplicable | Self::CreditRequired | Self::CreditAppreciated | Self::CreditNotRequired => {
                Tone::Neutral
            }
        }
    }
}

impl Vn3License {
    pub fn answer(&self, item: Vn3Item) -> Vn3Answer {
        self.terms.iter().find(|term| term.item == item).map_or(Vn3Answer::Unknown, |term| term.answer)
    }

    pub fn self_use_limit(&self) -> Option<&Vn3Term> {
        self.terms.iter().find(|term| match term.item {
            Vn3Item::PersonalUse => term.answer != Vn3Answer::AnyPurpose,
            Vn3Item::SocialPlatformUpload
            | Vn3Item::GamePlatformUpload
            | Vn3Item::Adjustment
            | Vn3Item::Modification => term.answer != Vn3Answer::Allow,
            _ => false,
        })
    }

    fn fits(&self, conditions: &[LicenseCondition]) -> Option<bool> {
        let mut sure = true;
        for condition in conditions {
            match self.answer(condition.item) {
                Vn3Answer::AskOwner | Vn3Answer::Unknown => sure = false,
                answer if condition.accepted.contains(&answer) => {}
                _ => return None,
            }
        }
        Some(sure)
    }
}

impl Snapshot {
    pub(crate) fn license_scanned(&self, blob: BlobId, member: &str) -> bool {
        self.fingerprint(blob)
            .and_then(|fingerprint| self.licenses.get(fingerprint))
            .is_some_and(|rows| rows.iter().any(|(scanned, _)| scanned == member))
    }

    pub fn licenses_of(&self, id: ItemId) -> Vec<ItemLicense<'_>> {
        let mut found: Vec<ItemLicense<'_>> = Vec::new();
        for file in self.item_files(id) {
            let rows = self.fingerprint(file.blob_id).and_then(|fingerprint| self.licenses.get(fingerprint));
            for (member, license) in rows.into_iter().flatten() {
                let Some(license) = license.as_deref() else {
                    continue;
                };
                if !found.iter().any(|seen| seen.license == license) {
                    found.push(ItemLicense { license, file, member });
                }
            }
        }
        found
    }

    pub(crate) fn license_marks(&self, id: ItemId, conditions: &[LicenseCondition]) -> Option<LicenseMarks> {
        let licenses = self.licenses_of(id);
        if licenses.is_empty() {
            return Some(LicenseMarks { unsure: true, ..LicenseMarks::default() });
        }
        let mut marks = LicenseMarks { multiple: licenses.len() > 1, ..LicenseMarks::default() };
        let mut kept = false;
        for found in &licenses {
            if let Some(sure) = found.license.fits(conditions) {
                kept = true;
                marks.unsure |= !sure;
                marks.notes |= found.license.notes.is_some();
            }
        }
        kept.then_some(marks)
    }
}

#[cfg(test)]
mod tests;
