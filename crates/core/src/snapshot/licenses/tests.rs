use super::*;
use crate::ingest::vn3::Vn3Origin;

fn license(answers: &[(Vn3Item, Vn3Answer)], notes: Option<&str>) -> Vn3License {
    let terms = Vn3Item::ALL
        .iter()
        .map(|&item| {
            let answer = answers.iter().find(|(set, _)| *set == item).map_or(
                if item == Vn3Item::PersonalUse { Vn3Answer::AnyPurpose } else { Vn3Answer::Allow },
                |(_, answer)| *answer,
            );
            Vn3Term { item, answer, raw: String::new() }
        })
        .collect();
    Vn3License {
        license_version: "1.10".into(),
        origin: Vn3Origin::Template,
        terms,
        notes: notes.map(str::to_owned),
    }
}

fn wants(item: Vn3Item, accepted: &[Vn3Answer]) -> LicenseCondition {
    LicenseCondition { item, accepted: accepted.to_vec() }
}

#[test]
fn only_an_official_answer_left_unchecked_rules_a_license_out() {
    let terms = license(
        &[
            (Vn3Item::ThirdPartyUpload, Vn3Answer::LimitedAudience),
            (Vn3Item::Outsourcing, Vn3Answer::AskOwner),
            (Vn3Item::VideoAndStreaming, Vn3Answer::Unknown),
        ],
        None,
    );
    let public = wants(Vn3Item::ThirdPartyUpload, &[Vn3Answer::PublicAllowed]);
    let limited = wants(Vn3Item::ThirdPartyUpload, &[Vn3Answer::PublicAllowed, Vn3Answer::LimitedAudience]);
    let outsourcing = wants(Vn3Item::Outsourcing, &[Vn3Answer::Allow]);
    let streaming = wants(Vn3Item::VideoAndStreaming, &[Vn3Answer::Allow]);

    assert_eq!(terms.fits(&[public]), None);
    assert_eq!(terms.fits(std::slice::from_ref(&limited)), Some(true));
    assert_eq!(terms.fits(&[limited.clone(), outsourcing]), Some(false));
    assert_eq!(terms.fits(&[limited, streaming]), Some(false));
}

#[test]
fn self_use_names_the_first_term_that_is_not_a_plain_allow() {
    assert_eq!(license(&[(Vn3Item::CorporateUse, Vn3Answer::Deny)], None).self_use_limit(), None);
    let limited = license(
        &[(Vn3Item::PersonalUse, Vn3Answer::NonCommercialOnly), (Vn3Item::Adjustment, Vn3Answer::AskOwner)],
        None,
    );
    assert_eq!(limited.self_use_limit().map(|term| term.item), Some(Vn3Item::PersonalUse));
}
