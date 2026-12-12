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
        if card:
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
