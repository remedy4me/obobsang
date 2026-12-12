//! SYAE v2. Authenticate each length-delimited frame before writing it.
//! The disk name stays unchanged: native documents link to that exact path.
use super::{
    AUTH, INVALID, Result,
    keys::{self, Key},
    parse,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
};
use zeroize::Zeroizing;

const CHUNK: usize = 1 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Metadata {
    spec: u8,
    #[serde(rename = "containerID")]
    container_id: String,
    original_name: String,
    size: u64,
    chunks: u64,
}

fn count(size: u64) -> u64 {
    size.div_ceil(CHUNK as u64).max(1)
}

fn write_frame(out: &mut File, frame: &[u8]) -> Result<()> {
    out.write_all(
        &u32::try_from(frame.len())
            .map_err(|_| INVALID)?
            .to_be_bytes(),
    )?;
    out.write_all(frame)?;
    Ok(())
}

fn frame_size(input: &mut File) -> Result<usize> {
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    Ok(u32::from_be_bytes(len) as usize)
}

fn read_frame(input: &mut File, expected: Option<usize>) -> Result<Vec<u8>> {
    let len = frame_size(input)?;
    if !match expected {
        Some(n) => len == n + 35,
        None => (35..=CHUNK).contains(&len),
    } {
        return Err(INVALID);
    }
    let mut frame = vec![0; len];
    input.read_exact(&mut frame)?;
    Ok(frame)
}

// A session validates into no output at unlock. Saving rewraps one frame
// at a time under a new key and container ID. No clear file is involved.
pub(super) enum Output<'a> {
    Verify,
    Plain(File),
    Sealed(&'a Key, File),
}

pub(super) fn transfer(
    source: Option<&Key>,
    id: &str,
    name: &str,
    mut input: File,
    mut output: Output<'_>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    let prefix = format!("siyuan:asset:{id}:assets/{name}");
    let purpose = format!("{prefix}:metadata");
    let (mut remaining, container, original_name) = if let Some(key) = source {
        let mut magic = [0; 4];
        input.read_exact(&mut magic)?;
        if &magic != b"SYAE" {
            return Err(INVALID);
        }
        let data: Metadata = parse(&keys::open(key, &purpose, &read_frame(&mut input, None)?)?)?;
        let nonce = keys::decode(&data.container_id)?;
        if data.spec != 2
            || nonce.len() != 32
            || count(data.size) != data.chunks
            || matches!(data.original_name.as_str(), "" | "." | "..")
            || data.original_name.contains(['/', '\\', '\0'])
        {
            return Err(INVALID);
        }
        (data.size, keys::hex(&nonce), data.original_name)
    } else {
        (input.metadata()?.len(), String::new(), name.to_owned())
    };
    let mut fresh = String::new();
    if let Output::Sealed(key, file) = &mut output {
        let nonce = keys::random::<32>()?;
        let data = Metadata {
            spec: 2,
            container_id: keys::encode(&nonce),
            original_name,
            size: remaining,
            chunks: count(remaining),
        };
        let bytes = Zeroizing::new(serde_json::to_vec(&data).map_err(|_| INVALID)?);
        file.write_all(b"SYAE")?;
        write_frame(file, &keys::seal(key, &purpose, &bytes)?)?;
        fresh = keys::hex(&nonce);
    }
    for i in 0..count(remaining) {
        super::check_cancel(cancel)?;
        let size = remaining.min(CHUNK as u64) as usize;
        let plain = if let Some(key) = source {
            let data = read_frame(&mut input, Some(size))?;
            keys::open(key, &format!("{prefix}:content:v2:{container}:{i}"), &data)?
        } else {
            let mut bytes = Zeroizing::new(vec![0; size]);
            input.read_exact(&mut bytes)?;
            bytes
        };
        match &mut output {
            Output::Verify => (),
            Output::Plain(file) => file.write_all(&plain)?,
            Output::Sealed(key, file) => {
                let purpose = format!("{prefix}:content:v2:{fresh}:{i}");
                write_frame(file, &keys::seal(key, &purpose, &plain)?)?;
            }
        }
        remaining -= size as u64;
    }
    if source.is_some() && frame_size(&mut input)? != 0 {
        return Err(AUTH);
    }
    if input.read(&mut [0])? != 0 {
        return Err(INVALID);
    }
    match output {
        Output::Verify => (),
        Output::Plain(file) => file.sync_all()?,
        Output::Sealed(_, mut file) => {
            write_frame(&mut file, &[])?;
            file.sync_all()?;
        }
    }
    Ok(())
}
