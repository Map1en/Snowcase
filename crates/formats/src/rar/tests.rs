use std::io::Cursor;

use super::*;

fn vint(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        bytes.push(if value > 0 { byte | 0x80 } else { byte });
        if value == 0 {
            return bytes;
        }
    }
}

fn block_5(body: &[u8]) -> Vec<u8> {
    let header = [vint(body.len() as u64), body.to_vec()].concat();
    [crc32fast::hash(&header).to_le_bytes().to_vec(), header].concat()
}

fn member_5(name: &str, data: &[u8], flags: u64, extra: &[u8]) -> Vec<u8> {
    let directory = name.ends_with('/');
    let name = name.trim_end_matches('/');
    let extra_size = if extra.is_empty() { Vec::new() } else { vint(extra.len() as u64) };
    let body = [
        vint(2),
        vint(flags | 2 | u64::from(!extra.is_empty())),
        extra_size,
        vint(data.len() as u64),
        vint(if directory { 1 } else { 4 }),
        vint(data.len() as u64),
        vint(if directory { 0x10 } else { 0x20 }),
        if directory { Vec::new() } else { crc32fast::hash(data).to_le_bytes().to_vec() },
        vint(0),
        vint(0),
        vint(name.len() as u64),
        name.as_bytes().to_vec(),
        extra.to_vec(),
    ];
    [block_5(&body.concat()), data.to_vec()].concat()
}

fn rar_5(members: &[Vec<u8>]) -> Vec<u8> {
    [SIGNATURE_5.to_vec(), block_5(&[1, 0, 0]), members.concat(), block_5(&[5, 0, 0])].concat()
}

fn block_4(kind: u8, flags: u16, body: &[u8]) -> Vec<u8> {
    let size = (body.len() + 7) as u16;
    let header = [&[kind][..], &flags.to_le_bytes(), &size.to_le_bytes(), body].concat();
    [&(crc32fast::hash(&header) as u16).to_le_bytes()[..], &header].concat()
}

fn member_4(name: &[u8], data: &[u8], flags: u16) -> Vec<u8> {
    let size = (data.len() as u32).to_le_bytes();
    let body = [
        &size[..],
        &size,
        &[2],
        &crc32fast::hash(data).to_le_bytes(),
        &0x5a21_0000u32.to_le_bytes(),
        &[20, 0x30],
        &(name.len() as u16).to_le_bytes(),
        &0x20u32.to_le_bytes(),
        name,
    ];
    [block_4(0x74, flags | 0x8000, &body.concat()), data.to_vec()].concat()
}

fn rar_4(members: &[Vec<u8>]) -> Vec<u8> {
    [SIGNATURE_4.to_vec(), block_4(0x73, 0, &[0; 6]), members.concat(), block_4(0x7b, 0x4000, &[])].concat()
}

fn listed(bytes: &[u8]) -> Vec<(String, u64, Option<u32>)> {
    list_rar(Cursor::new(bytes)).unwrap().into_iter().map(|entry| (entry.path, entry.size, entry.crc32)).collect()
}

fn samples() -> [(&'static str, Vec<u8>); 2] {
    let name = "Outfit\\服.unitypackage";
    let mut unicode = vec![0x67];
    for units in name.encode_utf16().collect::<Vec<_>>().chunks(4) {
        unicode.push(0b1010_1010);
        unicode.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    }
    let plain: Vec<u8> = name.chars().map(|c| if c.is_ascii() { c as u8 } else { b'_' }).collect();
    let packed_name = [plain.as_slice(), &[0], &unicode].concat();
    let five = [member_5("Outfit/", b"", 0, &[]), member_5("Outfit/服.unitypackage", b"package!", 0, &[]), member_5("a.txt", b"", 0, &[])];
    let four = [member_4(&packed_name, b"package!", 0x200), member_4(b"a.txt", b"", 0), member_4(b"Outfit", b"", 0xe0)];
    [("five.rar", rar_5(&five)), ("four.rar", rar_4(&four))]
}

#[test]
fn both_generations_list_their_files_with_size_and_crc() {
    let expected = [
        ("Outfit/服.unitypackage".to_owned(), 8, Some(crc32fast::hash(b"package!"))),
        ("a.txt".to_owned(), 0, Some(0)),
    ];
    for (name, bytes) in samples() {
        assert_eq!(listed(&bytes), expected, "{name}");
    }
}

#[test]
fn packed_names_can_repeat_the_plain_name() {
    let plain = b"Shop_Outfit.txt";
    assert_eq!(unpack_name(plain, &[0x67, 0b1100_0000, 13]), "Shop_Outfit.txt");
    assert_eq!(unpack_name(b"ab_d", &[0x30, 0b0000_0100, b'a', b'b', 0x42, b'd']), "ab\u{3042}d");
    assert_eq!(unpack_name(b"\x40\x41\x42", &[0x30, 0b1100_0000, 0x81, 2]), "\u{3042}\u{3043}\u{3044}");
}

#[test]
fn a_checksum_that_does_not_belong_to_the_whole_file_is_left_out() {
    let encryption = [3, 1, 0, 0];
    let five = rar_5(&[member_5("split.psd", b"part", 0x10, &[]), member_5("locked.psd", b"part", 0, &encryption)]);
    assert_eq!(listed(&five), [("split.psd".to_owned(), 4, None), ("locked.psd".to_owned(), 4, None)]);
    let four = rar_4(&[member_4(b"split.psd", b"part", 2)]);
    assert_eq!(listed(&four), [("split.psd".to_owned(), 4, None)]);
    let next = [rar_5(&[member_5("split.psd", b"rest", 0x08, &[])]), rar_4(&[member_4(b"split.psd", b"rest", 1)])];
    assert!(next.iter().all(|volume| listed(volume).is_empty()), "the first volume already lists it");
}

#[test]
fn damaged_cut_off_and_encrypted_archives_are_errors_and_never_panic() {
    let message = |bytes: &[u8]| list_rar(Cursor::new(bytes)).map(|_| ()).unwrap_err().to_string();
    assert!(message(b"PK\x03\x04 a zip file").contains("no RAR"));
    assert!(message(&[SIGNATURE_5, &block_5(&[4, 0, 0, 0, 15])].concat()).contains("encrypted"));
    assert!(message(&[SIGNATURE_4, &block_4(0x73, 0x80, &[0; 6])].concat()).contains("encrypted"));
    assert!(message(&[SIGNATURE_5, &[0xff; 64]].concat()).contains("damaged"));
    for (name, bytes) in samples() {
        for end in 0..bytes.len() - 7 {
            list_rar(Cursor::new(&bytes[..end])).ok();
        }
        assert!(message(&bytes[..bytes.len() / 2]).contains("damaged"), "{name}");
        for at in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0xff;
            list_rar(Cursor::new(damaged)).ok();
        }
    }
}
