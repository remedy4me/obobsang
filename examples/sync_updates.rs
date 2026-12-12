//! Loopback-only two-device integration fixture. The immutable original,
//! second writer and local profile are created in a fresh synthetic directory.
#[cfg(target_os = "linux")]
mod linux {
    use obobsang::{
        Draft, Error, Result, Store,
        blocks::Edit,
        repository::{
            self,
            automatic::{Control, Phase, Service, Status},
            merge::{Choice, Side},
            webdav::Remote,
        },
    };
    use serde_json::{Value, json};
    use std::{
        fs,
        io::{self, BufRead},
        path::{Path, PathBuf},
        thread,
        time::{Duration, Instant},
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
    fn wait(service: &Service, phase: Phase) -> Status {
        let start = Instant::now();
        loop {
            let status = service.status();
            if status.phase == phase {
                return status;
            }
            assert!(
                start.elapsed().as_secs() < 60 && status.phase != Phase::Blocked,
                "{}",
                status.message
            );
            thread::sleep(Duration::from_millis(30));
        }
    }
    fn create(db: &Store, name: &str) -> Result<i64> {
        db.create(
            1,
            Draft {
                title: name.into(),
                body: format!("initial {name}"),
            },
        )
    }
    fn edit(db: &Store, id: i64, value: &str) -> Result<()> {
        db.edit(
            id,
            db.get(id)?.revision,
            vec![Edit::Text {
                path: vec![0, 0],
                text: value.into(),
            }],
        )?;
        Ok(())
    }
    fn publish(cfg: &Value, writer: &Store, root: &Path, old: &Path) -> Result<PathBuf> {
        fs::create_dir(root)?;
        let data = root.join("data");
        writer.export_current(1, &data)?;
        let next = root.join("repo");
        let server = remote(cfg)?;
        let secret = field(cfg, "key")?;
        repository::create_from(&data, &next, secret, old)?;
        let tip = server.head()?;
        server.push(&next, secret, &tip.token)?;
        Ok(next)
    }
    pub(super) fn run() -> Result<()> {
        let root = PathBuf::from(std::env::args_os().nth(1).ok_or(BAD)?);
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let profile = root.join("profile");
        let original = root.join("original");
        fs::create_dir(&original)?;
        fs::create_dir(&profile)?;
        let mut input = Zeroizing::new(String::new());
        io::stdin().lock().read_line(&mut input)?;
        let cfg: Value = serde_json::from_str(&input).map_err(|_| BAD)?;
        let password = || Zeroizing::new(cfg["key"].as_str().unwrap().to_owned());
        let mut writer = Store::open(":memory:")?;
        let first = create(&writer, "first")?;
        let second = create(&writer, "second")?;
        let third = create(&writer, "third")?;
        writer.export_current(1, &original.join("data"))?;
        let mut db = Store::open(profile.join("notes.sqlite"))?;
        let book = db.import_workspace(&original)?.books[0];
        let find = |title: &str| {
            db.tree(book)
                .unwrap()
                .iter()
                .find(|n| n.title == title)
                .unwrap()
                .id
        };
        let a = find("first");
        let b = find("second");
        let c = find("third");
        let service = Service::new(profile.clone(), "test".into(), "isolated".into());
        service.preview(book, 5, remote(&cfg)?, password(), "empty".into())?;
        let auth = wait(&service, Phase::Review).confirmation.unwrap();
        service.control(Control::Confirm { confirmation: auth })?;
        wait(&service, Phase::Waiting);
        service.control(Control::Stop)?;
        let base = wait(&service, Phase::Stopped).base.unwrap();
        assert!(base.parent().unwrap().join("agreed-v1.bin").is_file());
        let check = |base: &Path| service.check_updates(book, base, remote(&cfg)?, password());
        let close = || service.close_updates();
        let seen = remote(&cfg)?.head()?.token;
        let verified = service.agree_update(book, remote(&cfg)?, password())?;
        assert_eq!(verified.version, seen);
        assert_ne!(verified.path, base);
        close();
        let review = check(&verified.path)?;
        assert!(review.merge.changes.is_empty());
        assert!(
            service
                .preview(book, 5, remote(&cfg)?, password(), "empty".into())
                .is_err()
        );
        close();
        assert!(service.compare_update(&review.merge.token, "/a").is_err());
        let alias = profile.join(".obobsang-not-the-anchor");
        std::os::unix::fs::symlink(base.parent().unwrap(), &alias)?;
        assert!(check(&alias.join("repo")).is_err());
        close();
        assert!(
            service
                .check_updates(
                    book,
                    &base,
                    remote(&cfg)?,
                    Zeroizing::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into())
                )
                .is_err()
        );
        close();

        edit(&db, a, "local first")?;
        assert!(
            service
                .agree_update(book, remote(&cfg)?, password())
                .is_err()
        );
        close();
        assert_eq!(remote(&cfg)?.head()?.token, seen);
        edit(&writer, second, "cloud second")?;
        let child = create(&writer, "child")?;
        writer.move_note(child, 1, Some(second), 1)?;
        let leaf = create(&writer, "leaf")?;
        writer.move_note(leaf, 1, Some(child), 1)?;
        let cloud = publish(&cfg, &writer, &root.join("remote1"), &base)?;
        let remote_version = remote(&cfg)?.head()?.token;
        let review = check(&base)?;
        assert_eq!(review.merge.conflicts, 0);
        // Manual checkout can advance the mtime of otherwise unchanged files.
        use repository::merge::Delta;
        let content = |d| !matches!(d, Delta::Unchanged | Delta::Metadata);
        assert_eq!(
            review
                .merge
                .changes
                .iter()
                .filter(|c| content(c.local_delta) || content(c.cloud_delta))
                .count(),
            4
        );
        assert!(
            service
                .compare_update(&review.merge.token, "/not-a-change")
                .is_err()
        );
        let proposal = service.prepare_update(&review.merge.token, vec![])?;
        assert_eq!(proposal.reason, None);
        assert_eq!((proposal.updates.len(), proposal.additions.len()), (1, 2));
        let count = std::cell::Cell::new(0);
        let ready = || {
            count.set(count.get() + 1);
            count.get() == 1
        };
        assert!(
            service
                .finish_update(&proposal.confirmation, Some((&db, &ready)))
                .is_err()
        );
        close();
        assert_eq!(count.get(), 2);
        assert_eq!(db.get(b)?.revision, 1);
        assert_eq!(db.tree(book)?.len(), 3);

        let review = check(&base)?;
        let proposal = service.prepare_update(&review.merge.token, vec![])?;
        edit(&db, a, "new local first")?;
        assert!(
            service
                .finish_update(&proposal.confirmation, Some((&db, &|| true)))
                .is_err()
        );
        close();
        assert_eq!(db.get(b)?.revision, 1);
        let review = check(&base)?;
        let proposal = service.prepare_update(&review.merge.token, vec![])?;
        let accepted = service.finish_update(&proposal.confirmation, Some((&db, &|| true)))?;
        assert_eq!(accepted.applied.len(), 3);
        assert_eq!(db.get(b)?.body, "cloud second");
        assert_eq!(db.get(a)?.body, "new local first");
        assert_eq!(db.tree(book)?.len(), 5);
        assert_eq!(
            db.tree(book)?
                .into_iter()
                .find(|n| n.id == find("leaf"))
                .unwrap()
                .parent,
            Some(find("child"))
        );
        db.export_snapshot(book, &root.join("original-copy"))?;
        db.export_current(book, &root.join("after-apply"))?;
        repository::restore(&accepted.recovery, &root.join("before-apply"), &password())?;
        repository::restore(&accepted.merged, &root.join("merged"), &password())?;
        assert_eq!(remote(&cfg)?.head()?.token, remote_version);
        let undo = accepted.undo.unwrap();
        assert!(service.undo_update("stale", &db, || true).is_err());
        assert!(service.undo_update(&undo, &db, || false).is_err());
        assert_eq!(service.undo_update(&undo, &db, || true)?.len(), 3);
        assert!(service.undo_update(&undo, &db, || true).is_err());
        close();
        assert_eq!(db.tree(book)?.len(), 3);
        assert_eq!(db.get(b)?.body, "initial second");
        assert_eq!(db.get(a)?.body, "new local first");

        // A separate fresh SQLite profile tests conflicts and anchor advancement
        // without treating the just-undone, trashed descendants as fresh additions.
        let next_db_dir = root.join("second-profile");
        fs::create_dir(&next_db_dir)?;
        let mut client = Store::open(next_db_dir.join("notes.sqlite"))?;
        let first_book = client.import_workspace(&root.join("remote1"))?.books[0];
        let updates = Service::new(next_db_dir, "test".into(), "isolated".into());
        let review =
            |base: &Path| updates.check_updates(first_book, base, remote(&cfg)?, password());
        updates.preview(first_book, 5, remote(&cfg)?, password(), remote_version)?;
        let token = wait(&updates, Phase::Review).confirmation.unwrap();
        updates.control(Control::Confirm {
            confirmation: token,
        })?;
        wait(&updates, Phase::Waiting);
        updates.control(Control::Stop)?;
        let current = wait(&updates, Phase::Stopped).base.unwrap();
        let doc = client
            .tree(first_book)?
            .into_iter()
            .find(|n| n.title == "third")
            .unwrap()
            .id;
        edit(&client, doc, "mine")?;
        edit(&writer, third, "theirs")?;
        let remote2 = publish(&cfg, &writer, &root.join("remote2"), &cloud)?;
        let conflict = review(&current)?.merge;
        assert_eq!(conflict.conflicts, 1);
        let contested = conflict
            .changes
            .iter()
            .find(|f| f.conflict.is_some())
            .unwrap()
            .path
            .clone();
        let preview = updates.compare_update(&conflict.token, &contested)?;
        assert!(preview.local.unwrap().body.contains("mine"));
        assert!(preview.cloud.unwrap().body.contains("theirs"));
        assert!(updates.prepare_update(&conflict.token, vec![]).is_err());
        let choice = |side| {
            vec![Choice {
                path: contested.clone(),
                side,
            }]
        };
        let keep = updates.prepare_update(&conflict.token, choice(Side::Local))?;
        assert!(keep.reason.is_some());
        let incoming = updates.prepare_update(&conflict.token, choice(Side::Cloud))?;
        assert_eq!(incoming.reason, None);
        let accepted = updates.finish_update(&incoming.confirmation, Some((&client, &|| true)))?;
        assert_eq!(client.get(doc)?.body, "theirs");
        assert!(
            client
                .history(doc)?
                .iter()
                .any(|history| history.revision == 2)
        );
        updates.close_updates();
        let latest = accepted.download;
        let ongoing = review(&latest)?;
        assert_eq!(ongoing.merge.conflicts, 0);
        updates.close_updates();

        edit(&writer, first, "changed again")?;
        let remote3 = publish(&cfg, &writer, &root.join("remote3"), &remote2)?;
        let ready = review(&latest)?;
        let proposal = updates.prepare_update(&ready.merge.token, vec![])?;
        assert_eq!(proposal.reason, None);
        writer.trash(third, writer.get(third)?.revision, true)?;
        let remote4 = publish(&cfg, &writer, &root.join("remote4"), &remote3)?;
        assert!(
            updates
                .finish_update(&proposal.confirmation, Some((&client, &|| true)))
                .is_err()
        );
        updates.close_updates();
        let removed = review(&latest)?;
        let structural = updates.prepare_update(&removed.merge.token, vec![])?;
        assert_eq!(structural.reason, None);
        assert!(matches!(
            &structural.effects[..],
            [repository::automatic::pull::Effect::Trash { .. }]
        ));
        assert!(
            updates
                .finish_update(&structural.confirmation, Some((&client, &|| true)))
                .is_err()
        );
        assert!(!client.get(doc)?.trash);
        let trashed = updates.finish_changes(
            &structural.confirmation,
            &structural.effects,
            &client,
            || true,
        )?;
        assert!(client.get(doc)?.trash);
        assert_eq!(client.get(doc)?.body, "theirs");
        updates.undo_update(trashed.undo.as_deref().unwrap(), &client, || true)?;
        assert!(!client.get(doc)?.trash);
        updates.close_updates();
        assert_eq!(client.get(doc)?.body, "theirs");
        let removed = review(&latest)?;
        let copy = updates.prepare_update(&removed.merge.token, vec![])?;
        let report = updates.finish_update(&copy.confirmation, None)?;
        assert!(report.applied.is_empty());
        assert!(report.undo.is_none());
        repository::restore(&report.merged, &root.join("review-copy"), &password())?;
        assert_eq!(client.get(doc)?.body, "theirs");
        assert_eq!(db.get(c)?.body, "initial third");
        assert_eq!(
            remote(&cfg)?.head()?.latest,
            Some(fs::read_to_string(remote4.join("refs/latest"))?)
        );
        writer.trash(third, writer.get(third)?.revision, false)?;
        publish(&cfg, &writer, &root.join("remote5"), &remote4)?;
        fs::write(
            root.join("cli.json"),
            json!({"base":latest,"book":first_book}).to_string(),
        )?;
        println!(
            "{}",
            json!({"added":2,"updated":1,"rolled_back":3,"conflicts":1,"stale_local":true,"stale_remote":true,"draft_rollback":true,"deletion_copy":true,"trash_undo":true,"original_preserved":true})
        );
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
