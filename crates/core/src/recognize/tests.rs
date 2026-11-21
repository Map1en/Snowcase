use super::*;

fn of(title: &str, files: &[&str]) -> (Option<&'static str>, Vec<&'static str>) {
    let found = recognize(title, files);
    (found.category, found.targets)
}

#[test]
fn outfits_name_the_avatars_they_fit() {
    assert_eq!(
        of("BearRibbonPoncho", &["Mafuyu.Cian_BearRibbonPoncho_v1.0.0.unitypackage"]),
        (Some("outfit"), vec!["Mafuyu", "Cian"])
    );
    assert_eq!(of("Sample_Bikini_Mafuyu", &["Sample_Bikini_Mafuyu.zip"]), (Some("outfit"), vec!["Mafuyu"]));
    assert_eq!(
        of("Sample_Dress_Shinano", &["Sample_Dress_Shinano_v1.0.unitypackage"]),
        (Some("outfit"), vec!["Shinano"])
    );
    assert_eq!(of("見本セーラー", &["見本セーラー_真冬.zip"]), (Some("outfit"), vec!["Mafuyu"]));
}

#[test]
fn a_short_avatar_name_only_counts_as_a_whole_word() {
    assert_eq!(of("PLUMSAMPLE", &["PLUMSAMPLE.unitypackage"]).1, Vec::<&str>::new());
    assert_eq!(of("Ribbon_Plum", &["Ribbon_Plum.unitypackage"]), (Some("accessory"), vec!["Plum"]));
}

#[test]
fn an_avatar_name_in_a_picture_does_not_mean_it_fits() {
    assert_eq!(of("Choker", &["Choker.unitypackage", "Lime.png"]), (Some("accessory"), vec![]));
}

#[test]
fn an_avatar_itself_is_a_body_and_fits_nobody() {
    assert_eq!(of("Mafuyu", &["Mafuyu_v3.0.7.unitypackage", "Mafuyu_VRM.vrm"]), (Some(AVATAR), vec![]));
    assert_eq!(of("Kipfel", &["Kipfel_3.1.0.zip"]), (Some(AVATAR), vec![]));
}

#[test]
fn kinds_come_from_words_with_tools_winning_over_textures() {
    assert_eq!(of("ひだまりぽに", &[]).0, Some("hair"));
    assert_eq!(of("poi_Toon", &["poi_Toon_9.0.0.zip"]).0, Some("shader"));
    assert_eq!(of("SampleSystem", &[]).0, Some("gimmick"));
    assert_eq!(of("Samplesan_glasses", &[]).0, Some("accessory"));
    assert_eq!(of("SampleDeleterWithTexture", &[]).0, Some("tool"));
    assert_eq!(of("【Nail&Ring】SAMPLEDROPS", &[]).0, Some("accessory"));
    assert_eq!(of("Hair_Ribbon", &[]).0, Some("accessory"));
    assert_eq!(of("BearRibbonPoncho", &[]).0, Some("outfit"));
    assert_eq!(of("sampleglasses_fullset", &[]).0, Some("accessory"));
    assert_eq!(of("ベレー帽", &[]).0, Some("accessory"));
    assert_eq!(of("uniform_texture_red_white", &[]).0, Some("outfit"));
    assert_eq!(of("VRC-Gesture-Manager-master", &[]).0, Some("tool"));
    assert_eq!(of("mafuyu的evening裙子", &[]), (Some("outfit"), vec!["Mafuyu"]));
}

#[test]
fn nothing_is_guessed_without_a_known_word() {
    assert_eq!(of("stripe", &["stripe.zip"]), (None, vec![]));
    assert_eq!(of("黒猫通りのサンプル亭", &[]), (None, vec![]));
}

#[test]
fn the_title_decides_the_kind_before_the_files_do() {
    assert_eq!(of("Blue_Sample_Dress", &["Hair_Ribbon.unitypackage"]).0, Some("outfit"));
    assert_eq!(of("Blue_Sample", &["Blue_Sample_Dress.unitypackage"]).0, Some("outfit"));
}
