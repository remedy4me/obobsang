//! Runs before Tauri or any profile is initialized. The launcher receives
//! exactly a readiness marker. No arguments from the WebView are accepted.
#[cfg(feature = "smoke")]
mod smoke;
mod widgets;

use gtk::{
    glib::{self, ControlFlow, Propagation},
    prelude::*,
};
use obobsang::{Error, Result, blocks::Edit, encrypted_notebook::Session};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant, SystemTime},
};
use widgets::{Widgets, buffer};
use zeroize::Zeroizing;

const FLAG: &str = "--encrypted-editor";
const READY: &[u8; 5] = b"ready";
const FAILED: Error = Error::Invalid("无法启动加密笔记本编辑器");
const IDLE: u64 = 300;

pub fn launch() -> Result<()> {
    let mut process = Command::new(std::env::current_exe()?)
        .arg(FLAG)
        .env("NO_AT_BRIDGE", "1")
        .env("GSETTINGS_BACKEND", "memory")
        .env_remove("GTK_MODULES")
        .env_remove("GTK_DEBUG")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut output = process.stdout.take().ok_or(FAILED)?;
    let (send, recv) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reply = [0u8; 5];
        if output.read_exact(&mut reply).is_ok() && &reply == READY {
            let _ = send.send(());
        }
        drop(send);
        drop(output);
        let _ = process.wait();
    });
    recv.recv_timeout(Duration::from_secs(10))
        .map_err(|_| FAILED)
}

pub fn entry() -> Option<i32> {
    let flag = std::env::args_os().nth(1)?;
    #[cfg(feature = "smoke")]
    let testing = flag == "--encrypted-editor-smoke";
    #[cfg(not(feature = "smoke"))]
    let testing = false;
    if flag != FLAG && !testing {
        return None;
    }
    std::panic::set_hook(Box::new(|_| {}));
    Some(if run(testing).is_ok() { 0 } else { 1 })
}

fn run(testing: bool) -> Result<()> {
    if !testing && std::env::args_os().len() != 2 {
        return Err(FAILED);
    }
    Session::disable_core_dumps()?;
    gtk::init().map_err(|_| FAILED)?;
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_entry_password_hint_timeout(0);
        settings.set_gtk_entry_select_on_focus(false);
        settings.set_gtk_enable_primary_paste(false);
    }
    let risk = Session::swap_active().unwrap_or(true);
    let app = App::new(risk);
    app.connect();
    app.ui.window.show_all();
    app.ui.source.grab_focus();
    app.tick();
    if testing {
        #[cfg(feature = "smoke")]
        smoke::drive(app.clone())?;
    } else {
        let _ = std::io::stdout().lock().write_all(READY);
        let _ = std::io::stdout().lock().flush();
    }
    gtk::main();
    Ok(())
}

struct Leaf {
    path: Vec<usize>,
    text: Zeroizing<String>,
}
#[derive(Default)]
struct Document {
    id: i64,
    revision: i64,
    previous: Option<i64>,
    append: usize,
    leaves: Vec<Leaf>,
}

fn sample(s: &str, limit: usize) -> String {
    s.chars()
        .take(limit)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn collect(node: &Value, path: &mut Vec<usize>, leaves: &mut Vec<Leaf>) {
    if path.len() > 64 || leaves.len() >= 501 {
        return;
    }
    let kind = node["Type"].as_str().unwrap_or("");
    let raw = match kind {
        "NodeText" => node["Data"].as_str(),
        "NodeTextMark"
            if node["TextMarkType"].as_str().is_some_and(|types| {
                types.split_whitespace().all(|s| {
                    matches!(
                        s,
                        "strong" | "em" | "s" | "u" | "sup" | "sub" | "mark" | "code" | "kbd"
                    )
                })
            }) && node.get("TextMarkInlineMathContent").is_none() =>
        {
            node["TextMarkTextContent"].as_str()
        }
        "NodeParagraph" | "NodeHeading"
            if node["Children"].is_null()
                || node["Children"].as_array().is_some_and(Vec::is_empty) =>
        {
            Some("")
        }
        "NodeDocument" | "NodeParagraph" | "NodeHeading" | "NodeBlockquote" | "NodeList"
        | "NodeListItem" | "NodeSuperBlock" => {
            if let Some(nodes) = node["Children"].as_array() {
                for (i, n) in nodes.iter().enumerate() {
                    path.push(i);
                    collect(n, path, leaves);
                    path.pop();
                    if leaves.len() > 500 {
                        break;
                    }
                }
            }
            None
        }
        _ => None,
    };
    if let Some(text) = raw.filter(|s| s.len() <= 1 << 20 && !s.contains('\0')) {
        leaves.push(Leaf {
            path: path.clone(),
            text: Zeroizing::new(text.into()),
        })
    }
}

enum Reply {
    Open(Result<Session>),
    Save(Session, Result<()>),
}
struct Job {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Reply>,
}

struct App {
    ui: Widgets,
    risk: bool,
    job: RefCell<Option<Job>>,
    session: RefCell<Option<Session>>,
    doc: RefCell<Document>,
    working: Cell<bool>,
    pending: Cell<bool>,
    closing: Cell<bool>,
    last: Cell<(Instant, SystemTime)>,
}

fn secret(entry: &gtk::Entry) -> Zeroizing<String> {
    let text = Zeroizing::new(entry.buffer().text());
    entry.set_text("");
    text
}

fn absolute(entry: &gtk::Entry) -> Result<PathBuf> {
    let p = PathBuf::from(entry.text().as_str());
    if !p.is_absolute() {
        return Err(Error::Invalid("请填写绝对路径"));
    }
    Ok(p)
}

impl App {
    fn new(risk: bool) -> Rc<Self> {
        Rc::new(Self {
            ui: Widgets::new(risk),
            risk,
            job: RefCell::new(None),
            session: RefCell::new(None),
            doc: RefCell::new(Document::default()),
            working: Cell::new(false),
            pending: Cell::new(false),
            closing: Cell::new(false),
            last: Cell::new((Instant::now(), SystemTime::now())),
        })
    }
    fn page(&self, page: &str) {
        self.ui.stack.set_visible_child_name(page);
        self.ui.status.set_text("");
        self.ui.lock.set_label(if matches!(page, "open" | "done") {
            "关闭"
        } else {
            "立即锁定并退出"
        });
    }
    fn active(&self, page: &str) -> bool {
        self.ui.stack.visible_child_name().as_deref() == Some(page)
    }
    // The wall clock catches sleep on Linux where CLOCK_MONOTONIC may
    // pause. Never let the first key after resume reset an expired timer.
    fn elapsed(&self) -> u64 {
        let (instant, wall) = self.last.get();
        instant
            .elapsed()
            .max(wall.elapsed().unwrap_or(Duration::MAX))
            .as_secs()
    }
    fn touch(&self) -> bool {
        if self.closing.get() {
            return false;
        }
        if self.elapsed() >= IDLE {
            self.lock();
            return false;
        }
        self.last.set((Instant::now(), SystemTime::now()));
        true
    }
    fn clear_passwords(&self) {
        for e in [
            &self.ui.password,
            &self.ui.old,
            &self.ui.new,
            &self.ui.confirm,
        ] {
            e.set_text("");
        }
    }
    fn clear(&self) {
        self.working.set(true);
        self.clear_passwords();
        self.ui.docs.remove_all();
        self.ui.fragments.remove_all();
        buffer(&self.ui.body).set_text("");
        buffer(&self.ui.preview).set_text("");
        self.ui.ime.set_active(false);
        self.ui.body.set_im_module(Some("gtk-im-context-simple"));
        self.doc.replace(Document::default());
        self.session.take();
        self.pending.set(false);
        self.working.set(false);
    }
    fn cancel(&self) {
        if let Some(job) = self.job.borrow().as_ref() {
            job.cancel.store(true, Ordering::Relaxed);
            self.ui.cancel.set_sensitive(false);
            self.ui.wait.set_text("正在取消并清理临时文件…");
        }
    }
    fn lock(&self) {
        self.closing.set(true);
        self.ui.window.hide();
        self.cancel();
        self.clear();
        if self.job.borrow().is_none() {
            gtk::main_quit();
        }
    }
    fn close(&self) {
        if self.active("busy") {
            self.cancel();
            return;
        }
        if self.pending.get()
            || self
                .session
                .borrow()
                .as_ref()
                .is_some_and(Session::is_dirty)
        {
            self.clear_passwords();
            self.page("closing");
            self.ui.resume.grab_focus();
        } else {
            self.lock()
        }
    }
    fn task(&self, message: &str, op: impl FnOnce(&AtomicBool) -> Reply + Send + 'static) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (send, rx) = mpsc::channel();
        self.job.replace(Some(Job {
            cancel: cancel.clone(),
            rx,
        }));
        self.page("busy");
        self.ui.wait.set_text(message);
        self.ui.cancel.set_sensitive(true);
        std::thread::spawn(move || {
            let _ = send.send(op(&cancel));
        });
    }
    fn open(&self) -> Result<()> {
        let password = secret(&self.ui.password);
        if self.risk && !self.ui.swap.is_active() {
            return Err(Error::Invalid("请先确认交换区风险"));
        }
        let path = absolute(&self.ui.source)?;
        let backup = (!self.ui.backup.text().is_empty())
            .then(|| absolute(&self.ui.backup))
            .transpose()?;
        if password.is_empty() {
            return Err(Error::Invalid("请输入源主密码"));
        }
        self.task(
            "正在验证主密码、文档和所有附件…",
            move |cancel| {
                Reply::Open(Session::unlock_cancellable(
                    &path,
                    &password,
                    backup.as_deref(),
                    cancel,
                ))
            },
        );
        Ok(())
    }
    fn save(&self) -> Result<()> {
        let old = secret(&self.ui.old);
        let new = secret(&self.ui.new);
        let confirm = secret(&self.ui.confirm);
        if old.is_empty() || new.is_empty() || new != confirm {
            return Err(Error::Invalid("请填写源主密码，并两次输入相同的新主密码"));
        }
        let target = absolute(&self.ui.target)?;
        let mut session = self.session.take().ok_or(FAILED)?;
        self.task(
            "正在重新核验源数据并加密新副本…",
            move |cancel| {
                let result = session
                    .save_as_cancellable(&target, &old, &new, cancel)
                    .map(|_| ());
                Reply::Save(session, result)
            },
        );
        Ok(())
    }
    fn opened(&self, session: Session) -> Result<()> {
        fn append_tree(
            combo: &gtk::ComboBoxText,
            entries: &[obobsang::workspace::Entry],
            parent: Option<i64>,
            depth: usize,
        ) {
            for n in entries.iter().filter(|e| e.parent == parent) {
                let prefix = if depth == 0 {
                    String::new()
                } else {
                    format!("{}↳ ", "  ".repeat(depth.min(8)))
                };
                let title = sample(&n.title, 32);
                combo.append(
                    Some(&n.id.to_string()),
                    &format!("文档 {}   {prefix}{title}", n.id),
                );
                append_tree(combo, entries, Some(n.id), depth + 1);
            }
        }
        let tree = session.tree()?;
        self.working.set(true);
        append_tree(&self.ui.docs, &tree, None, 0);
        self.session.replace(Some(session));
        self.ui.docs.set_active(Some(0));
        self.working.set(false);
        self.page("edit");
        self.load(0)
    }
    fn complete(&self, reply: Reply) -> Result<()> {
        match reply {
            Reply::Open(Ok(session)) => self.opened(session)?,
            Reply::Open(Err(e)) => {
                self.page("open");
                self.ui.password.grab_focus();
                return Err(e);
            }
            Reply::Save(_, Ok(())) => {
                self.clear();
                self.page("done");
                self.ui.saved.set_text(self.ui.target.text().as_str());
            }
            Reply::Save(session, Err(e)) => {
                self.session.replace(Some(session));
                self.page("save");
                self.ui.old.grab_focus();
                return Err(e);
            }
        }
        Ok(())
    }
    fn report(&self, result: Result<()>) {
        if let Err(error) = result {
            self.ui.status.set_text(&error.to_string());
        }
    }
    fn tick(&self) {
        if !self.closing.get() {
            let elapsed = self.elapsed();
            if elapsed >= IDLE {
                self.lock();
                return;
            }
            let t = IDLE - elapsed;
            self.ui
                .clock
                .set_text(&format!("{:02}:{:02} 后自动退出", t / 60, t % 60));
        }
        let Some(result) = self.job.borrow().as_ref().map(|job| job.rx.try_recv()) else {
            return;
        };
        if matches!(result, Err(TryRecvError::Empty)) {
            return;
        }
        let cancelled = self
            .job
            .take()
            .is_some_and(|j| j.cancel.load(Ordering::Relaxed));
        if self.closing.get() {
            drop(result);
            gtk::main_quit();
            return;
        }
        match result {
            Ok(Reply::Open(Ok(_))) if cancelled => self.page("open"),
            Ok(reply) => self.report(self.complete(reply)),
            Err(_) => self.lock(),
        }
    }
    fn load(&self, choose: u32) -> Result<()> {
        // A failed projection must not leave the previous note editable
        // under the newly selected title.
        self.working.set(true);
        self.doc.replace(Document::default());
        self.ui.fragments.remove_all();
        buffer(&self.ui.body).set_text("");
        buffer(&self.ui.preview).set_text("");
        self.ui.body.set_sensitive(false);
        self.ui.fragments.set_sensitive(false);
        self.ui.reset.set_sensitive(false);
        self.ui.undo.set_sensitive(false);
        self.ui.apply.set_sensitive(false);
        self.ui.next.set_sensitive(true);
        self.ui.docs.set_sensitive(true);
        self.pending.set(false);
        self.working.set(false);
        let id = self
            .ui
            .docs
            .active_id()
            .and_then(|v| v.parse::<i64>().ok())
            .ok_or(FAILED)?;
        let session = self.session.borrow();
        let store = session.as_ref().ok_or(FAILED)?;
        let note = store.get(id)?;
        let root = store.display_document(id, note.revision)?;
        let append = root["Children"].as_array().ok_or(FAILED)?.len();
        let mut leaves = vec![];
        collect(&root, &mut vec![], &mut leaves);
        let mut preview = note.body.chars().take(64_000).collect::<String>();
        if preview.len() < note.body.len() {
            preview.push_str("\n… 仅预览前 64000 个字符")
        }
        if leaves.len() > 500 {
            leaves.truncate(500);
            preview.push_str("\n… 只列出前 500 个可编辑片段")
        }
        let previous = store.history(id)?.first().map(|v| v.revision);
        self.working.set(true);
        buffer(&self.ui.preview).set_text(&preview);
        self.ui.body.set_sensitive(true);
        self.ui.fragments.append_text("＋ 在文末添加段落");
        for (pos, leaf) in leaves.iter().enumerate() {
            let title = sample(&leaf.text, 32);
            self.ui
                .fragments
                .append_text(&format!("片段 {}   {title}", pos + 1));
        }
        self.ui
            .fragments
            .set_active(Some(choose.min(leaves.len() as u32)));
        self.doc.replace(Document {
            id,
            revision: note.revision,
            append,
            previous,
            leaves,
        });
        self.working.set(false);
        self.reset();
        Ok(())
    }
    fn actions(&self, pending: bool) {
        self.pending.set(pending);
        self.ui.apply.set_sensitive(pending);
        self.ui.reset.set_sensitive(pending);
        self.ui
            .undo
            .set_sensitive(!pending && self.doc.borrow().previous.is_some());
        self.ui.next.set_sensitive(!pending);
        self.ui.docs.set_sensitive(!pending);
        self.ui.fragments.set_sensitive(!pending);
        self.ui.status.set_text(if pending {
            "请应用或放弃本次输入，再切换片段或另存。"
        } else if self
            .session
            .borrow()
            .as_ref()
            .is_some_and(Session::is_dirty)
        {
            "修改仅保存在内存中。退出前请另存加密副本。"
        } else {
            "上方为正文预览。请选择文字片段，或在下方输入新段落。"
        });
    }
    fn reset(&self) {
        let doc = self.doc.borrow();
        let index = self.ui.fragments.active().unwrap_or_default() as usize;
        let value = index
            .checked_sub(1)
            .and_then(|i| doc.leaves.get(i))
            .map(|leaf| leaf.text.as_str())
            .unwrap_or("");
        self.working.set(true);
        buffer(&self.ui.body).set_text(value);
        self.working.set(false);
        self.actions(false);
    }
    fn apply(&self) -> Result<()> {
        let index = self.ui.fragments.active().ok_or(FAILED)?;
        let buf = buffer(&self.ui.body);
        let text = buf
            .text(&buf.start_iter(), &buf.end_iter(), true)
            .ok_or(FAILED)?
            .to_string();
        {
            let doc = self.doc.borrow();
            let edit = if index == 0 {
                if text.trim().is_empty() {
                    return Err(Error::Invalid("请输入新段落的文字"));
                }
                Edit::Insert {
                    index: doc.append,
                    text,
                    level: 0,
                }
            } else {
                let leaf = doc.leaves.get(index as usize - 1).ok_or(FAILED)?;
                Edit::Text {
                    path: leaf.path.clone(),
                    text,
                }
            };
            self.session.borrow_mut().as_mut().ok_or(FAILED)?.edit(
                doc.id,
                doc.revision,
                vec![edit],
            )?;
        }
        self.load(index)
    }
    fn undo(&self) -> Result<()> {
        {
            let doc = self.doc.borrow();
            self.session.borrow_mut().as_mut().ok_or(FAILED)?.restore(
                doc.id,
                doc.revision,
                doc.previous.ok_or(FAILED)?,
            )?;
        }
        self.load(0)
    }
    fn connect(self: &Rc<Self>) {
        macro_rules! on {
            ($button:ident,$app:ident,$handler:expr) => {
                let $app = self.clone();
                self.ui.$button.connect_clicked(move |_| {
                    if $app.touch() {
                        $handler;
                    }
                });
            };
        }
        on!(unlock, a, a.report(a.open()));
        on!(apply, a, a.report(a.apply()));
        on!(undo, a, a.report(a.undo()));
        on!(reset, a, a.reset());
        on!(next, a, {
            a.ui.target.set_text("");
            a.page("save");
            a.ui.target.grab_focus();
        });
        on!(save, a, a.report(a.save()));
        on!(back, a, {
            a.clear_passwords();
            a.page("edit");
            a.reset();
        });
        on!(lock, a, a.lock());
        on!(discard, a, a.lock());
        on!(resume, a, a.page("edit"));
        on!(cancel, a, a.cancel());
        let a = self.clone();
        self.ui.window.connect_delete_event(move |_, _| {
            a.close();
            Propagation::Stop
        });
        let a = self.clone();
        self.ui.window.connect_key_press_event(move |_, _| {
            if a.touch() {
                Propagation::Proceed
            } else {
                Propagation::Stop
            }
        });
        let a = self.clone();
        self.ui.window.connect_scroll_event(move |_, _| {
            if a.touch() {
                Propagation::Proceed
            } else {
                Propagation::Stop
            }
        });
        let a = self.clone();
        self.ui.docs.connect_changed(move |_| {
            if !a.working.get() && a.touch() {
                a.report(a.load(0))
            }
        });
        let a = self.clone();
        self.ui.fragments.connect_changed(move |_| {
            if !a.working.get() && a.touch() {
                a.reset()
            }
        });
        let a = self.clone();
        self.ui.ime.connect_toggled(move |w| {
            a.ui.body.set_im_module(if w.is_active() {
                None
            } else {
                Some("gtk-im-context-simple")
            })
        });
        let a = self.clone();
        buffer(&self.ui.body).connect_changed(move |_| {
            if !a.working.get() && a.touch() {
                a.actions(true)
            }
        });
        let a = self.clone();
        glib::timeout_add_local(Duration::from_millis(160), move || {
            a.tick();
            ControlFlow::Continue
        });
    }
}
