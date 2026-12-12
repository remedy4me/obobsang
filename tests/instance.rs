#![cfg(target_os = "linux")]

use obobsang::instance::{Claim, claim};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{Read, Write},
    os::unix::fs::symlink,
    path::Path,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};
use tempfile::{TempDir, tempdir};

const PROFILE: &str = "OBOBSANG_INSTANCE_TEST_PROFILE";
const CLIENT: &str = "OBOBSANG_INSTANCE_TEST_CLIENT";
const REJECT: &str = "本次请求未被接受";
const DENIED: &str = "/tmp/obobsang-denied.sy";

fn request(index: usize) -> Vec<OsString> {
    vec!["--open".into(), format!("/tmp/思源 笔记/{index}.sy").into()]
}

// Re-exec this test binary, with a private working directory for observation.
// The stdin pipe gates the start, then keeps the primary alive until the
// parent exits. No sleeps are required to guess when a listener is ready.
fn run_worker(profile: &Path) {
    let client = env::var(CLIENT).unwrap().parse().unwrap();
    fs::write("ready", []).unwrap();
    let mut input = std::io::stdin().lock();
    input.read_exact(&mut [0]).unwrap();
    let count = AtomicUsize::new(0);
    let role = claim(profile, &request(client), move |args| {
        let n = count.fetch_add(1, Ordering::Relaxed);
        let bytes = serde_json::to_vec(&args).unwrap();
        fs::write(format!("request-{n}"), bytes).map_err(|e| e.to_string())?;
        if args == [DENIED] {
            return Err(REJECT.to_string());
        }
        Ok(())
    })
    .unwrap();
    match role {
        Claim::Forwarded => fs::write("forwarded", []).unwrap(),
        Claim::Primary(guard) => {
            fs::write("primary", []).unwrap();
            let _ = input.read(&mut [0]);
            drop(guard);
        }
    }
}

struct Worker {
    process: Child,
    output: TempDir,
}
impl Worker {
    fn spawn(profile: &Path, index: usize) -> Self {
        let output = tempdir().unwrap();
        let process = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "simultaneous_starts_elect_one_primary_and_deliver_each_request_once",
                "--nocapture",
            ])
            .current_dir(output.path())
            .env(PROFILE, profile)
            .env(CLIENT, index.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self { process, output }
    }
    fn wait_for(&mut self, names: &[&str]) -> usize {
        let start = Instant::now();
        loop {
            if let Some(i) = names
                .iter()
                .position(|name| self.output.path().join(name).is_file())
            {
                return i;
            }
            if let Some(status) = self.process.try_wait().unwrap() {
                // A forwarding process may have completed between the checks.
                assert!(status.success(), "helper exited with {status}");
                return names
                    .iter()
                    .position(|name| self.output.path().join(name).is_file())
                    .expect("missing helper outcome");
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "helper timed out waiting for {names:?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn start(&mut self) {
        self.process
            .stdin
            .as_mut()
            .unwrap()
            .write_all(&[1])
            .unwrap();
    }
    fn primary(profile: &Path) -> Self {
        let mut worker = Self::spawn(profile, 0);
        worker.wait_for(&["ready"]);
        worker.start();
        assert_eq!(worker.wait_for(&["primary", "forwarded"]), 0);
        worker
    }
    fn received(&self) -> Vec<Vec<OsString>> {
        (0..)
            .map_while(|n| {
                let path = self.output.path().join(format!("request-{n}"));
                path.is_file()
                    .then(|| serde_json::from_slice(&fs::read(path).unwrap()).unwrap())
            })
            .collect()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Also reap children when an assertion unwinds.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn send(profile: &Path, args: &[OsString]) -> Result<Claim, String> {
    claim(profile, args, |_| Err("unexpected second listener".into()))
}

#[test]
fn simultaneous_starts_elect_one_primary_and_deliver_each_request_once() {
    if let Some(profile) = env::var_os(PROFILE) {
        run_worker(Path::new(&profile));
        return;
    }
    let profile = tempdir().unwrap();
    let mut workers = (0..6)
        .map(|i| Worker::spawn(profile.path(), i))
        .collect::<Vec<_>>();
    for worker in &mut workers {
        worker.wait_for(&["ready"]);
    }
    for worker in &mut workers {
        worker.start();
    }
    let mut owners = vec![];
    let mut expected = vec![];
    for (index, worker) in workers.iter_mut().enumerate() {
        match worker.wait_for(&["primary", "forwarded"]) {
            0 => owners.push(index),
            _ => expected.push(request(index)),
        }
    }
    assert_eq!(owners.len(), 1, "primary candidates: {owners:?}");
    let mut received = workers[owners[0]].received();
    expected.sort();
    received.sort();
    assert_eq!(received, expected);
}

#[test]
fn directory_identity_unifies_symlink_aliases_but_not_equal_directory_names() {
    let base = tempdir().unwrap();
    let one = base.path().join("first/profile");
    let two = base.path().join("second/profile");
    let alias = base.path().join("资料链接");
    fs::create_dir_all(&one).unwrap();
    fs::create_dir_all(&two).unwrap();
    symlink(&one, &alias).unwrap();
    let first = Worker::primary(&one);
    let second = Worker::primary(&two);
    let url = vec![OsString::from(
        "siyuan://blocks/20261212010203-abc1234?focus=1",
    )];
    assert!(matches!(send(&alias, &url), Ok(Claim::Forwarded)));
    assert!(matches!(send(&one, &[]), Ok(Claim::Forwarded)));
    assert!(matches!(send(&two, &request(7)), Ok(Claim::Forwarded)));
    // A rename retains the existing listener. Reusing the former path
    // creates a distinct directory, even through the very same symlink.
    let moved = base.path().join("moved");
    fs::rename(&one, &moved).unwrap();
    fs::create_dir(&one).unwrap();
    let replacement = Worker::primary(&one);
    assert!(matches!(send(&moved, &request(8)), Ok(Claim::Forwarded)));
    assert!(matches!(send(&alias, &request(9)), Ok(Claim::Forwarded)));
    assert_eq!(first.received(), [url, vec![], request(8)]);
    assert_eq!(second.received(), [request(7)]);
    assert_eq!(replacement.received(), [request(9)]);
}

#[test]
fn refusal_is_returned_to_the_sender_and_keeps_the_primary_alive() {
    let profile = tempdir().unwrap();
    let server = Worker::primary(profile.path());
    let denied = vec![OsString::from(DENIED)];
    let Err(message) = send(profile.path(), &denied) else {
        panic!("rejected request changed ownership or reported success")
    };
    assert!(message.contains(REJECT), "{message}");
    assert!(matches!(
        send(profile.path(), &request(2)),
        Ok(Claim::Forwarded)
    ));
    assert_eq!(server.received(), [denied, request(2)]);
}

#[test]
fn killing_the_primary_releases_ownership_without_manual_cleanup() {
    let profile = tempdir().unwrap();
    let mut first = Worker::primary(profile.path());
    assert!(matches!(
        send(profile.path(), &request(1)),
        Ok(Claim::Forwarded)
    ));
    first.process.kill().unwrap();
    assert!(!first.process.wait().unwrap().success());
    let replacement = Worker::primary(profile.path());
    assert!(matches!(
        send(profile.path(), &request(2)),
        Ok(Claim::Forwarded)
    ));
    assert_eq!(first.received(), [request(1)]);
    assert_eq!(replacement.received(), [request(2)]);
}
