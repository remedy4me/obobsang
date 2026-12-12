use gtk::{
    Box as Panel, Button, CheckButton, ComboBoxText, Entry, Label, Orientation, Stack, TextBuffer,
    TextView, Window, gdk, glib::Propagation, prelude::*,
};

pub(super) struct Widgets {
    pub window: Window,
    pub stack: Stack,
    pub status: Label,
    pub clock: Label,
    pub lock: Button,

    pub source: Entry,
    pub backup: Entry,
    pub password: Entry,
    pub swap: CheckButton,
    pub unlock: Button,

    pub docs: ComboBoxText,
    pub preview: TextView,
    pub fragments: ComboBoxText,
    pub body: TextView,
    pub ime: CheckButton,
    pub apply: Button,
    pub reset: Button,
    pub undo: Button,
    pub next: Button,

    pub target: Entry,
    pub old: Entry,
    pub new: Entry,
    pub confirm: Entry,
    pub back: Button,
    pub save: Button,
    pub cancel: Button,
    pub wait: Label,
    pub saved: Label,
    pub resume: Button,
    pub discard: Button,
}

fn vertical() -> Panel {
    Panel::new(Orientation::Vertical, 10)
}
fn row() -> Panel {
    Panel::new(Orientation::Horizontal, 8)
}
fn caption(value: &str) -> Label {
    let label = Label::new(Some(value));
    label.set_line_wrap(true);
    label.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_max_width_chars(70);
    label.set_xalign(0.);
    label
}

fn heading(parent: &Panel, title: &str, help: &str) {
    let text = caption(title);
    text.style_context().add_class("heading");
    parent.pack_start(&text, false, false, 0);
    parent.pack_start(&caption(help), false, false, 0);
}

fn action(title: &str) -> Button {
    let button = Button::with_label(title);
    button.style_context().add_class("suggested-action");
    button
}

fn field(parent: &Panel, name: &str, example: &str, secret: bool) -> Entry {
    let area = vertical();
    area.set_spacing(5);
    area.pack_start(&caption(name), false, false, 0);
    let entry = Entry::new();
    entry.set_placeholder_text(Some(example));
    entry.set_max_length(if secret { 8193 } else { 4096 });
    entry.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::NO_EMOJI);
    if secret {
        entry.set_visibility(false);
        entry.set_input_purpose(gtk::InputPurpose::Password);
        entry.set_im_module(Some("gtk-im-context-simple"));
        entry.connect_copy_clipboard(|w| w.stop_signal_emission_by_name("copy-clipboard"));
        entry.connect_cut_clipboard(|w| w.stop_signal_emission_by_name("cut-clipboard"));
        entry.connect_paste_clipboard(|w| w.stop_signal_emission_by_name("paste-clipboard"));
        secure_input(&entry);
    }
    area.pack_start(&entry, false, false, 0);
    parent.pack_start(&area, false, false, 0);
    entry
}

fn secure_input(widget: &impl IsA<gtk::Widget>) {
    widget.drag_dest_unset();
    widget.drag_source_unset();
    widget.connect_drag_begin(|_, ctx| ctx.drag_cancel());
    widget.connect_drag_data_get(|w, _, _, _, _| w.stop_signal_emission_by_name("drag-data-get"));
    widget.connect_popup_menu(|_| true);
    widget.connect_button_press_event(|_, event| {
        if event.button() == 1 {
            Propagation::Proceed
        } else {
            Propagation::Stop
        }
    });
}

pub(super) fn buffer(view: &TextView) -> TextBuffer {
    view.buffer().expect("GTK text buffer")
}

fn text(parent: &Panel, editable: bool) -> TextView {
    let view = TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_editable(editable);
    view.set_cursor_visible(editable);
    view.set_left_margin(12);
    view.set_right_margin(12);
    view.set_top_margin(10);
    view.set_bottom_margin(10);
    view.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::NO_EMOJI);
    view.set_im_module(Some("gtk-im-context-simple"));
    secure_input(&view);
    view.connect_copy_clipboard(|w| w.stop_signal_emission_by_name("copy-clipboard"));
    view.connect_cut_clipboard(|w| w.stop_signal_emission_by_name("cut-clipboard"));
    view.connect_paste_clipboard(|w| w.stop_signal_emission_by_name("paste-clipboard"));
    // GtkTextView automatically registers PRIMARY when realized. Turn it
    // off before there can be a selection. Balance GTK's cleanup only after
    // collapsing the selection, so destruction never publishes text either.
    view.connect_realize(|v| {
        buffer(v).remove_selection_clipboard(&v.clipboard(&gdk::SELECTION_PRIMARY));
    });
    view.connect_unrealize(|v| {
        let buf = buffer(v);
        buf.place_cursor(&buf.start_iter());
        buf.add_selection_clipboard(&v.clipboard(&gdk::SELECTION_PRIMARY));
    });
    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_min_content_height(92);
    scroller.set_shadow_type(gtk::ShadowType::In);
    scroller.add(&view);
    parent.pack_start(&scroller, true, true, 0);
    view
}

impl Widgets {
    pub fn new(risk: bool) -> Self {
        let window = Window::new(gtk::WindowType::Toplevel);
        window.set_title("Obobsang · 加密笔记本");
        window.set_default_size(792, 632);
        window.set_position(gtk::WindowPosition::Center);
        let css = gtk::CssProvider::new();
        if let Some(screen) = gdk::Screen::default() {
            let _=css.load_from_data(b".heading {font-size: 18px; font-weight: bold;} .status {font-size: 13px;} textview {font-size: 15px;} button {padding: 6px 12px;} entry {min-height: 36px;}");
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        let base = vertical();
        base.set_border_width(22);
        let head = row();
        let title = caption("加密笔记本");
        title.style_context().add_class("heading");
        head.pack_start(&title, true, true, 0);
        let clock = caption("");
        head.pack_start(&clock, false, false, 0);
        let lock = Button::with_label("关闭");
        head.pack_start(&lock, false, false, 0);
        base.pack_start(&head, false, false, 0);
        base.pack_start(
            &gtk::Separator::new(Orientation::Horizontal),
            false,
            false,
            2,
        );
        let stack = Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::None);
        base.pack_start(&stack, true, true, 4);
        let status = caption("");
        status.style_context().add_class("status");
        base.pack_end(&status, false, false, 0);
        window.add(&base);

        let open = vertical();
        heading(
            &open,
            "临时解锁",
            "请选择已停止写入的原版加密本副本。正文只在独立进程的内存中编辑，退出后不保留。",
        );
        let source = field(&open, "加密笔记本目录", "/…/data/笔记本ID", false);
        let backup = field(
            &open,
            "外部密钥备份（可选）",
            "留空使用 data/.siyuan/data-crypto-backup.json",
            false,
        );
        let password = field(&open, "源主密码", "请直接输入，不使用剪贴板", true);
        let swap = CheckButton::with_label("交换区已启用或状态未知，我了解明文可能被系统写入磁盘");
        if risk {
            open.pack_start(&swap, false, false, 0)
        }
        let unlock = action("验证并解锁");
        open.pack_end(&unlock, false, false, 0);
        open.pack_end(
            &caption("笔记本名称和文件路径可见。闲置 5 分钟后自动退出，未另存的内容会丢失。"),
            false,
            false,
            0,
        );
        stack.add_named(&open, "open");

        let edit = vertical();
        let docs = ComboBoxText::new();
        edit.pack_start(&docs, false, false, 0);
        let preview = text(&edit, false);
        let fragments = ComboBoxText::new();
        edit.pack_start(&fragments, false, false, 0);
        let body = text(&edit, true);
        let ime = CheckButton::with_label("允许系统输入法处理编辑文字（输入法可能记录内容）");
        edit.pack_start(&ime, false, false, 0);
        let controls = row();
        let apply = action("应用到内存");
        let reset = Button::with_label("放弃输入");
        let undo = Button::with_label("恢复上一版");
        let next = Button::with_label("另存加密副本…");
        for b in [&apply, &reset, &undo] {
            controls.pack_start(b, false, false, 0)
        }
        controls.pack_end(&next, false, false, 0);
        edit.pack_start(&controls, false, false, 0);
        stack.add_named(&edit, "edit");

        let export = vertical();
        heading(
            &export,
            "另存并锁定",
            "将创建全新的加密数据目录及配套密钥备份。请妥善保存新主密码和整个目录。原本保持不变。",
        );
        let target = field(
            &export,
            "新目录的绝对路径",
            "指定源 data 之外尚不存在的新目录",
            false,
        );
        let old = field(&export, "重新验证源主密码", "源主密码", true);
        let new = field(&export, "新副本主密码", "请使用强密码", true);
        let confirm = field(&export, "确认新密码", "请再次输入", true);
        let buttons = row();
        let back = Button::with_label("返回编辑");
        let save = action("加密另存并锁定");
        buttons.pack_start(&back, false, false, 0);
        buttons.pack_end(&save, false, false, 0);
        export.pack_end(&buttons, false, false, 0);
        stack.add_named(&export, "save");

        let busy = vertical();
        let wait = caption("");
        let cancel = Button::with_label("取消本次操作");
        busy.set_valign(gtk::Align::Center);
        busy.pack_start(&wait, false, false, 0);
        busy.pack_start(&cancel, false, false, 0);
        stack.add_named(&busy, "busy");

        let done = vertical();
        done.set_valign(gtk::Align::Center);
        heading(
            &done,
            "已加密另存，会话已锁定",
            "请保留完整目录及其中的密钥备份。",
        );
        let saved = caption("");
        done.pack_start(&saved, false, false, 0);
        stack.add_named(&done, "done");

        let closing = vertical();
        closing.set_valign(gtk::Align::Center);
        heading(
            &closing,
            "放弃未另存的修改？",
            "锁定将永久放弃本次会话的所有编辑。请先另存加密副本。",
        );
        let resume = action("继续编辑");
        let discard = Button::with_label("放弃修改并退出");
        closing.pack_start(&resume, false, false, 0);
        closing.pack_start(&discard, false, false, 0);
        stack.add_named(&closing, "closing");
        Self {
            window,
            stack,
            status,
            clock,
            lock,
            source,
            backup,
            password,
            swap,
            unlock,
            docs,
            preview,
            fragments,
            body,
            ime,
            apply,
            reset,
            undo,
            next,
            target,
            old,
            new,
            confirm,
            back,
            save,
            cancel,
            wait,
            saved,
            resume,
            discard,
        }
    }
}
