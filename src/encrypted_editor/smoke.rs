//! Compiled only by the smoke feature. Exercise real GTK signals and the
//! asynchronous session worker. The driver never requests clipboard data.
use super::*;
use gtk::gdk;

fn line() -> Result<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0u8; 512]);
    for pos in 0..bytes.len() {
        if rustix::io::read(std::io::stdin(), &mut bytes[pos..=pos]).map_err(|_| FAILED)? != 1 {
            return Err(FAILED);
        }
        if bytes[pos] == b'\n' {
            let text = std::str::from_utf8(&bytes[..pos]).map_err(|_| FAILED)?;
            if text.is_empty() || text.contains(['\r', '\0']) {
                return Err(FAILED);
            }
            return Ok(Zeroizing::new(text.to_owned()));
        }
    }
    Err(FAILED)
}

fn check(ok: bool) -> Result<()> {
    ok.then_some(()).ok_or(FAILED)
}

pub(super) fn drive(app: Rc<App>) -> Result<()> {
    use rustix::fs::{FileType, fstat};
    check(
        FileType::from_raw_mode(fstat(std::io::stdin()).map_err(|_| FAILED)?.st_mode)
            == FileType::Fifo,
    )?;
    let mut args = std::env::args().skip(2);
    let mode = args.next().ok_or(FAILED)?;
    check(matches!(mode.as_str(), "manual" | "idle" | "save"))?;
    let source = args.next().ok_or(FAILED)?;
    let backup = args.next().ok_or(FAILED)?;
    let target = args.next().ok_or(FAILED)?;
    check(args.next().is_none())?;
    let old = line()?;
    let fresh = line()?;
    let marker = line()?;
    let mut step = 0;
    let waiter = app.clone();
    let advance = move |step: u8| -> Result<bool> {
        let ui = &app.ui;
        match step {
            0 => {
                ui.source.set_text(&source);
                ui.backup.set_text(&backup);
                check(!ui.password.property::<bool>("visibility"))?;
                if app.risk {
                    ui.password.set_text(&old);
                    ui.unlock.emit_clicked();
                    check(app.active("open") && ui.password.text().is_empty())?;
                    ui.swap.set_active(true);
                }
                ui.password.set_text(&fresh);
                ui.unlock.emit_clicked();
                check(app.active("busy") && ui.password.text().is_empty())?;
            }
            1 => {
                check(
                    app.active("open")
                        && app.session.borrow().is_none()
                        && !ui.status.text().is_empty(),
                )?;
                ui.password.set_text(&old);
                ui.unlock.emit_clicked();
                ui.cancel.emit_clicked();
            }
            2 => {
                check(app.active("open") && app.session.borrow().is_none())?;
                ui.password.set_text(&old);
                ui.unlock.emit_clicked();
            }
            3 => {
                check(app.active("edit") && app.session.borrow().is_some())?;
                let id = app.doc.borrow().id;
                ui.docs.set_active(Some(1));
                check(app.doc.borrow().id != id)?;
                ui.docs.set_active(Some(0));
                ui.fragments.set_active(Some(1));
                check(app.doc.borrow().id == id && ui.fragments.active() == Some(1))?;
                let text = buffer(&ui.body);
                text.set_text("discarded-gtk-marker");
                text.select_range(&text.start_iter(), &text.end_iter());
                ui.body.emit_copy_clipboard();
                ui.body.emit_cut_clipboard();
                check(text.has_selection() && text.char_count() == 20)?;
                for which in [&gdk::SELECTION_PRIMARY, &gdk::SELECTION_CLIPBOARD] {
                    let owner = ui.body.clipboard(which).owner();
                    check(
                        owner
                            .is_none_or(|o| !o.is::<gtk::TextBuffer>() && !o.is::<gtk::TextView>()),
                    )?;
                }
                check(ui.apply.is_sensitive() && !ui.next.is_sensitive())?;
                ui.apply.emit_clicked();
                check(ui.undo.is_sensitive() && app.doc.borrow().revision == 2)?;
                ui.undo.emit_clicked();
                check(app.doc.borrow().revision == 3 && ui.fragments.active() == Some(0))?;
                text.set_text(&marker);
                ui.apply.emit_clicked();
                check(app.doc.borrow().revision == 4 && ui.next.is_sensitive())?;
                app.close();
                check(app.active("closing"))?;
                ui.resume.emit_clicked();
                check(app.active("edit"))?;
                if mode != "save" {
                    if mode == "manual" {
                        ui.lock.emit_clicked()
                    } else {
                        app.last.set((
                            Instant::now() - Duration::from_secs(IDLE + 1),
                            SystemTime::now(),
                        ));
                        app.tick();
                    }
                    check(
                        app.closing.get()
                            && app.session.borrow().is_none()
                            && buffer(&ui.preview).char_count() == 0
                            && text.char_count() == 0,
                    )?;
                    return Ok(true);
                }
                ui.next.emit_clicked();
                check(app.active("save") && ui.target.text().is_empty())?;
                ui.old.set_text(&old);
                ui.target.set_text(&target);
                ui.back.emit_clicked();
                check(app.active("edit") && ui.old.text().is_empty())?;
                ui.next.emit_clicked();
                check(ui.target.text().is_empty())?;
                ui.target.set_text(&target);
                ui.old.set_text(&fresh);
                ui.new.set_text(&fresh);
                ui.confirm.set_text(&fresh);
                ui.save.emit_clicked();
                check(
                    app.active("busy")
                        && ui.old.text().is_empty()
                        && ui.new.text().is_empty()
                        && ui.confirm.text().is_empty(),
                )?;
            }
            4 | 5 => {
                check(
                    app.active("save")
                        && !ui.status.text().is_empty()
                        && !std::path::Path::new(&target).exists(),
                )?;
                ui.old.set_text(&old);
                ui.new.set_text(&fresh);
                ui.confirm.set_text(&fresh);
                ui.save.emit_clicked();
                if step == 4 {
                    ui.cancel.emit_clicked()
                }
            }
            _ => {
                check(
                    app.active("done")
                        && app.session.borrow().is_none()
                        && buffer(&ui.body).char_count() == 0
                        && buffer(&ui.preview).char_count() == 0,
                )?;
                ui.lock.emit_clicked();
                return Ok(true);
            }
        }
        Ok(false)
    };
    glib::timeout_add_local(Duration::from_millis(80), move || {
        if waiter.job.borrow().is_some() {
            return ControlFlow::Continue;
        }
        match advance(step) {
            Ok(false) => {
                step += 1;
                ControlFlow::Continue
            }
            Ok(true) => {
                println!("verified");
                ControlFlow::Break
            }
            Err(_) => {
                eprintln!("editor smoke stage {step}");
                std::process::exit(2)
            }
        }
    });
    Ok(())
}
