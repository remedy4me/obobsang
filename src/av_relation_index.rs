//! Native unencrypted storage/av/relations.msgpack: map[string][]string,
//! keyed by destination AV. Decode only this shape. Keep other entries in
//! their original order and never repair a malformed index by overwriting it.
use crate::{Error, Result};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashSet;

const PATH: &str = "storage/av/relations.msgpack";
const BAD: Error = Error::Invalid("数据库关联索引无效，无法安全添加关联");
const LIMIT: usize = 8 * 1024 * 1024;
type Entries<'a> = Vec<(&'a str, Option<Vec<&'a str>>)>;

fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (bytes, rest) = data.split_at_checked(n).ok_or(BAD)?;
    *data = rest;
    Ok(bytes)
}
fn length(data: &mut &[u8], short: u8, long: u8) -> Result<usize> {
    let tag = take(data, 1)?[0];
    let size = match tag {
        0xa0..=0xbf if short == 0xa0 => return Ok(usize::from(tag & 31)),
        0xd9 if short == 0xa0 => 1,
        _ if tag & 0xf0 == short && short != 0xa0 => return Ok(usize::from(tag & 15)),
        _ if tag == long => 2,
        _ if tag == long + 1 => 4,
        _ => return Err(BAD),
    };
    Ok(take(data, size)?
        .iter()
        .fold(0, |a, &b| (a << 8) | usize::from(b)))
}
fn string<'a>(data: &mut &'a [u8]) -> Result<&'a str> {
    let n = length(data, 0xa0, 0xda)?;
    if !(1..=256).contains(&n) {
        return Err(BAD);
    }
    let id = std::str::from_utf8(take(data, n)?).map_err(|_| BAD)?;
    if !valid(id) {
        return Err(BAD);
    }
    Ok(id)
}
fn valid(id: &str) -> bool {
    (1..=256).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn decode(mut data: &[u8]) -> Result<Entries<'_>> {
    let n = length(&mut data, 0x80, 0xde)?;
    if n > 100_000 {
        return Err(BAD);
    }
    let mut entries = vec![];
    let mut keys = HashSet::new();
    let mut total = 0usize;
    for _ in 0..n {
        let key = string(&mut data)?;
        if !keys.insert(key) {
            return Err(BAD);
        }
        if data.first() == Some(&0xc0) {
            take(&mut data, 1)?;
            entries.push((key, None));
            continue;
        }
        let count = length(&mut data, 0x90, 0xdc)?;
        total = total.checked_add(count).ok_or(BAD)?;
        if total > 500_000 {
            return Err(BAD);
        }
        let mut ids = vec![];
        let mut seen = HashSet::new();
        for _ in 0..count {
            let id = string(&mut data)?;
            if !seen.insert(id) {
                return Err(BAD);
            }
            ids.push(id);
        }
        entries.push((key, Some(ids)));
    }
    if !data.is_empty() {
        return Err(BAD);
    }
    Ok(entries)
}

fn header(out: &mut Vec<u8>, len: usize, short: u8, long: u8) {
    if len < 16 || short == 0xa0 && len < 32 {
        out.push(short | len as u8)
    } else if short == 0xa0 && len < 256 {
        out.extend([0xd9, len as u8])
    } else if len <= 65535 {
        out.push(long);
        out.extend((len as u16).to_be_bytes())
    } else {
        out.push(long + 1);
        out.extend((len as u32).to_be_bytes())
    }
}
fn encode(entries: &Entries<'_>) -> Result<Vec<u8>> {
    fn write(out: &mut Vec<u8>, id: &str) {
        header(out, id.len(), 0xa0, 0xda);
        out.extend(id.as_bytes());
    }
    let mut out = vec![];
    header(&mut out, entries.len(), 0x80, 0xde);
    for (key, value) in entries {
        write(&mut out, key);
        if let Some(ids) = value {
            header(&mut out, ids.len(), 0x90, 0xdc);
            for id in ids {
                write(&mut out, id)
            }
        } else {
            out.push(0xc0)
        }
    }
    if out.len() > LIMIT {
        return Err(BAD);
    }
    decode(&out)?;
    Ok(out)
}

fn add<'a>(entries: &mut Entries<'a>, src: &'a str, dest: &'a str) -> bool {
    if let Some((_, ids)) = entries.iter_mut().find(|(k, _)| *k == dest) {
        let ids = ids.get_or_insert_with(Vec::new);
        if ids.contains(&src) {
            return false;
        }
        ids.push(src);
    } else {
        entries.push((dest, Some(vec![src])))
    }
    true
}

pub(super) fn update(
    db: &Connection,
    workspace: i64,
    src: &str,
    dest: &str,
    two_way: bool,
) -> Result<()> {
    if !valid(src) || !valid(dest) {
        return Err(BAD);
    }
    let old: Option<(i64, Vec<u8>)> = db
        .query_row(
            "SELECT id,substr(coalesce(edited,data),1,?) FROM resources WHERE workspace=? AND path=?",
            params![LIMIT+1,workspace,PATH],
            |r|Ok((r.get(0)?,r.get(1)?)),
        ).optional()?;
    let mut entries = match &old {
        Some((_, data)) if data.len() <= LIMIT => decode(data)?,
        Some(_) => return Err(BAD),
        None => vec![],
    };
    let mut changed = add(&mut entries, src, dest);
    if two_way {
        changed |= add(&mut entries, dest, src)
    }
    if changed {
        let bytes = encode(&entries)?;
        if let Some((id, _)) = old {
            db.execute(
                "UPDATE resources SET edited=?,revision=revision+1 WHERE id=?",
                params![bytes, id],
            )?;
        } else {
            db.execute(
                "INSERT INTO resources(workspace,path,data,edited) VALUES(?,?,x'',?)",
                params![workspace, PATH, bytes],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_counts_and_corrupt_records() {
        for n in [0, 1, 15, 16, 31, 32, 256, 65536] {
            let ids: Vec<_> = (0..n).map(|i| format!("20261212121212-{i:07}")).collect();
            let entries: Entries = ids
                .iter()
                .map(|s| (s.as_str(), Some(vec!["from"])))
                .collect();
            let raw = encode(&entries).unwrap();
            assert_eq!(decode(&raw).unwrap(), entries);
        }
        for bad in [
            &b""[..],
            b"\x80\x01",
            b"\x81\xa1a\x92\xa1x\xa1x",
            b"\x82\xa1a\xc0\xa1a\x90",
            b"\xdf\xff\xff\xff\xff",
            b"\x81\xd9\x01a\x91",
        ] {
            assert!(decode(bad).is_err())
        }
    }
}
