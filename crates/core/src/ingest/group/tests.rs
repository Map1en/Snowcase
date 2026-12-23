use snowcase_formats::guess_kind;

use super::*;

struct Library {
    files: Vec<FoundFile>,
    listings: HashMap<String, Vec<ArchiveEntry>>,
}

impl Library {
    fn new() -> Self {
        Self {
            files: Vec::new(),
            listings: HashMap::new(),
        }
    }

    fn file(mut self, rel_path: &str, size: u64) -> Self {
        self.files.push(FoundFile {
            rel_path: rel_path.into(),
            size,
            modified_ms: 1,
            kind: guess_kind(rel_path.rsplit_once('.').map(|(_, ext)| ext)),
        });
        self
    }

    fn archive(self, rel_path: &str, members: &[(&str, u64)]) -> Self {
        let size = members.iter().map(|(_, size)| size).sum::<u64>() / 2 + 1;
        let mut this = self.file(rel_path, size);
        this.listings.insert(
            rel_path.into(),
            members
                .iter()
                .map(|(path, size)| ArchiveEntry {
                    path: (*path).into(),
                    size: *size,
                    crc32: Some(0),
                })
                .collect(),
        );
        this
    }

    fn plan(&self) -> Plan {
        plan(&self.files, &self.listings, &HashSet::new(), CodePage::SimplifiedChinese)
    }
}

fn shape(plan: &Plan) -> Vec<(String, Vec<String>)> {
    plan.groups
        .iter()
        .map(|group| {
            (
                group.title.clone(),
                group.files.iter().map(|file| file.rel_path.clone()).collect(),
            )
        })
        .collect()
}

fn titles(plan: &Plan) -> Vec<&str> {
    plan.groups.iter().map(|group| group.title.as_str()).collect()
}

#[test]
fn a_zip_and_its_extracted_folder_become_one_item_titled_after_the_zip() {
    let library = Library::new()
        .archive(
            "Blue_Sample_Dress.zip",
            &[("Blue_Sample_Dress/Blue_Sample_Dress.unitypackage", 900), ("Blue_Sample_Dress/body.png", 100)],
        )
        .file("Blue_Sample_Dress/Blue_Sample_Dress/Blue_Sample_Dress.unitypackage", 900)
        .file("Blue_Sample_Dress/Blue_Sample_Dress/body.png", 100);

    let plan = library.plan();

    assert_eq!(titles(&plan), ["Blue_Sample_Dress"]);
    let extracted: Vec<_> = plan.groups[0]
        .files
        .iter()
        .map(|file| file.extracted_from.as_ref().map(|(archive, member)| (archive.as_str(), member.as_str())))
        .collect();
    assert_eq!(
        extracted,
        [
            None,
            Some(("Blue_Sample_Dress.zip", "Blue_Sample_Dress/Blue_Sample_Dress.unitypackage")),
            Some(("Blue_Sample_Dress.zip", "Blue_Sample_Dress/body.png")),
        ]
    );
}

#[test]
fn folders_named_after_file_types_rejoin_their_zip_even_without_a_signal_of_their_own() {
    let library = Library::new()
        .archive(
            "Ribbon1.4.zip",
            &[("Ribbon.unitypackage", 500), ("PSD/Ribbon_plaid.psd", 3000), ("FBX/ribbon.fbx", 50), ("texture/ribbon.png", 80)],
        )
        .file("PSD/Ribbon_plaid.psd", 3000)
        .file("FBX/ribbon.fbx", 50)
        .file("texture/ribbon.png", 80);

    let plan = library.plan();

    assert_eq!(plan.groups.len(), 1);
    assert_eq!(plan.groups[0].title, "Ribbon");
    assert_eq!(plan.groups[0].files.len(), 4);
}

#[test]
fn different_versions_stay_apart_and_carry_their_version() {
    let library = Library::new()
        .file("Outfit_v1.0.unitypackage", 10)
        .file("Outfit_v1.1.unitypackage", 11)
        .archive("stripe.zip", &[("stripe.unitypackage", 5)])
        .archive("stripe (1).zip", &[("stripe.unitypackage", 5)]);

    let plan = library.plan();

    let mut found: Vec<_> = plan
        .groups
        .iter()
        .map(|group| (group.title.clone(), group.version.clone(), group.files.len()))
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            ("Outfit".into(), Some("1.0".into()), 1),
            ("Outfit".into(), Some("1.1".into()), 1),
            ("stripe".into(), None, 2),
        ]
    );
}

fn grouped(plan: &Plan) -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<String>> = plan
        .groups
        .iter()
        .map(|group| group.files.iter().map(|file| file.rel_path.clone()).collect())
        .collect();
    groups.sort();
    groups
}

#[test]
fn parts_of_one_version_and_unversioned_parts_still_join() {
    let library = Library::new()
        .file("SampleKnit_Material_v1.0.unitypackage", 10)
        .file("SampleKnit_Prefab_Shinano_v1.0.unitypackage", 11)
        .file("SampleRomper_FullSet_Ver1.3.unitypackage", 12)
        .file("SampleRomper_Tex.unitypackage", 13);

    let plan = library.plan();

    assert_eq!(
        grouped(&plan),
        [
            vec!["SampleKnit_Material_v1.0.unitypackage".to_owned(), "SampleKnit_Prefab_Shinano_v1.0.unitypackage".to_owned()],
            vec!["SampleRomper_FullSet_Ver1.3.unitypackage".to_owned(), "SampleRomper_Tex.unitypackage".to_owned()],
        ]
    );
}

#[test]
fn an_unversioned_part_does_not_chain_two_versions_together() {
    let library = Library::new()
        .file("RibbonKit_v1.0.unitypackage", 10)
        .file("RibbonKit_Tex.unitypackage", 11)
        .file("RibbonKit_v2.0.unitypackage", 12);

    let plan = library.plan();

    assert_eq!(
        grouped(&plan),
        [
            vec!["RibbonKit_Tex.unitypackage".to_owned(), "RibbonKit_v1.0.unitypackage".to_owned()],
            vec!["RibbonKit_v2.0.unitypackage".to_owned()],
        ]
    );
}

#[test]
fn a_folder_holding_several_archives_is_split_into_its_children() {
    let library = Library::new()
        .archive("winter-meeting/SampleMini_ver1.012.zip", &[("SampleMini_ver1.012.unitypackage", 400)])
        .archive("winter-meeting/sample_boushi_AB_ver1.00.zip", &[("sample_boushi_AB_ver1.00.unitypackage", 300)])
        .file("winter-meeting/SampleMini_ver1.012/SampleMini_ver1.012.unitypackage", 400)
        .file("winter-meeting/SampleMini_ver1.012/readme.pdf", 10)
        .file("winter-meeting/sample_boushi_AB_ver1.00/sample_boushi_AB_ver1.00.unitypackage", 300);

    let plan = library.plan();

    assert_eq!(
        shape(&plan),
        [
            (
                "SampleMini".into(),
                vec![
                    "winter-meeting/SampleMini_ver1.012.zip".into(),
                    "winter-meeting/SampleMini_ver1.012/SampleMini_ver1.012.unitypackage".into(),
                    "winter-meeting/SampleMini_ver1.012/readme.pdf".into(),
                ]
            ),
            (
                "sample_boushi_AB".into(),
                vec![
                    "winter-meeting/sample_boushi_AB_ver1.00.zip".into(),
                    "winter-meeting/sample_boushi_AB_ver1.00/sample_boushi_AB_ver1.00.unitypackage".into(),
                ]
            ),
        ]
    );
}

#[test]
fn a_folder_with_several_packages_but_at_most_one_archive_stays_whole() {
    let library = Library::new()
        .file("sample_bob1.4/sample_bob.unitypackage", 10)
        .file("sample_bob1.4/material.unitypackage", 10)
        .file("sample_bob1.4/clip,psd/sample_bob.psd", 10);

    let plan = library.plan();

    assert_eq!(titles(&plan), ["sample_bob"]);
    assert_eq!(plan.groups[0].files.len(), 3);
}

#[test]
fn an_avatar_folder_with_packages_in_subfolders_stays_whole() {
    let library = Library::new()
        .file("Mafuyu_v3.0.7/Unitypackage/Mafuyu_v3.0.7.unitypackage", 900)
        .file("Mafuyu_v3.0.7/Unitypackage/Mafuyu_Variant_v3.0.7.unitypackage", 900)
        .file("Mafuyu_v3.0.7/Textures/Body.psd", 300)
        .file("Mafuyu_v3.0.7/VRM/Mafuyu_VRM.vrm", 600);

    let plan = library.plan();

    assert_eq!(titles(&plan), ["Mafuyu"]);
    assert_eq!(plan.groups[0].files.len(), 4);
}

#[test]
fn an_archive_without_a_signal_does_not_swallow_the_products_it_bundles() {
    let library = Library::new()
        .archive("bundle/winter-meeting.7z", &[("SampleMini.zip", 400), ("apron.zip", 300)])
        .archive("bundle/SampleMini.zip", &[("SampleMini.unitypackage", 390)])
        .archive("bundle/apron.zip", &[("apron_accessories.unitypackage", 290)]);

    let plan = library.plan();

    assert_eq!(titles(&plan), ["SampleMini", "apron"]);
}

#[test]
fn a_name_that_is_only_an_avatar_does_not_merge_with_the_avatar_itself() {
    let library = Library::new()
        .file("Shinano/Sample_Coat_Shinano_v1.0.unitypackage", 50)
        .archive("Shinano_ver2.01.2.zip", &[("Shinano_ver2.01.2/Shinano.unitypackage", 800)]);

    let plan = library.plan();

    assert_eq!(titles(&plan), ["Shinano", "Shinano"]);
}

#[test]
fn a_generic_zip_joins_its_extracted_package_but_nothing_else() {
    let library = Library::new()
        .archive("Material.zip", &[("Material.unitypackage", 404)])
        .file("Material.unitypackage", 404)
        .archive("Textures.zip", &[("Textures/body.png", 900), ("Textures/body.psd", 900)]);

    let plan = library.plan();

    assert_eq!(
        shape(&plan),
        [
            ("Material".into(), vec!["Material.unitypackage".into(), "Material.zip".into()]),
            ("Textures".into(), vec!["Textures.zip".into()]),
        ]
    );
}

#[test]
fn obvious_non_assets_are_left_out_and_rar_is_reported() {
    let library = Library::new()
        .file("setup.exe", 10)
        .archive("Inter-4.1.zip", &[("Inter.ttf", 30)])
        .archive("emotions.zip", &[("happy.png", 30)])
        .file("photo.png", 10)
        .file("SAMPLE_CHOKER.rar", 10)
        .file("VRCX_noty.psd", 10);

    let plan = library.plan();

    assert_eq!(titles(&plan), ["VRCX_noty"]);
    assert_eq!(plan.unsupported, ["SAMPLE_CHOKER.rar"]);
}

#[test]
fn every_volume_of_a_split_archive_is_in_the_item() {
    let library = Library::new()
        .archive("Kikyo/Kikyo.part1.rar", &[("Kikyo.unitypackage", 300)])
        .archive("Kikyo/Kikyo.part2.rar", &[])
        .archive("Old.rar", &[("Old.unitypackage", 300)])
        .file("Old.r00", 10);

    let plan = library.plan();

    let files: Vec<Vec<&str>> = plan.groups.iter().map(|group| group.files.iter().map(|file| file.rel_path.as_str()).collect()).collect();
    assert_eq!(files.len(), 2);
    assert!(files.contains(&vec!["Kikyo/Kikyo.part1.rar", "Kikyo/Kikyo.part2.rar"]));
    assert!(files.contains(&vec!["Old.r00", "Old.rar"]));
}

#[test]
fn a_folder_of_another_version_is_no_copy_of_the_archive_even_if_most_files_are_the_same() {
    let shared = [("PSD/Hat.psd", 900), ("Readme.url", 100)];
    let inside: Vec<(String, u64)> =
        shared.iter().map(|(path, size)| (format!("Hat_v1.7.2/{path}"), *size)).chain([("Hat_v1.7.2/Hat_v1.7.2.unitypackage".into(), 210)]).collect();
    let inside: Vec<(&str, u64)> = inside.iter().map(|(path, size)| (path.as_str(), *size)).collect();
    let library = Library::new()
        .archive("Hat_v1.7.2.zip", &inside)
        .file("Hat_v1.7.3/Hat_v1.7.3.unitypackage", 205)
        .file("Hat_v1.7.3/PSD/Hat.psd", 900)
        .file("Hat_v1.7.3/Readme.url", 100);

    let plan = library.plan();

    let versions: Vec<_> = plan.groups.iter().map(|group| group.version.as_deref().unwrap()).collect();
    assert_eq!(versions, ["1.7.2", "1.7.3"]);
    assert!(plan.groups.iter().flat_map(|group| &group.files).all(|file| file.extracted_from.is_none()));
}

#[test]
fn a_versioned_folder_inside_the_archive_does_not_make_its_copy_another_version() {
    let library = Library::new()
        .archive("Hat_v2.0.zip", &[("Hat/lib_v1.3/Hat.unitypackage", 210), ("Hat/lib_v1.3/a.png", 100)])
        .file("Hat/lib_v1.3/Hat.unitypackage", 210)
        .file("Hat/lib_v1.3/a.png", 100);

    let plan = library.plan();

    assert_eq!(plan.groups.len(), 1);
    assert_eq!(plan.groups[0].files.iter().filter(|file| file.extracted_from.is_some()).count(), 2);
}

#[test]
fn mojibake_extracted_names_still_match_their_archive_and_get_a_display_name() {
    let library = Library::new()
        .archive("サンプルドレス_.zip", &[("サンプルドレス！.unitypackage", 77)])
        .file("僒儞僾儖僪儗僗両.unitypackage", 77);

    let plan = library.plan();

    assert_eq!(plan.groups.len(), 1);
    let extracted = plan.groups[0].files.iter().find(|file| file.extracted_from.is_some()).unwrap();
    assert_eq!(extracted.display_name.as_deref(), Some("サンプルドレス！.unitypackage"));
}
