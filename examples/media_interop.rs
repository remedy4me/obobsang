//! Validate local media links from an isolated SiYuan export. No access to
//! the original directory beyond Store::import_workspace.
use obobsang::Store;
use std::{error::Error, path::PathBuf};
fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(args.next().unwrap());
    let mut store = Store::open(":memory:")?;
    let book = store.import_workspace(&source)?.books[0];
    let id = store
        .tree(book)?
        .into_iter()
        .find(|entry| entry.title == "本地媒体")
        .unwrap()
        .id;
    let audio = store.media_info(id, 1, &[0])?;
    assert_eq!(audio.mime, "audio/wav");
    assert!(
        store
            .media_bytes(id, 1, &[0], &audio.token)?
            .starts_with(b"RIFF")
    );
    let video = store.media_info(id, 1, &[1])?;
    assert_eq!(video.mime, "video/webm");
    assert_eq!(video.start_ms, Some(1000));
    assert!(store.media_bytes(id, 1, &[1], &video.token)?.len() > 1024);
    let cue = store.media_info(id, 1, &[2, 0])?;
    assert_eq!((cue.start_ms, cue.end_ms), (Some(1250), Some(2750)));
    assert_eq!(cue.asset, audio.asset);
    let revision = if let Some(output) = args.next() {
        let rev = store.media_mark(id, 1, &[0], &audio.token, 1777, "第一段 & 笔记")?;
        store.export_current(book, &PathBuf::from(output))?;
        rev
    } else {
        1
    };
    let last = store.document(id, revision)?["Children"]
        .as_array()
        .unwrap()
        .len()
        - 1;
    let added = store.media_info(id, revision, &[last, 0])?;
    assert_eq!(added.start_ms, Some(1777));
    assert_eq!(added.asset, audio.asset);
    Ok(())
}
