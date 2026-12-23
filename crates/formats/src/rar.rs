use std::io::{ErrorKind, Read, Seek, SeekFrom};

use crate::archive::{ArchiveEntry, ArchiveError, decode_name};

const SIGNATURE_4: &[u8] = b"Rar!\x1a\x07\x00";
const SIGNATURE_5: &[u8] = b"Rar!\x1a\x07\x01\x00";
const LONGEST_SIZE: usize = 3;

const DAMAGED: ArchiveError = ArchiveError::Rar("it is damaged or incomplete");
const ENCRYPTED: ArchiveError = ArchiveError::Rar("its file names are encrypted");

pub fn list_rar(mut reader: impl Read + Seek) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let length = reader.seek(SeekFrom::End(0))?;
    reader.rewind()?;
    let mut signature = [0; 7];
    fill(&mut reader, &mut signature)?;
    if signature == SIGNATURE_4 {
        return list_4(reader, length);
    }
    let mut last = [0];
    fill(&mut reader, &mut last)?;
    if SIGNATURE_5.starts_with(&signature) && SIGNATURE_5.ends_with(&last) {
        return list_5(reader, length);
    }
    Err(ArchiveError::Rar("it is no RAR archive"))
}

fn fill(reader: &mut impl Read, bytes: &mut [u8]) -> Result<(), ArchiveError> {
    reader.read_exact(bytes).map_err(|error| match error.kind() {
        ErrorKind::UnexpectedEof => DAMAGED,
        _ => error.into(),
    })
}

fn skip(reader: &mut impl Seek, bytes: u64, length: u64) -> Result<(), ArchiveError> {
    let next = reader.stream_position()?.checked_add(bytes).filter(|next| *next <= length).ok_or(DAMAGED)?;
    reader.seek(SeekFrom::Start(next))?;
    Ok(())
}

fn list_5(mut reader: impl Read + Seek, length: u64) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    const FILE: u64 = 2;
    const ENCRYPTION: u64 = 4;
    const END: u64 = 5;
    let mut entries = Vec::new();
    loop {
        let mut crc = [0; 4];
        fill(&mut reader, &mut crc)?;
        let mut header = Vec::new();
        while header.last().is_none_or(|byte| byte & 0x80 != 0) {
            let mut byte = [0];
            fill(&mut reader, &mut byte)?;
            header.push(byte[0]);
            if header.len() > LONGEST_SIZE {
                return Err(DAMAGED);
            }
        }
        let start = header.len();
        let size = Fields(&header).vint().ok_or(DAMAGED)?;
        reader.by_ref().take(size).read_to_end(&mut header)?;
        if (header.len() - start) as u64 != size || crc32fast::hash(&header) != u32::from_le_bytes(crc) {
            return Err(DAMAGED);
        }
        let mut fields = Fields(&header[start..]);
        let (kind, flags) = fields.vint().zip(fields.vint()).ok_or(DAMAGED)?;
        let extra = if flags & 1 != 0 { fields.vint().ok_or(DAMAGED)? } else { 0 };
        let data = if flags & 2 != 0 { fields.vint().ok_or(DAMAGED)? } else { 0 };
        match kind {
            FILE if flags & 0x08 == 0 => {
                let continues = flags & 0x10 != 0;
                entries.extend(file_5(fields, extra, continues).ok_or(DAMAGED)?);
            }
            ENCRYPTION => return Err(ENCRYPTED),
            END => return Ok(entries),
            _ => {}
        }
        skip(&mut reader, data, length)?;
    }
}

fn file_5(mut fields: Fields, extra: u64, continues: bool) -> Option<Option<ArchiveEntry>> {
    let flags = fields.vint()?;
    let size = fields.vint()?;
    let _attributes = fields.vint()?;
    if flags & 2 != 0 {
        fields.take(4)?;
    }
    let crc = if flags & 4 != 0 { Some(fields.u32()?) } else { None };
    let _compression = fields.vint()?;
    let _system = fields.vint()?;
    let name = fields.vint()?;
    let name = fields.take(usize::try_from(name).ok()?)?;
    if flags & 1 != 0 {
        return Some(None);
    }
    let mut records = Fields(fields.0.get(fields.0.len().checked_sub(usize::try_from(extra).ok()?)?..)?);
    let mut encrypted = false;
    while !records.0.is_empty() {
        let size = records.vint()?;
        encrypted |= Fields(records.take(usize::try_from(size).ok()?)?).vint()? == 1;
    }
    Some(Some(ArchiveEntry {
        path: String::from_utf8_lossy(name).replace('\\', "/"),
        size,
        crc32: crc.filter(|_| !continues && !encrypted),
    }))
}

fn list_4(mut reader: impl Read + Seek, length: u64) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    const MAIN: u8 = 0x73;
    const FILE: u8 = 0x74;
    const SERVICE: u8 = 0x7a;
    const END: u8 = 0x7b;
    let mut entries = Vec::new();
    while reader.stream_position()? < length {
        let mut header = vec![0; 7];
        fill(&mut reader, &mut header)?;
        let mut fields = Fields(&header);
        let read = (fields.u16(), fields.u8(), fields.u16(), fields.u16());
        let (Some(crc), Some(kind), Some(flags), Some(size)) = read else {
            return Err(DAMAGED);
        };
        let rest = u64::from(size).checked_sub(7).ok_or(DAMAGED)?;
        reader.by_ref().take(rest).read_to_end(&mut header)?;
        if header.len() != usize::from(size) {
            return Err(DAMAGED);
        }
        let mut fields = Fields(&header[7..]);
        let mut data = 0;
        if flags & 0x8000 != 0 || kind == FILE || kind == SERVICE {
            data = u64::from(fields.u32().ok_or(DAMAGED)?);
        }
        match kind {
            MAIN if flags & 0x80 != 0 => return Err(ENCRYPTED),
            END => break,
            FILE => {
                if flags & 0x08 == 0 && crc32fast::hash(&header[2..]) as u16 != crc {
                    return Err(DAMAGED);
                }
                let (entry, high) = file_4(fields, flags).ok_or(DAMAGED)?;
                data |= high << 32;
                let directory = flags & 0xe0 == 0xe0;
                let continued = flags & 1 != 0;
                entries.extend(Some(entry).filter(|_| !directory && !continued));
            }
            MAIN | SERVICE | 0x75..=0x79 => {}
            _ => return Err(DAMAGED),
        }
        skip(&mut reader, data, length)?;
    }
    Ok(entries)
}

fn file_4(mut fields: Fields, flags: u16) -> Option<(ArchiveEntry, u64)> {
    let mut size = u64::from(fields.u32()?);
    let _system = fields.u8()?;
    let crc = fields.u32()?;
    let _time = fields.u32()?;
    let _version_and_method = fields.u16()?;
    let name = fields.u16()?;
    let _attributes = fields.u32()?;
    let mut packed_high = 0;
    if flags & 0x100 != 0 {
        packed_high = u64::from(fields.u32()?);
        size |= u64::from(fields.u32()?) << 32;
    }
    let name = fields.take(usize::from(name))?;
    let path = match name.iter().position(|byte| *byte == 0).filter(|_| flags & 0x200 != 0) {
        Some(end) => unpack_name(&name[..end], &name[end + 1..]),
        None => decode_name(name),
    };
    let entry = ArchiveEntry {
        path: path.replace('\\', "/"),
        size,
        crc32: Some(crc).filter(|_| flags & 2 == 0),
    };
    Some((entry, packed_high))
}

fn unpack_name(plain: &[u8], packed: &[u8]) -> String {
    let mut packed = packed.iter().copied();
    let high = packed.next().unwrap_or(0);
    let mut name: Vec<u16> = Vec::new();
    'name: while let Some(modes) = packed.next() {
        for shift in [6, 4, 2, 0] {
            let mode = (modes >> shift) & 3;
            let Some(first) = packed.next() else {
                break 'name;
            };
            match mode {
                0 => name.push(u16::from(first)),
                1 => name.push(u16::from_le_bytes([first, high])),
                2 => name.push(u16::from_le_bytes([first, packed.next().unwrap_or(0)])),
                _ => {
                    let (offset, high) = if first & 0x80 != 0 { (packed.next().unwrap_or(0), high) } else { (0, 0) };
                    for _ in 0..usize::from(first & 0x7f) + 2 {
                        let Some(byte) = plain.get(name.len()) else {
                            break;
                        };
                        name.push(u16::from_le_bytes([byte.wrapping_add(offset), high]));
                    }
                }
            }
        }
    }
    String::from_utf16_lossy(&name)
}

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn vint(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.u8()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
