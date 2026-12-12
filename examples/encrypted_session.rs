//! One-shot smoke worker for tests/encrypted_session_compat.py. Use only
//! synthetic data. No exposed query API, disk profile or desktop runtime.
#[cfg(target_os = "linux")]
mod linux {
    use obobsang::{Error, Result, blocks::Edit, encrypted_notebook::Session};
    use rustix::{
        fs::{FileType, fstat},
        io::read,
    };
    use std::{io::stdin, path::PathBuf};
    use zeroize::Zeroizing;

    const FAILED: Error = Error::Invalid("临时解锁测试未通过");

    // A pipe only. Avoid the stdio read-ahead buffer, so even when the
    // caller sends multiple lines no second password enters the edit phase.
    fn line() -> Result<Zeroizing<String>> {
        let mut bytes = Zeroizing::new([0u8; 8193]);
        for pos in 0..bytes.len() {
            if read(stdin(), &mut bytes[pos..=pos]).map_err(|_| FAILED)? != 1 {
                return Err(FAILED);
            }
            if bytes[pos] == b'\n' {
                let value = std::str::from_utf8(&bytes[..pos]).map_err(|_| FAILED)?;
                if value.is_empty() || value.contains(['\r', '\0']) {
                    return Err(FAILED);
                }
                return Ok(Zeroizing::new(value.to_owned()));
            }
        }
        Err(FAILED)
    }

    pub fn run() -> Result<()> {
        Session::disable_core_dumps()?;
        if Session::swap_active()? {
            return Err(FAILED);
        }
        if FileType::from_raw_mode(fstat(stdin()).map_err(|_| FAILED)?.st_mode) != FileType::Fifo {
            return Err(FAILED);
        }
        let mut args = std::env::args_os().skip(1);
        let path = PathBuf::from(args.next().ok_or(FAILED)?);
        let backup = PathBuf::from(args.next().ok_or(FAILED)?);
        let output = args.next().ok_or(FAILED)?;
        if args.next().is_some() {
            return Err(FAILED);
        }
        let mut s = Session::unlock(&path, &line()?, Some(&backup))?;
        let notes = s.tree()?;
        let root = notes.iter().find(|n| n.parent.is_none()).ok_or(FAILED)?.id;
        let revision = s.get(root)?.revision;
        let doc = s.display_document(root, revision)?;
        let index = doc["Children"].as_array().ok_or(FAILED)?.len();
        let add = |text| {
            vec![Edit::Insert {
                index,
                level: 0,
                text,
            }]
        };

        // Exercise SQLite transactions and statement journals past 64 KiB.
        // Verify that a discarded edit is absent even in the reloaded copy.
        let temp = s.edit(root, revision, add("discarded-marker".repeat(16384)))?;
        let restored = s.restore(root, temp, revision)?;
        let text = line()?;
        let changed = s.edit(root, restored, add(text.to_string()))?;
        if !s.is_dirty() || !s.get(root)?.body.contains(text.as_str()) {
            return Err(FAILED);
        }
        let receipt = if output == "--discard" {
            s.lock();
            serde_json::json!({"discarded":true})
        } else {
            let pass = line()?;
            let fresh = line()?;
            let saved = s.save_as(&PathBuf::from(output), &pass, &fresh)?;
            serde_json::json!({"documents":saved.documents,"assets":saved.assets,"av_files":saved.av_files})
        };
        if !s.is_locked() || s.get(root).is_ok() || s.display_document(root, changed).is_ok() {
            return Err(FAILED);
        }
        println!("{}", serde_json::json!({"locked":true,"result":receipt}));
        Ok(())
    }
}
fn main() {
    #[cfg(target_os = "linux")]
    {
        std::panic::set_hook(Box::new(|_| {}));
        if linux::run().is_ok() {
            return;
        }
    }
    std::process::exit(1)
}
