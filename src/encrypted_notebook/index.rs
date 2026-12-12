//! The two native AV indexes contain only MessagePack map[string][]string
//! with 22-byte SiYuan IDs. Validate the compact Go representation in place,
//! without allocating strings or vectors based on untrusted lengths.
use super::{INVALID, Result, valid};

fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N]> {
    bytes
        .split_off(..N)
        .ok_or(INVALID)?
        .try_into()
        .map_err(|_| INVALID)
}

fn len(bytes: &mut &[u8], kind: u8, wide: u8) -> Result<u32> {
    let tag = bytes.split_off_first().ok_or(INVALID)?;
    if tag & 0xf0 == kind {
        return Ok((tag & 0xf).into());
    }
    if *tag == wide {
        Ok(u16::from_be_bytes(take(bytes)?).into())
    } else if *tag == wide + 1 {
        Ok(u32::from_be_bytes(take(bytes)?))
    } else {
        Err(INVALID)
    }
}

fn id(bytes: &mut &[u8]) -> Result<()> {
    let raw = bytes.split_off(..23).ok_or(INVALID)?;
    if raw[0] != 0xb6 || !valid(std::str::from_utf8(&raw[1..]).map_err(|_| INVALID)?) {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn check(mut bytes: &[u8]) -> Result<()> {
    let entries = len(&mut bytes, 0x80, 0xde)?;
    for _ in 0..entries {
        id(&mut bytes)?;
        let children = len(&mut bytes, 0x90, 0xdc)?;
        for _ in 0..children {
            id(&mut bytes)?;
        }
    }
    if bytes.is_empty() {
        Ok(())
    } else {
        Err(INVALID)
    }
}
