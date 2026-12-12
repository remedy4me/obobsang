//! The desktop serializes target/import/finish under the Store lock. The
//! second-instance callback only takes the queue lock, never the Store or
//! a request lock held during file I/O.
use super::{Launch, Request};
use crate::Store;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

const CAPACITY: usize = 32;
const STALE: &str = "打开请求已失效，请刷新后重试";
const UNAVAILABLE: &str = "无法读取打开请求";

type Pending = Arc<Mutex<Result<Launch, String>>>;

struct Queue {
    serial: u64,
    items: VecDeque<Pending>,
}

pub struct Inbox(Mutex<Queue>);

impl Inbox {
    pub fn new(startup: Result<Launch, String>) -> Self {
        let mut items = VecDeque::new();
        if !matches!(startup, Ok(Launch(Request::Empty))) {
            items.push_back(Arc::new(Mutex::new(startup)));
        }
        Self(Mutex::new(Queue { serial: 1, items }))
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn current(&self) -> Option<(u64, Pending)> {
        let queue = self.queue();
        Some((queue.serial, queue.items.front()?.clone()))
    }

    pub fn has_pending(&self) -> bool {
        !self.queue().items.is_empty()
    }

    pub fn push(&self, request: Launch) -> Result<bool, String> {
        if matches!(request.0, Request::Empty) {
            return Ok(false);
        }
        let mut queue = self.queue();
        if queue.items.len() >= CAPACITY {
            return Err("待打开的请求已满，请处理后重试".into());
        }
        queue.items.push_back(Arc::new(Mutex::new(Ok(request))));
        Ok(true)
    }

    pub fn target(&self, store: &Store) -> Value {
        let Some((serial, item)) = self.current() else {
            return Value::Null;
        };
        let result = item
            .lock()
            .map_err(|_| UNAVAILABLE.to_owned())
            .and_then(|pending| {
                let request = pending.as_ref().map_err(Clone::clone)?;
                if let Some(link) = request.link() {
                    return store
                        .launch_target(link)
                        .map(|target| json!(target))
                        .map_err(|e| e.to_string());
                }
                let file = request
                    .preview(store)
                    .map_err(|e| e.to_string())?
                    .ok_or("文件已导入，请完成当前请求")?;
                Ok(json!({"file":file}))
            });
        let mut value = result.unwrap_or_else(|error| json!({"error":error}));
        value["serial"] = json!(serial);
        value
    }

    pub fn import(
        &self,
        store: &mut Store,
        serial: u64,
        book: i64,
        token: &str,
    ) -> Result<i64, String> {
        let (_, item) = self
            .current()
            .filter(|(id, _)| *id == serial)
            .ok_or(STALE)?;
        let mut pending = item.lock().map_err(|_| UNAVAILABLE)?;
        pending
            .as_mut()
            .map_err(|e| e.clone())?
            .import(store, book, token)
            .map_err(|e| e.to_string())
    }

    pub fn finish(&self, serial: u64) -> Result<(), String> {
        let mut queue = self.queue();
        if serial != queue.serial || queue.items.is_empty() {
            return Err(STALE.into());
        }
        queue.items.pop_front();
        queue.serial += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, sync::mpsc, thread, time::Duration};

    const DOC: &str = "20261212012345-abcdef0";
    fn empty() -> Launch {
        Launch::from_args(["--open".into()]).unwrap()
    }
    fn file(path: &Path) -> Launch {
        Launch::from_args([path.as_os_str().to_owned()]).unwrap()
    }
    fn link(id: &str) -> Launch {
        Launch::from_args([format!("siyuan://blocks/{id}").into()]).unwrap()
    }

    #[test]
    fn empty_launch_only_focuses_and_capacity_includes_the_locked_head() {
        let inbox = Inbox::new(Ok(empty()));
        assert!(inbox.current().is_none());
        assert!(inbox.finish(1).is_err());
        assert!(inbox.push(link(DOC)).unwrap());
        let (serial, item) = inbox.current().unwrap();
        // Simulate a pending preview or import. An external sender should
        // still be able to fill the remaining slots without waiting on I/O.
        thread::scope(|scope| {
            let busy = item.lock().unwrap();
            let (send, receive) = mpsc::channel();
            let inbox = &inbox;
            scope.spawn(move || {
                for _ in 1..32 {
                    assert!(inbox.push(link(DOC)).unwrap());
                }
                assert!(inbox.push(link(DOC)).is_err());
                assert!(!inbox.push(empty()).unwrap());
                send.send(()).unwrap();
            });
            receive.recv_timeout(Duration::from_secs(5)).unwrap();
            drop(busy);
        });
        inbox.finish(serial).unwrap();
        assert!(inbox.push(link(DOC)).unwrap());
        assert!(inbox.push(link(DOC)).is_err());
    }

    #[test]
    fn startup_error_missing_file_and_invalid_link_stay_visible_until_acknowledged() {
        let mut store = Store::open(":memory:").unwrap();
        let raw = json!({"Type":"NodeDocument","ID":DOC,"Spec":"2","Properties":{"title":"target"},"Children":[]});
        let id = store.import(1, vec![raw.to_string()]).unwrap()[0];
        let dir = tempfile::tempdir().unwrap();
        let inbox = Inbox::new(Err("startup".into()));
        inbox.push(file(&dir.path().join("missing.txt"))).unwrap();
        inbox.push(link("invalid")).unwrap();
        inbox.push(link(DOC)).unwrap();
        assert_eq!(inbox.target(&store)["error"], "startup");
        for _ in 0..3 {
            let head = inbox.target(&store);
            assert!(head["error"].is_string());
            let serial = head["serial"].as_u64().unwrap();
            assert!(inbox.finish(serial + 1).is_err());
            assert!(inbox.import(&mut store, serial, 1, "").is_err());
            assert_eq!(inbox.target(&store), head);
            inbox.finish(serial).unwrap();
            assert!(inbox.finish(serial).is_err());
        }
        let head = inbox.target(&store);
        let serial = head["serial"].as_u64().unwrap();
        assert_eq!(head, json!({"serial":serial,"id":id,"block":DOC}));
        inbox.finish(serial).unwrap();
        assert!(inbox.target(&store).is_null());
    }

    #[test]
    fn changed_sources_retry_and_identical_files_cannot_replay_an_old_serial() {
        let mut store = Store::open(":memory:").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("测试.md");
        fs::write(&path, "before").unwrap();
        let inbox = Inbox::new(Ok(file(&path)));
        let before = inbox.target(&store);
        let serial = before["serial"].as_u64().unwrap();
        let old = before["file"]["token"].as_str().unwrap();
        fs::write(&path, "after").unwrap();
        assert!(inbox.import(&mut store, serial, 1, old).is_err());
        assert!(store.tree(1).unwrap().is_empty());
        let after = inbox.target(&store);
        assert_eq!(after["serial"], serial);
        assert_eq!(after["file"]["preview"], "after");
        let token = after["file"]["token"].as_str().unwrap();
        inbox.push(file(&path)).unwrap();
        assert!(inbox.import(&mut store, serial + 1, 1, token).is_err());
        let id = inbox.import(&mut store, serial, 1, token).unwrap();
        assert_eq!(store.get(id).unwrap().body, "after");
        assert!(inbox.import(&mut store, serial, 1, token).is_err());
        assert_eq!(inbox.target(&store)["serial"], serial);
        inbox.finish(serial).unwrap();
        let next = inbox.target(&store);
        assert_eq!(next["file"]["token"], token);
        assert_ne!(next["serial"], serial);
        assert!(inbox.import(&mut store, serial, 1, token).is_err());
        assert!(inbox.finish(serial).is_err());
        inbox.finish(next["serial"].as_u64().unwrap()).unwrap();
        assert!(inbox.target(&store).is_null());
        assert_eq!(store.tree(1).unwrap().len(), 1);
        assert_eq!(fs::read_to_string(&path).unwrap(), "after");
    }
}
