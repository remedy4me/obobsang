use obobsang::{Draft, Store};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn seed(path: &Path) {
    let db = Store::open(":memory:").unwrap();
    db.create(
        1,
        Draft {
            title: "Obobsang".into(),
            body: "Question and answer".into(),
        },
    )
    .unwrap();
    db.export_current(1, path).unwrap();
}

#[test]
fn legacy_files_and_isolated_notebooks_never_get_a_new_journal() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    seed(&data);
    let only = fs::read_dir(&data).unwrap().next().unwrap().unwrap().path();
    let mut isolated = Store::open(":memory:").unwrap();
    let imported = isolated.import_workspace(&only).unwrap();
    assert!(!isolated.cards(imported.books[0]).unwrap().writable);
    fs::create_dir_all(data.join("storage/riff")).unwrap();
    fs::write(data.join("storage/riff/legacy.deck"), b"legacy").unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    assert!(!db.cards(book).unwrap().writable);
    let note = db.tree(book).unwrap()[0].id;
    let doc = db.document(note, 1).unwrap();
    let block = doc["Children"][0]["ID"].as_str().unwrap();
    assert!(db.create_card(note, 1, block).is_err());
    assert!(db.cards(book).unwrap().cards.is_empty());
    let riff = data.join("storage/riff/v2");
    fs::create_dir_all(&riff).unwrap();
    fs::write(riff.join("manifest.json"), b"{}").unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let book = other.import_workspace(&data).unwrap().books[0];
    assert!(other.cards(book).is_err());
}

// Separate temporary profiles. Never connect to a user's running kernel.
fn native_profile(path: &Path, card: &str) {
    let script = r#"
import json,os,pathlib,socket,subprocess,sys,time,urllib.request,urllib.error
work=pathlib.Path(sys.argv[1])
card=sys.argv[2]
home=work/'home'
home.mkdir()
kernel=pathlib.Path(os.environ['OBOBSANG_CARD_KERNEL']).resolve()
app=pathlib.Path(os.environ['OBOBSANG_CARD_APP']).resolve()
with socket.socket() as bind:
    bind.bind(('127.0.0.1',0))
    port=bind.getsockname()[1]
def post(endpoint,**values):
    request=urllib.request.Request(f'http://127.0.0.1:{port}/api/'+endpoint,json.dumps(values).encode(),{'Content-Type':'application/json'})
    with urllib.request.urlopen(request,timeout=5) as response:
        payload=json.load(response)
    assert payload['code']==0,payload
    return payload['data']
with (work/'kernel.log').open('wb') as log:
    process=subprocess.Popen([kernel,'serve','--mode=dev','--fixed-port=false',f'--port={port}',f'--home-dir={home}',f'--workspace={work}',f'--wd={app}'],cwd=app,stdout=log,stderr=subprocess.STDOUT)
    try:
        for _ in range(180):
            assert process.poll() is None,'failed to start'
            try:
                if post('system/bootProgress')['progress']==100:
                    break
            except urllib.error.URLError:
                pass
            time.sleep(0.5)
        else:
            raise TimeoutError('boot')
        if card in ("inspect", "control"):
            result=[]
            for item in json.loads((work/'requests.json').read_text()):
                identity=item['id']
                if card=='control':
                    review=post('flashcard/reviewCard',operationID='control-'+identity,cardID=identity,rating=item['rating'],reviewedAt=item['at'],durationMS=321,reviewMode='normal')
                    current=review['afterState']
                else:
                    current=post('flashcard/getEntity',entityType='reviewState',entityID=identity)['revision']['payload']
                    history=post('flashcard/getCardHistory',cardID=identity,limit=10,offset=0)['events']
                    payload=next(e['payload'] for e in history if e['eventType']=='review')
                    assert payload['rating']==item['rating'] and payload['durationMS']==321,payload
                    assert payload['afterState']['due']==current['due']==item['due']
                result.append(dict(id=identity,rating=item['rating'],at=current['lastReview'],state=current))
            (work/'results.json').write_text(json.dumps(result))
            print('Verified ratings',card,post('system/version'))
        elif card:
            for kind in ['card','reviewState']:
                row=post('flashcard/getEntity',entityType=kind,entityID=card)
                assert row['found'],row
                record=row['revision']['payload']
                assert (record['id']==card and record['generationStatus']=='active') if kind=='card' else (record['cardID']==card and record['state']=='new'), record
            review=post('flashcard/reviewCard',operationID='obobsang-review',cardID=card,rating='good',reviewedAt=int(time.time()*1000),durationMS=1100,reviewMode='normal',stateRevisionID=record['stateRevisionID'])
            assert review['afterState']['reps']==1,review
            (work/'review.json').write_text(json.dumps(review['afterState']))
            print('Verified native card and scheduling state on',post('system/version'))
    finally:
        process.terminate()
        process.wait(timeout=20)
"#;
    let status = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(path)
        .arg(card)
        .status()
        .unwrap();
    if !status.success() {
        let log = fs::read_to_string(path.join("kernel.log")).unwrap_or_default();
        panic!(
            "native test failed: {:?}",
            log.lines().rev().take(10).collect::<Vec<_>>()
        );
    }
}

#[test]
#[ignore = "requires OBOBSANG_CARD_KERNEL and OBOBSANG_CARD_APP"]
fn original_kernel_replays_quick_card() {
    roundtrip(true, true);
}

#[test]
#[ignore = "requires OBOBSANG_CARD_KERNEL and OBOBSANG_CARD_APP"]
fn original_kernel_replays_first_card_in_new_workspace() {
    roundtrip(false, true);
}

#[test]
fn first_card_is_only_written_to_current_export() {
    roundtrip(false, false);
}

fn roundtrip(native_initialization: bool, native_review: bool) {
    let root = tempdir().unwrap();
    let input = root.path().join("input");
    let output = root.path().join("output");
    fs::create_dir(&input).unwrap();
    fs::create_dir(&output).unwrap();
    seed(&input.join("data"));
    if native_initialization {
        native_profile(&input, "");
    }
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(&input).unwrap();
    let book = report
        .books
        .into_iter()
        .find(|&b| db.tree(b).unwrap().iter().any(|n| n.title == "Obobsang"))
        .unwrap();
    let list = db.cards(book).unwrap();
    assert!(list.writable);
    assert_eq!(list.initialize, !native_initialization);
    assert!(list.cards.is_empty());
    let note = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.title == "Obobsang")
        .unwrap()
        .id;
    let doc = db.document(note, 1).unwrap();
    let block = doc["Children"][0]["ID"].as_str().unwrap();
    assert!(db.create_card(note, 2, block).is_err());
    let card = db.create_card(note, 1, block).unwrap();
    assert!(db.create_card(note, 1, block).is_err());
    let list = db.cards(book).unwrap();
    assert_eq!(list.cards.len(), 1);
    assert!(!list.initialize);
    assert_eq!(list.sets.len(), 1);
    assert_eq!(list.cards[0].content, "Question and answer");
    assert_eq!(list.cards[0].id, card);
    let snapshot = root.path().join("old");
    db.export_snapshot(book, &snapshot).unwrap();
    if !native_initialization {
        assert!(!snapshot.join("storage/riff").exists());
    }
    let mut before = Store::open(":memory:").unwrap();
    let old = before.import_workspace(&snapshot).unwrap().books[0];
    assert!(before.cards(old).unwrap().cards.is_empty());
    db.export_current(book, &output.join("data")).unwrap();
    if !native_review {
        let mut reopened = Store::open(":memory:").unwrap();
        let b = reopened.import_workspace(&output).unwrap().books[0];
        assert_eq!(reopened.cards(b).unwrap().cards[0].id, card);
        return;
    }
    native_profile(&output, &card);
    let reviewed: serde_json::Value =
        serde_json::from_slice(&fs::read(output.join("review.json")).unwrap()).unwrap();
    let mut after = Store::open(":memory:").unwrap();
    let report = after.import_workspace(&output).unwrap();
    let returned = report
        .books
        .iter()
        .flat_map(|&book| after.cards(book).unwrap().cards)
        .find(|c| c.id == card)
        .unwrap();
    assert_eq!(reviewed["state"], returned.state);
    assert_eq!(reviewed["due"], returned.due);
}

fn sample_ratings(root: &Path) -> Vec<serde_json::Value> {
    let data = root.join("input");
    seed(&data);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let note = db
        .create(
            book,
            Draft {
                title: "Quiz".into(),
                body: "A\n\nB\n\nC\n\nD".into(),
            },
        )
        .unwrap();
    for block in db.document(note, 1).unwrap()["Children"]
        .as_array()
        .unwrap()
    {
        db.create_card(note, 1, block["ID"].as_str().unwrap())
            .unwrap();
    }
    let due = db.due_cards(book).unwrap();
    assert_eq!(due.len(), 4);
    let control = root.join("control");
    fs::create_dir(&control).unwrap();
    db.export_current(book, &control.join("data")).unwrap();
    let mut results = vec![];
    for (card, rating) in due.iter().zip(["again", "hard", "good", "easy"]) {
        assert!(
            db.review_card(book, &card.id, &card.revision, "invalid", 0)
                .is_err()
        );
        assert!(
            db.review_card(book, &card.id, &card.revision, rating, -1)
                .is_err()
        );
        assert!(
            db.review_card(1, &card.id, &card.revision, rating, 0)
                .is_err()
        );
        let next = db
            .review_card(book, &card.id, &card.revision, rating, 321)
            .unwrap();
        assert!(next > card.due);
        assert!(
            db.review_card(book, &card.id, &card.revision, rating, 0)
                .is_err()
        );
        results.push(serde_json::json!({"id":card.id,"rating":rating,"due":next}));
    }
    assert!(db.due_cards(book).unwrap().is_empty());
    let updated = db.cards(book).unwrap().cards;
    assert_eq!(updated.len(), 4);
    for card in updated {
        assert!(!card.eligible);
        assert!(
            db.review_card(book, &card.id, &card.revision, "again", 0)
                .is_err()
        );
    }
    let inspect = root.join("inspect");
    fs::create_dir(&inspect).unwrap();
    db.export_current(book, &inspect.join("data")).unwrap();
    results
}

#[test]
fn ratings_update_due_and_reject_conflicts() {
    let root = tempdir().unwrap();
    sample_ratings(root.path());
    let mut restored = Store::open(":memory:").unwrap();
    let book = restored
        .import_workspace(&root.path().join("inspect"))
        .unwrap()
        .books[0];
    assert!(restored.due_cards(book).unwrap().is_empty());
    let list = restored.cards(book).unwrap();
    assert_eq!(list.cards.len(), 4);
    assert_eq!(list.cards[0].state, "learning");
    assert_eq!(list.cards[3].state, "review");
}

#[test]
#[ignore = "requires OBOBSANG_CARD_KERNEL and OBOBSANG_CARD_APP"]
fn four_ratings_match_original_scheduler() {
    let root = tempdir().unwrap();
    let requests = sample_ratings(root.path());
    let run = |mode: &str, requests: &[serde_json::Value]| -> Vec<serde_json::Value> {
        let dir = root.path().join(mode);
        fs::write(
            dir.join("requests.json"),
            serde_json::to_vec(requests).unwrap(),
        )
        .unwrap();
        native_profile(&dir, mode);
        serde_json::from_slice(&fs::read(dir.join("results.json")).unwrap()).unwrap()
    };
    let actual = run("inspect", &requests);
    let expected = run("control", &actual);
    assert_eq!(actual.len(), 4);
    for (a, b) in actual.iter().zip(expected) {
        assert_eq!(a["id"], b["id"]);
        for key in [
            "state",
            "due",
            "lastReview",
            "elapsedDays",
            "scheduledDays",
            "lapses",
            "reps",
            "suspended",
        ] {
            assert_eq!(a["state"][key], b["state"][key], "{key}");
        }
        for key in ["difficulty", "stability"] {
            assert!(
                (a["state"][key].as_f64().unwrap() - b["state"][key].as_f64().unwrap()).abs()
                    < 1e-10,
                "{key}"
            );
        }
    }
}

#[test]
fn duplicate_block_in_another_book_cannot_borrow_a_card_or_change_its_schedule() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    seed(&data);
    let second = data.join("other/.siyuan");
    fs::create_dir_all(&second).unwrap();
    fs::write(
        second.join("conf.json"),
        r#"{"name":"Second","encrypted":false}"#,
    )
    .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(&data).unwrap();
    let [a, b]: [i64; 2] = report.books.try_into().unwrap();
    let first = db.tree(a).unwrap()[0].id;
    let doc = db.document(first, 1).unwrap();
    let block = doc["Children"][0]["ID"].as_str().unwrap();
    let card = db.create_card(first, 1, block).unwrap();
    let revision = db.due_cards(a).unwrap().remove(0).revision;
    assert!(db.cards(b).unwrap().cards.is_empty());
    let duplicate = |id: &str| {
        serde_json::json!({
        "Spec":"2","Type":"NodeDocument","ID":id,"Properties":{"title":"Different document"},
        "Children":[{"Type":"NodeParagraph","ID":block,"Children":[{"Type":"NodeText","Data":"Different answer"}]}]
    }).to_string()
    };
    // Identical block IDs in independent workspaces must not affect each other.
    let external = root.path().join("external");
    seed(&external);
    let external_book = db.import_workspace(&external).unwrap().books[0];
    db.import(external_book, vec![duplicate("20240219000000-abcdefg")])
        .unwrap();
    assert_eq!(db.due_cards(a).unwrap()[0].revision, revision);

    let copy = db
        .import(b, vec![duplicate("20240219000001-abcdefg")])
        .unwrap()[0];
    let visible = db.cards(b).unwrap().cards;
    let rated = db.review_card(b, &card, &revision, "good", 123);
    assert!(
        visible.is_empty() && rated.is_err(),
        "ambiguous block displayed {:?}, review returned {rated:?}",
        visible.iter().map(|item| &item.content).collect::<Vec<_>>()
    );
    assert!(db.cards(a).unwrap().cards.is_empty());
    assert!(db.due_cards(b).unwrap().is_empty());
    assert!(db.review_card(a, &card, &revision, "easy", 123).is_err());
    // Trashing the original may not transfer its block's review history.
    db.trash(first, 1, true).unwrap();
    assert!(db.due_cards(b).unwrap().is_empty());
    assert!(db.review_card(b, &card, &revision, "again", 123).is_err());
    db.trash(first, 2, false).unwrap();

    // Once the conflicting ID disappears, the original revision remains valid.
    db.save(
        copy,
        1,
        Draft {
            title: "Other".into(),
            body: "Rebuilt as plain text".into(),
        },
    )
    .unwrap();
    let available = db.due_cards(a).unwrap();
    assert_eq!(available.len(), 1);
    assert_eq!(available[0].revision, revision);
    assert_eq!(available[0].content, "Question and answer");
    assert!(db.cards(b).unwrap().cards.is_empty());
    db.review_card(a, &card, &revision, "good", 123).unwrap();
}

#[test]
fn repeated_block_id_in_one_document_is_not_a_card_source() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    seed(&data);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let repeated = "20240219000002-abcdefg";
    let unique = "20240219000003-abcdefg";
    let paragraph = |id: &str, text: &str| {
        serde_json::json!({"Type":"NodeParagraph","ID":id,
        "Children":[{"Type":"NodeText","Data":text}]})
    };
    let raw = serde_json::json!({"Spec":"2","ID":"20240219000004-abcdefg","Type":"NodeDocument",
        "Children":[paragraph(repeated,"First"),paragraph(repeated,"Second"),paragraph(unique,"Valid")]});
    let id = db.import(book, vec![raw.to_string()]).unwrap()[0];
    assert!(db.create_card(id, 1, repeated).is_err());
    db.create_card(id, 1, unique).unwrap();
    let due = db.due_cards(book).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].content, "Valid");
}
