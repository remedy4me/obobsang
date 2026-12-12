//! Synthetic loopback driver for tests/automatic_backup.py. Always create a
//! fresh profile and never accept a non-loopback service, token or URL.
#[cfg(target_os = "linux")]
mod linux {
    use obobsang::{
        Draft, Error, Result, Store,
        repository::{
            self,
            automatic::{Control, Service},
            webdav::Remote,
        },
    };
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, Write},
        path::PathBuf,
    };
    use zeroize::Zeroizing;
    const BAD: Error = Error::Invalid("invalid local test input");
    fn field<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
        v[name].as_str().ok_or(BAD)
    }
    fn remote(v: &Value) -> Result<Remote> {
        let url = field(v, "endpoint")?;
        let parsed = url::Url::parse(url).map_err(|_| BAD)?;
        if parsed.host_str() != Some("127.0.0.1")
            || parsed.scheme() != "http"
            || parsed.port().is_none()
        {
            return Err(BAD);
        }
        if v["bucket"].is_string() {
            Ok(repository::s3::Remote::new(
                url,
                field(v, "region")?,
                field(v, "bucket")?,
                true,
                field(v, "access_key")?,
                field(v, "secret_key")?,
                None,
            )?
            .into())
        } else {
            Remote::new(
                url,
                field(v, "directory")?,
                field(v, "username")?,
                field(v, "password")?,
            )
        }
    }
    fn draft(body: &str) -> Draft {
        Draft {
            body: body.into(),
            title: "合成笔记".into(),
        }
    }
    pub fn run() -> Result<()> {
        let profile = PathBuf::from(std::env::args_os().nth(1).ok_or(BAD)?);
        std::fs::create_dir(&profile)?;
        let store = Store::open(profile.join("notes.sqlite"))?;
        let id = store.create(1, draft("first draft"))?;
        let second = store.create(1, draft("second draft"))?;
        let outside = store.add_book("outside")?;
        let other = store.create(outside, draft("unrelated"))?;
        let service = Service::new(profile.clone(), "local-test".into(), "test-space".into());
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        loop {
            let mut line = Zeroizing::new(String::new());
            if input.read_line(&mut line)? == 0 {
                break;
            }
            let request: Value = serde_json::from_str(&line).map_err(|_| BAD)?;
            let execute = || -> Result<Value> {
                let cfg = &request["settings"];
                Ok(match field(&request, "op")? {
                    "status" => json!(service.status()),
                    "preview" => json!(service.preview(
                        1,
                        1,
                        remote(cfg)?,
                        Zeroizing::new(field(cfg, "key")?.to_owned()),
                        field(&request, "expected")?.to_owned()
                    )?),
                    "control" => json!(
                        service.control(
                            serde_json::from_value::<Control>(request["control"].clone())
                                .map_err(|_| BAD)?
                        )?
                    ),
                    "edit" => {
                        let note = if request["other"] == true { other } else { id };
                        json!(store.save(
                            note,
                            store.get(note)?.revision,
                            draft(field(&request, "body")?)
                        )?)
                    }
                    "trash" => {
                        store.trash(second, store.get(second)?.revision, true)?;
                        Value::Null
                    }
                    "inspect" => {
                        let n = store.get(id)?;
                        json!({"structured":n.structured,"revision":n.revision})
                    }
                    "foreign" => {
                        let src = profile.join("outside-source");
                        std::fs::create_dir(&src)?;
                        std::fs::write(src.join("example.txt"), b"another device")?;
                        let target = profile.join("outside-repo");
                        let secret = field(cfg, "key")?;
                        let remote = remote(cfg)?;
                        let token = remote.head()?.token;
                        let latest = profile.join("outside-base");
                        remote.pull_checked(&latest, secret, &token)?;
                        repository::create_from(&src, &target, secret, &latest)?;
                        json!(remote.push(&target, secret, &token)?)
                    }
                    "shutdown" => {
                        service.shutdown();
                        Value::Null
                    }
                    _ => return Err(BAD),
                })
            };
            match execute() {
                Ok(result) => println!("{}", json!({"ok":result})),
                Err(_) => println!("{}", json!({"error":true})),
            }
            std::io::stdout().flush()?;
        }
        Ok(())
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    if linux::run().is_ok() {
        return;
    }
    std::process::exit(1)
}
