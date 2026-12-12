//! Loopback-only paired sync driver. Run from tests/pair_sync.py in an isolated fixture.
#[cfg(target_os = "linux")]
mod linux {
    use obobsang::{
        Draft, Error, Result, Store,
        blocks::Edit,
        repository::{
            self,
            automatic::{Control, Service},
            webdav::Remote,
        },
    };
    use serde_json::{Value, json};
    use std::{
        fs,
        io::{self, BufRead, Write},
        path::Path,
        sync::Arc,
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
    fn execute(request: &Value, service: &Arc<Service>, db: &Store, book: i64) -> Result<Value> {
        let session = || field(request, "session");
        let ready = || request["ready"] != false;
        let find = || -> Result<i64> {
            let name = field(request, "name")?;
            db.tree(book)?
                .iter()
                .find(|n| n.title == name)
                .map(|n| n.id)
                .ok_or(BAD)
        };
        let cfg = &request["config"];
        let password = || -> Result<_> { Ok(Zeroizing::new(field(cfg, "key")?.to_owned())) };
        Ok(match field(request, "op")? {
            "preview" => json!(service.pair_preview(book, 1, remote(cfg)?, password()?)?),
            "confirm" => {
                json!(service.pair_confirm(session()?, field(request, "confirmation")?, ready)?)
            }
            "probe" => json!(service.pair_probe(session()?)?),
            "step" => {
                json!(service.pair_step(session()?, field(request, "request")?, db, ready)?)
            }
            "cancel_step" => {
                let stop_session = session()?.to_owned();
                let api = service.clone();
                let stop = std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(130));
                    let _ = api.pair_stop(&stop_session);
                });
                let result = service.pair_step(session()?, field(request, "request")?, db, ready);
                stop.join().unwrap();
                json!(result?)
            }
            "undo" => json!(service.pair_undo(session()?, field(request, "token")?, db, ready)?),
            "stop" => json!(service.pair_stop(session()?)?),
            "status" => json!(service.pair_status()),
            "history" => json!(service.pair_history()?),
            "old_confirm" => json!(service.control(Control::Confirm {
                confirmation: field(request, "confirmation")?.to_owned()
            })?),
            "old_start" => {
                json!(service.preview(book, 1, remote(cfg)?, password()?, "empty".into())?)
            }
            "old_pull" => json!(service.agree_update(book, remote(cfg)?, password()?)?),
            "edit" => {
                let id = find()?;
                json!(db.edit(
                    id,
                    db.get(id)?.revision,
                    vec![Edit::Text {
                        path: vec![0, 0],
                        text: field(request, "text")?.to_owned()
                    }]
                )?)
            }
            "add" => json!(db.create(
                book,
                Draft {
                    title: field(request, "name")?.to_owned(),
                    body: field(request, "text")?.to_owned()
                }
            )?),
            "trash" => {
                let id = find()?;
                db.trash(id, db.get(id)?.revision, true)?;
                Value::Null
            }
            "attach" => {
                let id = find()?;
                db.attach(
                    id,
                    db.get(id)?.revision,
                    "test.png",
                    b"additional private data",
                )?;
                Value::Null
            }
            "get" => json!(db.get(find()?)?),
            "tree" => json!(db.tree(book)?),
            "snapshot" => {
                db.export_snapshot(book, &std::env::current_dir()?.join("initial-copy"))?;
                Value::Null
            }
            _ => return Err(BAD),
        })
    }
    pub(super) fn run() -> Result<()> {
        let root = std::env::current_dir()?;
        if !Path::new("original/data").is_dir() || !Path::new("synthetic-pair").is_file() {
            return Err(BAD);
        }
        let profile = root.join("profile");
        let first = !profile.exists();
        if first {
            fs::create_dir(&profile)?;
        }
        let mut db = Store::open(profile.join("notes.sqlite"))?;
        let book = if first {
            let book = db.import_workspace(&root.join("original"))?.books[0];
            fs::create_dir(root.join("baseline"))?;
            db.export_current(book, &root.join("baseline/data"))?;
            fs::write(root.join("book"), book.to_string())?;
            book
        } else {
            fs::read_to_string(root.join("book"))?
                .parse()
                .map_err(|_| BAD)?
        };
        let api = Arc::new(Service::new(
            profile,
            "synthetic workspace".into(),
            "pair-isolated".into(),
        ));
        for line in io::stdin().lock().lines() {
            let input = Zeroizing::new(line?);
            let request: Value = serde_json::from_str(&input).map_err(|_| BAD)?;
            let response = match execute(&request, &api, &db, book) {
                Ok(out) => json!({"ok":out}),
                Err(Error::Invalid(s)) => json!({"error":s}),
                Err(_) => json!({"error":"fixture failed"}),
            };
            println!("{response}");
            io::stdout().flush()?;
        }
        api.shutdown();
        Ok(())
    }
}
fn main() {
    #[cfg(target_os = "linux")]
    match linux::run() {
        Ok(()) => return,
        Err(e) => eprintln!("{e}"),
    }
    std::process::exit(1)
}
