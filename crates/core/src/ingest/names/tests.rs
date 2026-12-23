use super::*;

const CHINESE: CodePage = CodePage::SimplifiedChinese;

#[test]
fn shift_jis_names_misread_as_gbk_are_repaired() {
    let cases = [
        ("僒儞僾儖僪儗僗両.unitypackage", "サンプルドレス！.unitypackage"),
        ("僂乕儖儅僼儔乕_ver1.00", "ウールマフラー_ver1.00"),
        ("偒偣偐偊曽朄.txt", "きせかえ方法.txt"),
        ("怓堘偄.png", "色違い.png"),
        ("ReadMe_僒儞僾儖愢柧彂(jp).url", "ReadMe_サンプル説明書(jp).url"),
    ];
    for (broken, fixed) in cases {
        assert_eq!(repair_mojibake(broken, CHINESE).as_deref(), Some(fixed), "{broken}");
    }
}

#[test]
fn correct_japanese_chinese_and_ascii_names_are_left_alone() {
    for name in [
        "ひだまりぽに.unitypackage",
        "サンプルヘイロー",
        "ひだまりぱーかー for Chiffon",
        "冬物の制服セット",
        "会議資料2024kan.zip",
        "已适配SampleCrown",
        "24春季课程分享资料",
        "白真冬.zip",
        "mafuyu的evening裙子.unitypackage",
        "Outfit_v1.0.zip",
    ] {
        assert_eq!(repair_mojibake(name, CHINESE), None, "{name}");
    }
}

#[test]
fn kanji_only_mojibake_is_missed_on_purpose() {
    assert_eq!(repair_mojibake("婯栺", CHINESE), None);
}

#[test]
fn japanese_and_other_code_pages_never_repair() {
    assert_eq!(repair_mojibake("僒儞僾儖僪儗僗両", CodePage::Japanese), None);
    assert_eq!(repair_mojibake("僒儞僾儖僪儗僗両", CodePage::Other), None);
    assert_eq!(CodePage::from_ansi(936), CHINESE);
    assert_eq!(CodePage::from_ansi(932), CodePage::Japanese);
    assert_eq!(CodePage::from_ansi(1252), CodePage::Other);
}

#[test]
fn version_of_reads_the_notations_found_in_real_folders() {
    let cases = [
        ("ABC_M_01_v1.7.3", "1.7.3"),
        ("Tiny_Mafuyu_ver.1.00", "1.00"),
        ("Samplesan_glasses_V2.2.zip", "2.2"),
        ("Kipfel_3.1.0.zip", "3.1.0"),
        ("Ribbon1.4.zip", "1.4"),
        ("sample08_setA_ver1.05_20250102.zip", "1.05"),
        ("Karin_v1.21_20230102", "1.21"),
        ("SampleDynamicSystemV1_31", "1.31"),
        ("SampleSystemV1.2.1", "1.2.1"),
        ("SampleShader_1_6_2", "1.6.2"),
        ("forKipfel_ACC_Sample_bell_1_1.zip", "1.1"),
        ("sampleCat_Mafuyu_cianver1.0.0", "1.0.0"),
        ("abc_ma-sample-system-2_v1.1.0-rc.1", "1.1.0-rc.1"),
        ("AB_FANBOX_202501_ver1_0.zip", "1.0"),
        ("SampleGUI_v.2.0.8_JapaneseEdition", "2.0.8"),
        ("SAMPLEDROPS_mafuyu_1.2.unitypackage.zip", "1.2"),
        ("こぐまのぼうし3Dモデル1.01.zip", "1.01"),
        ("Mafuyu.Cian_BearStripeScarf_v1.0.0 (1).zip", "1.0.0"),
    ];
    for (name, version) in cases {
        assert_eq!(version_of(name).as_deref(), Some(version), "{name}");
    }
}

#[test]
fn names_without_a_version_have_none() {
    for name in ["Mafuyu_Hairpin.zip", "Silver2", "VRCX-0.psd", "3DSAMPLE", "Shinano", "20250102.zip"] {
        assert_eq!(version_of(name), None, "{name}");
    }
}

fn same_key(a: &str, b: &str) {
    let key = name_key(a);
    assert!(key.is_some(), "{a} has no key");
    assert_eq!(key, name_key(b), "{a} vs {b}");
}

#[test]
fn the_volumes_of_a_split_archive_belong_together() {
    same_key("Outfit_v1.2.part1.rar", "Outfit_v1.2.part2.rar");
    let volumes = ["a/Kikyo.part1.rar", "a/Kikyo.part02.rar", "a/Kikyo.rar", "a/kikyo.r00"];
    assert!(volumes.iter().all(|path| volume_stem(path).as_deref() == Some("a/kikyo")));
    assert_eq!(volume_stem("a/Kikyo.zip"), None);
    assert_eq!(title_of("Dress.R18"), "Dress.R18");
    assert_ne!(name_key("Princess_Dress.zip"), name_key("Princess_Dress.R18.zip"));
    assert_eq!(version_of("Outfit_v1.2.part1.rar").as_deref(), Some("1.2"));
    assert_eq!(title_of("Outfit_v1.2.part1.rar"), title_of("Outfit_v1.2.rar"));
}

#[test]
fn versions_duplicates_roles_and_avatars_do_not_change_the_key() {
    same_key("Outfit_v1.0.zip", "Outfit_v1.1");
    same_key("Mafuyu.Cian_BearStripeScarf_v1.0.0.unitypackage", "_BearStripeScarf_Materials_v1.0.0.unitypackage");
    same_key("SampleKnit_Prefab_Shinano_v1.0", "SampleKnit_Material_v1.0.zip");
    same_key("mini_Shirts_Shorts_Karin", "mini_Shirts_Shorts_Shinano.zip");
    same_key("stripe (1).zip", "stripe.zip");
    same_key("abc_ma-sample-system-2_v1.0.1.zip", "abc_ma-sample-system-2_v1.1.0-rc.1");
    same_key("SampleRomper_FullSet_Ver1.3.zip", "SampleRomper_Tex.zip");
    same_key("sample08_setA_ver1.05_20250102", "sample08_setA_ver1.24_20250303.zip");
    same_key("こぐまのぼうし3Dモデル1.01.zip", "こぐまのぼうし3Dモデル1.10");
    same_key("LongEarCap_PSD.psd", "LongEarCap_Material_v1.1.zip");
    same_key("sampleCat_Mafuyu_cianver1.0.0", "sampleCat.zip");
}

#[test]
fn different_products_keep_different_keys() {
    assert_ne!(name_key("SampleHeart_Fullset_Ver1.0.3.zip"), name_key("SampleSailorRemake_Fullset_Ver2.3.0.zip"));
    assert_ne!(name_key("Ribbon1.4.zip"), name_key("karin_ribbon_texture.zip"));
}

#[test]
fn keys_that_are_too_generic_or_only_an_avatar_are_not_offered() {
    for name in [
        "Material.zip",
        "Textures.zip",
        "Shinano",
        "kipfel",
        "Mafuyu_v3.0.6",
        "まふゆ",
        "1.zip",
        "2.zip",
        "白真冬.zip",
        "karin_ribbon_texture.zip",
    ] {
        assert_eq!(name_key(name), None, "{name}");
    }
}

#[test]
fn titles_drop_extensions_versions_and_duplicate_suffixes_but_keep_avatar_names() {
    let cases = [
        ("Mafuyu_v3.0.7.zip", "Mafuyu"),
        ("Mafuyu.Cian_BearStripeScarf_v1.0.0 (1).zip", "Mafuyu.Cian_BearStripeScarf"),
        ("sample08_setA_ver1.05_20250102.zip", "sample08_setA"),
        ("こぐまのぼうし3Dモデル1.01.zip", "こぐまのぼうし3Dモデル"),
        ("Kipfel_3.1.0", "Kipfel"),
        ("20250102.zip", "20250102"),
        ("Sample Muffler", "Sample Muffler"),
        ("SampleGUI_v.2.0.8_JapaneseEdition.zip", "SampleGUI_JapaneseEdition"),
        ("SampleWF_20230401_01_Core_2019.unitypackage", "SampleWF_01_Core_2019"),
        ("【SAMPLE】 Kipfel cloth Texture_A", "【SAMPLE】 Kipfel cloth Texture_A"),
        ("サンプルワンピ【フルセット】v2.6.unitypackage", "サンプルワンピ【フルセット】"),
        ("[Sample Collection] Winter Coat Mafuyu v1.0.unitypackage", "[Sample Collection] Winter Coat Mafuyu"),
    ];
    for (name, title) in cases {
        assert_eq!(title_of(name), title, "{name}");
    }
}

#[test]
fn tag_keys_fold_width_case_and_surrounding_space() {
    assert_eq!(tag_key(" ＢＬＡＣＫ "), "black");
    assert_eq!(tag_key("Black"), tag_key("black"));
    assert_eq!(tag_key("黑丝 "), tag_key("黑丝"));
    assert_ne!(tag_key("黑丝"), tag_key("黑丝袜"));
    assert_eq!(tag_key("ﾊｰﾄ"), tag_key("ハート"));
}

#[test]
fn words_split_camel_case_digits_and_wide_text() {
    assert_eq!(words("BearStripeScarf"), ["Bear", "Stripe", "Scarf"]);
    assert_eq!(words("forKipfel"), ["for", "Kipfel"]);
    assert_eq!(words("VRCXNoty"), ["VRCX", "Noty"]);
    assert_eq!(words("sample08"), ["sample", "08"]);
    assert_eq!(words("mafuyu的evening"), ["mafuyu", "的", "evening"]);
}
