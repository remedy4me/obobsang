//! One desktop listener per effective user and profile directory in the Linux
//! network namespace. Abstract addresses disappear when the socket closes.
use crate::launch::Launch;
use rustix::{
    net::{self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType},
    process::geteuid,
};
use std::{
    ffi::OsString,
    io::{self, ErrorKind, Read, Write},
    net::Shutdown,
    os::{
        linux::net::SocketAddrExt,
        unix::{
            fs::MetadataExt,
            net::{SocketAddr, UnixListener, UnixStream},
        },
    },
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const REQUEST: usize = 32 * 1024;
const MESSAGE: usize = 4096;
const CLIENT: Duration = Duration::from_secs(4);
const SERVER: Duration = Duration::from_millis(500);
const INVALID: &str = "启动请求无效或过长";
const NO_ACK: &str = "未收到主窗口的有效确认，请检查原窗口";

pub enum Claim {
    Primary(ListenerGuard),
    Forwarded,
}

pub struct ListenerGuard {
    listener: UnixListener,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Linux wakes a blocking accept on shutdown, even with no clients.
        let _ = net::shutdown(&self.listener, net::Shutdown::Both);
        if let Some(worker) = self.thread.take()
            && worker.thread().id() != thread::current().id()
        {
            let _ = worker.join();
        }
    }
}

fn name(profile: &Path) -> io::Result<String> {
    let meta = profile.metadata()?;
    if !meta.is_dir() {
        return Err(io::Error::from(ErrorKind::NotADirectory));
    }
    Ok(format!(
        "obobsang.{}.{}.{}",
        geteuid().as_raw(),
        meta.dev(),
        meta.ino()
    ))
}

fn verify(stream: &UnixStream, expected_uid: u32) -> io::Result<()> {
    if net::sockopt::socket_peercred(stream)?.uid.as_raw() != expected_uid {
        return Err(io::Error::from(ErrorKind::PermissionDenied));
    }
    Ok(())
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| ErrorKind::TimedOut.into())
}

// Each direction carries one bounded message, terminated by a half-close.
// Recompute the timeout so a slow peer cannot stretch it one byte at a time.
fn send(mut stream: &UnixStream, mut data: &[u8], deadline: Instant) -> io::Result<()> {
    while !data.is_empty() {
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        let n = stream.write(data)?;
        if n == 0 {
            return Err(ErrorKind::WriteZero.into());
        }
        data = &data[n..];
    }
    stream.shutdown(Shutdown::Write)
}

fn receive(mut stream: &UnixStream, limit: usize, deadline: Instant) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Ok(data);
        }
        if data.len() + n > limit {
            return Err(ErrorKind::InvalidData.into());
        }
        data.extend_from_slice(&buf[..n]);
    }
}

fn validate(args: &[OsString]) -> Result<(), String> {
    if args.len() > 2
        || args
            .iter()
            .any(|s| s.len() > REQUEST || s.to_str().is_none())
    {
        return Err(INVALID.into());
    }
    Launch::from_args(args.iter().cloned())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn serve(
    stream: UnixStream,
    stop: &AtomicBool,
    accept: &impl Fn(Vec<OsString>) -> Result<(), String>,
) -> io::Result<()> {
    verify(&stream, geteuid().as_raw())?;
    let data = receive(&stream, REQUEST, Instant::now() + SERVER)?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let result = serde_json::from_slice::<Vec<String>>(&data)
        .map_err(|_| INVALID.to_string())
        .and_then(|words| {
            let args: Vec<OsString> = words.into_iter().map(Into::into).collect();
            validate(&args)?;
            accept(args)
        });
    let deadline = Instant::now() + SERVER;
    match result {
        Ok(()) => send(&stream, &[0], deadline),
        Err(mut error) => {
            error.truncate(error.floor_char_boundary(MESSAGE));
            let mut ack = vec![1];
            ack.extend_from_slice(error.as_bytes());
            send(&stream, &ack, deadline)
        }
    }
}

fn listen(
    listener: UnixListener,
    accept: impl Fn(Vec<OsString>) -> Result<(), String> + Send + 'static,
) -> io::Result<Claim> {
    let socket = listener.try_clone()?;
    let stop = Arc::new(AtomicBool::new(false));
    let done = stop.clone();
    let worker = thread::Builder::new()
        .name("desktop-requests".into())
        .spawn(move || {
            while !done.load(Ordering::Acquire) {
                match socket.accept() {
                    Ok((stream, _)) => {
                        let _ = serve(stream, &done, &accept);
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            ErrorKind::Interrupted | ErrorKind::ConnectionAborted
                        ) =>
                    {
                        continue;
                    }
                    Err(_) => break,
                }
            }
        })?;
    Ok(Claim::Primary(ListenerGuard {
        listener,
        stop,
        thread: Some(worker),
    }))
}

fn connect(addr: &SocketAddrUnix) -> io::Result<UnixStream> {
    // A blocking UNIX connect can hang indefinitely with a full backlog.
    let fd = net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?;
    net::connect(&fd, addr)?;
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(false)?;
    verify(&stream, geteuid().as_raw())?;
    Ok(stream)
}

fn forward(stream: UnixStream, args: &[OsString], deadline: Instant) -> Result<Claim, String> {
    validate(args)?;
    let words: Vec<_> = args
        .iter()
        .map(|s| s.to_str().ok_or(INVALID))
        .collect::<Result<_, _>>()?;
    let data = serde_json::to_vec(&words).map_err(|_| INVALID)?;
    if data.len() > REQUEST {
        return Err(INVALID.into());
    }
    send(&stream, &data, deadline).map_err(|_| NO_ACK)?;
    let reply = receive(&stream, MESSAGE + 1, deadline).map_err(|_| NO_ACK)?;
    match &reply[..] {
        [0] => Ok(Claim::Forwarded),
        [1, msg @ ..] if !msg.is_empty() => {
            Err(std::str::from_utf8(msg).unwrap_or(NO_ACK).to_string())
        }
        _ => Err(NO_ACK.into()),
    }
}

/// Reserve the profile for an offline writer. Never send its arguments or
/// secrets to an existing process and never accept desktop launch requests.
pub fn reserve_writer(profile: &Path) -> io::Result<ListenerGuard> {
    let name = name(profile)?;
    let addr = SocketAddr::from_abstract_name(name.as_bytes())?;
    let listener = UnixListener::bind_addr(&addr)?;
    match listen(listener, |_| {
        Err("当前工作空间正在检查远端更新，结束后请重试".into())
    })? {
        Claim::Primary(guard) => Ok(guard),
        Claim::Forwarded => unreachable!(),
    }
}

/// Initial arguments belong to the primary's own startup path. A secondary
/// forwards its arguments without argv[0]. Its ACK means the request has
/// been accepted, so the listener callback should enqueue it and return
/// promptly without waiting for the UI thread (which may drop the guard).
pub fn claim(
    profile: &Path,
    args: &[OsString],
    accept: impl Fn(Vec<OsString>) -> Result<(), String> + Send + 'static,
) -> Result<Claim, String> {
    let name = name(profile).map_err(|e| format!("无法识别配置目录：{e}"))?;
    let addr = SocketAddr::from_abstract_name(name.as_bytes()).map_err(|e| e.to_string())?;
    let remote = SocketAddrUnix::new_abstract_name(name.as_bytes()).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + CLIENT;
    loop {
        match UnixListener::bind_addr(&addr) {
            Ok(listener) => {
                return listen(listener, accept).map_err(|e| format!("无法启动窗口监听：{e}"));
            }
            Err(e) if e.kind() == ErrorKind::AddrInUse => (),
            Err(e) => return Err(format!("无法绑定窗口监听：{e}")),
        }
        match connect(&remote) {
            Ok(stream) => return forward(stream, args, deadline),
            // Another process may be between bind and listen, exiting or busy.
            // Retry only before sending anything, never after an uncertain ACK.
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionRefused | ErrorKind::WouldBlock | ErrorKind::Interrupted
                ) && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(format!("无法连接或验证已运行的窗口：{e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn peer_must_match_expected_user() {
        let (a, b) = UnixStream::pair().unwrap();
        let uid = geteuid().as_raw();
        for stream in [a, b] {
            verify(&stream, uid).unwrap();
            assert_eq!(
                verify(&stream, uid ^ 1).unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );
        }
    }

    #[test]
    fn malformed_request_never_reaches_callback() {
        let stop = AtomicBool::new(false);
        let reject = |_| panic!("unexpected callback");
        for input in [
            b"".as_slice(),
            b"not-json",
            b"[",
            b"[1]",
            b"[\xFF]",
            br#"["--other"]"#,
            br#"["--open","/tmp/file","/tmp/another"]"#,
            br#"["/tmp/\u0000"]"#,
            br#"["relative"]"#,
        ] {
            let (client, server) = UnixStream::pair().unwrap();
            let deadline = Instant::now() + CLIENT;
            send(&client, input, deadline).unwrap();
            serve(server, &stop, &reject).unwrap();
            assert_eq!(receive(&client, MESSAGE + 1, deadline).unwrap()[0], 1);
        }
        let (client, server) = UnixStream::pair().unwrap();
        send(&client, &vec![b'a'; REQUEST + 1], Instant::now() + CLIENT).unwrap();
        assert_eq!(
            serve(server, &stop, &reject).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert!(validate(&[OsString::from_vec(vec![b'/', 0xff])]).is_err());
        assert!(validate(&[OsString::from("a".repeat(REQUEST + 1))]).is_err());
    }

    #[test]
    fn stalled_request_cannot_block_next_activation_or_reclaim() {
        let profile = tempfile::tempdir().unwrap();
        let dir = profile.path();
        let addr = SocketAddr::from_abstract_name(name(dir).unwrap().as_bytes()).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        let Claim::Primary(guard) = claim(dir, &[], move |args| {
            sender.send(args).unwrap();
            Ok(())
        })
        .unwrap() else {
            panic!()
        };
        let mut stalled = UnixStream::connect_addr(&addr).unwrap();
        stalled.write_all(b"[").unwrap();
        for args in [
            vec![],
            vec!["--open".into()],
            vec!["file:///tmp/test%20file".into()],
            vec!["--open".into(), "siyuan://blocks/example".into()],
        ] {
            assert!(matches!(
                claim(dir, &args, |_| panic!()),
                Ok(Claim::Forwarded)
            ));
            assert_eq!(receiver.recv_timeout(CLIENT).unwrap(), args);
        }
        drop(guard);
        assert!(matches!(claim(dir, &[], |_| Ok(())), Ok(Claim::Primary(_))));
    }

    #[test]
    fn missing_or_invalid_ack_never_succeeds() {
        for ack in [b"".as_slice(), &[0, 1], &[2], &[1, 0xff], &[0; MESSAGE + 2]] {
            let (client, server) = UnixStream::pair().unwrap();
            let deadline = Instant::now() + CLIENT;
            send(&server, ack, deadline).unwrap();
            assert!(matches!(forward(client, &[], deadline), Err(msg) if msg == NO_ACK));
        }
        let (client, _server) = UnixStream::pair().unwrap();
        assert!(forward(client, &[], Instant::now() + Duration::from_millis(20)).is_err());
    }

    #[test]
    fn rejected_message_is_bounded_on_a_unicode_boundary() {
        let profile = tempfile::tempdir().unwrap();
        let dir = profile.path();
        let _primary = claim(dir, &[], |_| Err("拒".repeat(MESSAGE))).unwrap();
        assert!(matches!(claim(dir,&[], |_| panic!()),Err(msg) if msg == "拒".repeat(MESSAGE/3)));
    }
}
