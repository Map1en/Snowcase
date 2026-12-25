use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use unicode_normalization::UnicodeNormalization;

const POPULAR: &[(&str, &[&str])] = &[
    ("Airi", &["愛莉"]),
    ("Chiffon", &["シフォン"]),
    ("Chocolat", &["ショコラ"]),
    ("Cian", &["シアン"]),
    ("Grus", &["グルス"]),
    ("Hakka", &["薄荷"]),
    ("Imeris", &["イメリス"]),
    ("Karin", &["カリン"]),
    ("Kikyo", &["桔梗"]),
    ("Kipfel", &["キプフェル"]),
    ("Komano", &["狛乃"]),
    ("Kuronatu", &["クロナツ"]),
    ("Lapwing", &[]),
    ("Lasyusha", &["ラシューシャ"]),
    ("Leefa", &["リーファ"]),
    ("Lime", &["ライム"]),
    ("Mafuyu", &["真冬", "まふゆ", "mahuyu"]),
    ("Mamefriends", &["まめふれんず"]),
    ("Mamehinata", &["まめひなた"]),
    ("Manuka", &["マヌカ"]),
    ("Maya", &["舞夜"]),
    ("Milfy", &["ミルフィ"]),
    ("Milltina", &["ミルティナ"]),
    ("Minase", &["水瀬"]),
    ("Mizuki", &["瑞希"]),
    ("Rindo", &["竜胆"]),
    ("Rurune", &["ルルネ"]),
    ("Rusk", &["ラスク"]),
    ("Sapphy", &["サフィー"]),
    ("Selestia", &["セレスティア"]),
    ("Sephira", &["セフィラ"]),
    ("Shinano", &["しなの"]),
    ("Shinra", &["森羅"]),
    ("Wolferia", &["ウルフェリア"]),
];
pub(crate) const AVATAR_RULES: i32 = 1;
const ALSO_COMMON_WORDS: &[&str] = &["Lime", "Maya"];

pub(crate) fn spellings(name: &str) -> &'static [&'static str] {
    POPULAR.iter().find(|(known, _)| *known == name).map_or(&[], |(_, others)| others)
}

static WORDS: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
    let spelled = POPULAR.iter().flat_map(|(name, others)| others.iter().chain([name]).map(move |word| (word.to_lowercase(), *name)));
    spelled.filter(|(word, _)| word.is_ascii()).collect()
});

fn is_katakana(c: Option<char>) -> bool {
    c.is_some_and(|c| ('ァ'..='ヺ').contains(&c) || c == 'ー')
}

fn stands_alone(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        !is_katakana(word.chars().next())
            || !is_katakana(text[..at].chars().next_back()) && !is_katakana(text[at + word.len()..].chars().next())
    })
}

pub(crate) fn avatars_in(text: &str, found: &mut BTreeSet<&'static str>) {
    let text: String = text.nfkc().collect();
    if !text.is_ascii() {
        let written = |others: &[&str]| others.iter().any(|word| !word.is_ascii() && stands_alone(&text, word));
        found.extend(POPULAR.iter().filter(|(_, others)| written(others)).map(|(name, _)| *name));
    }
    let mut word = String::new();
    let mut before = ' ';
    let mut rest = text.chars().chain([' ']).peekable();
    while let Some(c) = rest.next() {
        let next_is_lower = rest.peek().is_some_and(char::is_ascii_lowercase);
        let starts_word = c.is_ascii_uppercase() && (before.is_ascii_lowercase() || next_is_lower);
        if starts_word || !c.is_ascii_alphabetic() {
            found.extend(WORDS.get(&word));
            word.clear();
        }
        if c.is_ascii_alphabetic() {
            word.push(c.to_ascii_lowercase());
        }
        before = c;
    }
}

pub(crate) fn only_certain(found: BTreeSet<&'static str>) -> BTreeSet<&'static str> {
    if found.iter().all(|name| ALSO_COMMON_WORDS.contains(name)) { BTreeSet::new() } else { found }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<&'static str> {
        let mut found = BTreeSet::new();
        avatars_in(text, &mut found);
        only_certain(found).into_iter().collect()
    }

    #[test]
    fn avatars_are_read_from_whole_words_in_real_file_names() {
        assert_eq!(read("SampleKimono_Prefab_Mafuyu_Cian_v1.0"), ["Cian", "Mafuyu"]);
        assert_eq!(read("MafuyuLongSocks"), ["Mafuyu"]);
        assert_eq!(read("SampleTech_MAFUYU_CIAN"), ["Cian", "Mafuyu"]);
        assert_eq!(read("sample_cloth_mahuyu"), ["Mafuyu"]);
        assert_eq!(read("VRCKikyo MANUKADress"), ["Kikyo", "Manuka"]);
        assert_eq!(read("Hotaru-まふゆ・シアン"), ["Cian", "Mafuyu"]);
        assert_eq!(read("ChocolatChiffonLimePlumSalt"), ["Chiffon", "Chocolat", "Lime"]);
        assert_eq!(read("ひだまりぱーかー for Chiffon"), ["Chiffon"]);
        assert_eq!(read("キプフェル専用"), ["Kipfel"]);
    }

    #[test]
    fn parts_of_words_and_words_with_another_meaning_are_left_out() {
        assert!(read("スライムの帽子").is_empty());
        assert!(read("Karina_Airing_Manukan").is_empty());
        assert!(read("Textures/Lime").is_empty());
        assert!(read("Maya").is_empty());
    }
}
