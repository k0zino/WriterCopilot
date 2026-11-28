//! Native desktop frontend. It shares no widget or display dependencies with the terminal.

mod appearance;
mod preview;
mod widgets;

use crate::{
    document::{Document, Face, Format, Kind, Proposal, Selection, anchor, char_offset},
    model::{DEFAULT_PROMPT, Model, RevisionContext},
    palette::{Palette, Store},
    project::Project,
    tui::changed,
};
use adw::prelude::*;
use anyhow::{Context, Result, ensure};
use gtk::{Align, gdk, gio, glib, pango};
use preview::Preview;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use widgets::*;

#[derive(Default)]
struct State {
    project: Option<Project>,
    doc: Option<Arc<Document>>,
    files: Vec<PathBuf>,
    spans: Vec<(i32, i32, i32)>, // start with marker, start of text, end
    selected: Option<Selection>,
    proposal: Option<Proposal>,
    templates: Vec<String>,
    skills: Vec<String>,
}

struct Ui {
    window: adw::ApplicationWindow,
    toast: adw::ToastOverlay,
    project_split: adw::OverlaySplitView,
    inspector: adw::OverlaySplitView,
    inspector_button: gtk::ToggleButton,
    tabs: adw::ViewStack,
    content: gtk::Stack,
    project_title: gtk::Label,
    project_detail: gtk::Label,
    files: gtk::ListBox,
    doc_title: gtk::Label,
    doc_format: gtk::Label,
    reader_info: gtk::Label,
    reader: gtk::TextView,
    sidebar: gtk::Stack,
    selection_title: gtk::Label,
    selection_body: gtk::Label,
    isolated: adw::SwitchRow,
    template: adw::ComboRow,
    skill: adw::ComboRow,
    prompt: gtk::TextView,
    suggest: gtk::Button,
    manual: gtk::Button,
    status: gtk::Label,
    old: gtk::Label,
    new: gtk::Label,
    review_scope: gtk::Label,
    layout: gtk::Stack,
    layout_help: gtk::Label,
    layout_empty: adw::StatusPage,
    source: gtk::TextView,
    preview: Rc<Preview>,
    source_save: gtk::Button,
    source_reset: gtk::Button,
    external: gtk::Button,
    open_pdf: gtk::Button,
    model: Model,
    store: Store,
    theme: RefCell<Option<Palette>>,
    style_css: gtk::CssProvider,
    theme_css: gtk::CssProvider,
    state: RefCell<State>,
    reloading: Cell<bool>,
    pending_signal: Cell<bool>,
    active_block: Cell<Option<usize>>,
    request: Cell<u64>,
    busy: Cell<bool>,
    dirty: Cell<bool>,
}

impl Drop for Ui {
    fn drop(&mut self) {
        let display = gtk::prelude::WidgetExt::display(&self.window);
        gtk::style_context_remove_provider_for_display(&display, &self.theme_css);
        gtk::style_context_remove_provider_for_display(&display, &self.style_css);
    }
}

fn split_button(split: &adw::OverlaySplitView, icon: &str, title: &str) -> gtk::ToggleButton {
    let b = gtk::ToggleButton::builder()
        .icon_name(icon)
        .tooltip_text(title)
        .build();
    split
        .bind_property("show-sidebar", &b, "active")
        .sync_create()
        .bidirectional()
        .build();
    b
}

impl Ui {
    fn build(app: &adw::Application, store: Store) -> Rc<Self> {
        let model = Model::from_env();
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Writer Copilot")
            .default_width(1360)
            .default_height(850)
            .build();
        window.add_css_class("writer-window");
        window.set_size_request(600, 440);
        let display = gtk::prelude::WidgetExt::display(&window);
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let theme_css = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &display,
            &theme_css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
        let toast = adw::ToastOverlay::new();
        let area = adw::ToolbarView::new();
        toast.set_child(Some(&area));
        window.set_content(Some(&toast));
        let header = adw::HeaderBar::new();
        header.set_centering_policy(adw::CenteringPolicy::Strict);
        area.add_top_bar(&header);
        // ViewStack switches pages without a transition by default.
        let tabs = adw::ViewStack::new();
        let switcher = adw::ViewSwitcher::builder()
            .policy(adw::ViewSwitcherPolicy::Wide)
            .stack(&tabs)
            .build();
        header.set_title_widget(Some(&switcher));

        let project_split = adw::OverlaySplitView::builder()
            .min_sidebar_width(205.0)
            .max_sidebar_width(250.0)
            .sidebar_width_fraction(0.18)
            .show_sidebar(true)
            .build();
        let inspector = adw::OverlaySplitView::builder()
            .min_sidebar_width(330.0)
            .max_sidebar_width(380.0)
            .sidebar_width_fraction(0.27)
            .show_sidebar(true)
            .sidebar_position(gtk::PackType::End)
            .build();
        // The files sidebar is shared; the inspector belongs only to Content.
        // Neither primary page wraps the other or animates the other's sidebar.
        project_split.set_content(Some(&tabs));
        area.set_content(Some(&project_split));
        let files_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("隐藏文稿列表")
            .action_name("win.files-sidebar")
            .build();
        let files_action =
            gio::PropertyAction::new("files-sidebar", &project_split, "show-sidebar");
        window.add_action(&files_action);
        app.set_accels_for_action("win.files-sidebar", &["<Primary><Shift>b"]);
        let toggle = files_toggle.downgrade();
        project_split.connect_show_sidebar_notify(move |split| {
            if let Some(button) = toggle.upgrade() {
                button.set_tooltip_text(Some(if split.shows_sidebar() {
                    "隐藏文稿列表"
                } else {
                    "显示文稿列表"
                }));
            }
        });
        header.pack_start(&files_toggle);
        let open = icon_button("folder-open-symbolic", "打开项目目录");
        open.set_action_name(Some("win.folder"));
        header.pack_start(&open);
        let inspector_button = split_button(&inspector, "sidebar-show-right-symbolic", "改稿面板");
        header.pack_end(&inspector_button);
        let appearance_button = icon_button("preferences-desktop-appearance-symbolic", "配色方案");
        appearance_button.set_action_name(Some("win.appearance"));
        header.pack_end(&appearance_button);
        let menu = gio::Menu::new();
        for (text, action) in [
            ("打开文稿…", "win.open"),
            ("打开项目目录…", "win.folder"),
            ("重新载入", "win.reload"),
            ("显示文稿列表", "win.files-sidebar"),
            ("项目记忆…", "win.memory"),
            ("导入 SKILL.md…", "win.skill"),
            ("配色方案…", "win.appearance"),
        ] {
            menu.append(Some(text), Some(action));
        }
        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("更多操作")
            .menu_model(&menu)
            .build();
        header.pack_end(&menu_button);

        let side = gtk::Box::new(V, 6);
        side.add_css_class("project-sidebar");
        let side_heading = gtk::Box::new(V, 6);
        margins(&side_heading, 24, 17, 10);
        side_heading.append(&label("WRITER COPILOT", &["eyebrow"], false));
        let project_title = label("未打开项目", &["title-3"], false);
        fit_label(&project_title);
        side_heading.append(&project_title);
        let project_detail = label(
            "打开项目目录，统一管理文稿。",
            &["caption", "dim-label"],
            true,
        );
        side_heading.append(&project_detail);
        side.append(&side_heading);
        let files = gtk::ListBox::builder()
            .activate_on_single_click(true)
            .build();
        files.add_css_class("navigation-sidebar");
        margins(&files, 0, 7, 0);
        side.append(&scroll(&files, false));
        let tools = gtk::Box::new(V, 4);
        margins(&tools, 7, 8, 10);
        for (title, action) in [("项目记忆", "win.memory"), ("导入写作技能…", "win.skill")]
        {
            let b = flat(title);
            b.set_action_name(Some(action));
            tools.append(&b);
        }
        side.append(&gtk::Separator::new(H));
        side.append(&tools);
        project_split.set_sidebar(Some(&side));

        let content = gtk::Stack::new();
        let empty = adw::StatusPage::builder()
            .title("从现有稿件开始")
            .description("选择一份 Markdown、LaTeX 或 Word 文稿。 ")
            .icon_name("document-edit-symbolic")
            .build();
        let welcome = buttonbox();
        welcome.set_halign(Align::Center);
        let open = primary("打开项目目录");
        open.set_action_name(Some("win.folder"));
        welcome.append(&open);
        let open = gtk::Button::with_label("打开文稿");
        open.set_action_name(Some("win.open"));
        welcome.append(&open);
        empty.set_child(Some(&welcome));
        content.add_named(&empty, Some("empty"));
        let paper = gtk::Box::new(V, 0);
        paper.add_css_class("paper");
        let title = gtk::Box::new(V, 7);
        margins(&title, 32, 34, 9);
        let doc_format = label("文稿", &["eyebrow"], false);
        title.append(&doc_format);
        let doc_title = label("", &["paper-title"], false);
        fit_label(&doc_title);
        title.append(&doc_title);
        title.append(&label(
            "点击段落，或拖选一句。只在接受建议后写入原稿。",
            &["dim-label"],
            true,
        ));
        paper.append(&clamp(&title));
        let reader = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(13)
            .bottom_margin(45)
            .left_margin(34)
            .right_margin(34)
            .pixels_inside_wrap(5)
            .pixels_below_lines(3)
            .vexpand(true)
            .build();
        reader.add_css_class("reader");
        let tag_table = reader.buffer().tag_table();
        for (i, scale) in [1.60, 1.35, 1.18, 1.08, 1.02, 1.0].into_iter().enumerate() {
            tag_table.add(
                &gtk::TextTag::builder()
                    .name(format!("h{}", i + 1))
                    .weight(700)
                    .scale(scale)
                    .pixels_above_lines(10)
                    .build(),
            );
        }
        for tag in [
            gtk::TextTag::builder().name("bold").weight(700).build(),
            gtk::TextTag::builder()
                .name("italic")
                .style(pango::Style::Italic)
                .build(),
            gtk::TextTag::builder()
                .name("mono")
                .family("monospace")
                .scale(0.91)
                .build(),
            gtk::TextTag::builder()
                .name("protected")
                .scale(0.91)
                .build(),
            gtk::TextTag::builder()
                .name("marker")
                .weight(700)
                .scale(0.90)
                .build(),
            gtk::TextTag::builder()
                .name("opaque")
                .scale(0.86)
                .style(pango::Style::Italic)
                .build(),
            gtk::TextTag::builder()
                .name("active-block")
                .paragraph_background_rgba(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.075))
                .build(),
        ] {
            tag_table.add(&tag);
        }
        let wrap = adw::ClampScrollable::builder()
            .maximum_size(780)
            .tightening_threshold(550)
            .child(&reader)
            .build();
        paper.append(&scroll(&wrap, false));
        let reader_info = label(
            "未选中正文",
            &["caption", "dim-label", "document-footer"],
            false,
        );
        paper.append(&reader_info);
        content.add_named(&paper, Some("paper"));
        inspector.set_content(Some(&content));
        tabs.add_titled_with_icon(
            &inspector,
            Some("content"),
            "内容",
            "document-edit-symbolic",
        );

        let layout_box = gtk::Box::new(V, 0);
        let layout_header = gtk::Box::new(H, 12);
        margins(&layout_header, 12, 16, 12);
        let detail = gtk::Box::new(V, 3);
        detail.set_hexpand(true);
        detail.set_valign(Align::Center);
        detail.append(&label("排版", &["heading"], false));
        let layout_help = label("打开稿件后可查看排版。", &["caption", "dim-label"], true);
        layout_help.set_lines(2);
        fit_label(&layout_help);
        detail.append(&layout_help);
        layout_header.append(&detail);
        let source_reset = gtk::Button::with_label("还原");
        let source_save = primary("保存排版");
        let external = gtk::Button::with_label("在外部打开");
        let open_pdf = gtk::Button::with_label("外部查看 PDF");
        let row = buttonbox();
        row.set_valign(Align::Center);
        for b in [&external, &open_pdf, &source_reset, &source_save] {
            row.append(b);
        }
        layout_header.append(&row);
        layout_box.append(&layout_header);
        layout_box.append(&gtk::Separator::new(H));
        let layout = gtk::Stack::new();
        layout.set_vexpand(true);
        let layout_empty = adw::StatusPage::builder()
            .title("还没有文稿")
            .icon_name("document-page-setup-symbolic")
            .build();
        layout.add_named(&layout_empty, Some("external"));
        let source = gtk::TextView::builder()
            .monospace(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(13)
            .left_margin(15)
            .right_margin(15)
            .build();
        source.add_css_class("source-editor");
        let preview = Preview::new(&source.buffer());
        let source_pane = gtk::Box::new(V, 0);
        source_pane.add_css_class("layout-source");
        let source_header = gtk::Box::new(V, 8);
        margins(&source_header, 13, 16, 12);
        source_header.append(&label("源码", &["heading", "eyebrow"], false));
        source_header.append(&label(
            "保存排版后才写入原稿",
            &["caption", "dim-label"],
            false,
        ));
        source_pane.append(&source_header);
        source_pane.append(&gtk::Separator::new(H));
        source_pane.append(&scroll(&source, true));
        layout.add_named(
            &preview::workspace(&source_pane, &preview.widget),
            Some("source"),
        );
        layout_box.append(&layout);
        tabs.add_titled_with_icon(
            &layout_box,
            Some("layout"),
            "排版",
            "document-page-setup-symbolic",
        );

        let sidebar = gtk::Stack::new();
        sidebar.set_vexpand(true);
        let inspector_body = gtk::Box::new(V, 0);
        inspector_body.add_css_class("inspector");
        inspector_body.append(&sidebar);
        inspector.set_sidebar(Some(&inspector_body));
        let controls = gtk::Box::new(V, 14);
        margins(&controls, 23, 16, 18);
        let h = gtk::Box::new(V, 3);
        h.append(&label("改稿", &["title-2"], false));
        let model_status = if model.configured() {
            format!("{} · {}", model.name, model.host())
        } else {
            "未配置模型 · 手动修改可用".into()
        };
        h.append(&label(&model_status, &["dim-label", "caption"], true));
        controls.append(&h);
        let selection_card = gtk::Box::new(V, 6);
        selection_card.add_css_class("context-card");
        let selection_title = label("选区", &["eyebrow"], false);
        let selection_body = label("点击段落，或者拖选文字。", &["dim-label"], true);
        selection_body.set_lines(5);
        fit_label(&selection_body);
        selection_card.append(&selection_title);
        selection_card.append(&selection_body);
        controls.append(&selection_card);
        let preferences = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        preferences.add_css_class("boxed-list");
        let isolated = adw::SwitchRow::builder()
            .title("独立润色")
            .subtitle("不带入项目记忆和相邻正文")
            .active(true)
            .build();
        let template = adw::ComboRow::builder().title("提示词模板").build();
        let skill = adw::ComboRow::builder().title("写作技能").build();
        template.set_model(Some(&gtk::StringList::new(&["不使用"])));
        skill.set_model(Some(&gtk::StringList::new(&["不使用"])));
        preferences.append(&isolated);
        preferences.append(&template);
        preferences.append(&skill);
        controls.append(&preferences);
        let prompting = gtk::Box::new(V, 6);
        prompting.append(&label("本次提示", &["heading"], false));
        let prompt = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .left_margin(10)
            .right_margin(10)
            .top_margin(9)
            .bottom_margin(9)
            .build();
        let field = scroll(&prompt, false);
        field.set_size_request(-1, 114);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&field));
        let placeholder = label(
            "希望怎么改？留空则默认润色。",
            &["dim-label", "prompt-placeholder"],
            true,
        );
        placeholder.set_halign(Align::Start);
        placeholder.set_valign(Align::Start);
        placeholder.set_can_target(false);
        overlay.add_overlay(&placeholder);
        prompt
            .buffer()
            .connect_changed(move |b| placeholder.set_visible(b.char_count() == 0));
        let frame = gtk::Frame::new(None);
        frame.set_child(Some(&overlay));
        prompting.append(&frame);
        let archive = flat("存为模板…");
        archive.set_action_name(Some("win.template"));
        archive.set_halign(Align::End);
        prompting.append(&archive);
        controls.append(&prompting);
        let buttons = buttonbox();
        let (manual, suggest) = if model.configured() {
            (gtk::Button::with_label("手动改"), primary("生成建议"))
        } else {
            (primary("手动改"), gtk::Button::with_label("生成建议"))
        };
        manual.set_hexpand(!model.configured());
        suggest.set_hexpand(model.configured());
        if !model.configured() {
            suggest.set_tooltip_text(Some("设置 WRITER_BASE_URL 和 WRITER_MODEL 后重启"));
        }
        manual.set_action_name(Some("win.manual"));
        suggest.set_action_name(Some("win.suggest"));
        buttons.append(&manual);
        buttons.append(&suggest);
        controls.append(&buttons);
        let status = label("", &["caption", "dim-label"], true);
        controls.append(&status);
        sidebar.add_named(&scroll(&controls, false), Some("form"));

        let review = gtk::Box::new(V, 12);
        margins(&review, 23, 16, 16);
        review.append(&label("审阅改动", &["title-2"], false));
        let pill = label("尚未写入原稿", &["review-pill"], false);
        pill.set_halign(Align::Start);
        review.append(&pill);
        let review_scope = label("", &["dim-label", "caption"], true);
        review.append(&review_scope);
        let diff = gtk::Box::new(V, 12);
        let old = legend("原文", &diff);
        let new = legend("建议", &diff);
        review.append(&scroll(&diff, false));
        let adjust = flat("调整建议…");
        adjust.set_action_name(Some("win.manual"));
        review.append(&adjust);
        let row = buttonbox();
        let reject = gtk::Button::with_label("拒绝");
        reject.set_action_name(Some("win.reject"));
        row.append(&reject);
        let accept = primary("接受并写回");
        accept.set_hexpand(true);
        accept.set_action_name(Some("win.accept"));
        row.append(&accept);
        review.append(&row);
        sidebar.add_named(&review, Some("review"));

        let ui = Rc::new(Self {
            window,
            toast,
            project_split,
            inspector,
            inspector_button,
            tabs,
            content,
            project_title,
            project_detail,
            files,
            doc_title,
            doc_format,
            reader_info,
            reader,
            sidebar,
            selection_title,
            selection_body,
            isolated,
            template,
            skill,
            prompt,
            suggest,
            manual,
            status,
            old,
            new,
            review_scope,
            layout,
            layout_help,
            layout_empty,
            source,
            preview,
            source_save,
            source_reset,
            external,
            open_pdf,
            model,
            store,
            theme: RefCell::new(None),
            style_css: css,
            theme_css,
            state: RefCell::new(State::default()),
            reloading: false.into(),
            pending_signal: false.into(),
            active_block: None.into(),
            request: 0.into(),
            busy: false.into(),
            dirty: false.into(),
        });
        ui.bind(app);
        ui.set_theme(ui.store.current());
        ui.reload_source();
        ui.update_selection();
        ui
    }

    fn register(
        self: &Rc<Self>,
        app: &adw::Application,
        name: &str,
        accels: &[&str],
        call: fn(&Rc<Self>),
    ) {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(self);
        action.connect_activate(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                call(&ui);
            }
        });
        self.window.add_action(&action);
        if !accels.is_empty() {
            app.set_accels_for_action(&format!("win.{name}"), accels);
        }
    }

    fn bind(self: &Rc<Self>, app: &adw::Application) {
        self.register(app, "folder", &["<Primary><Shift>o"], |ui| {
            ui.choose(Picker::Folder)
        });
        self.register(app, "open", &["<Primary>o"], |ui| {
            ui.choose(Picker::Manuscript)
        });
        self.register(app, "skill", &[], |ui| ui.choose(Picker::Skill));
        self.register(app, "reload", &["<Primary>r"], Self::reload);
        self.register(app, "suggest", &["<Primary>Return"], Self::generate);
        self.register(app, "template", &[], Self::save_template);
        self.register(app, "manual", &[], Self::edit_selection);
        self.register(app, "memory", &["<Primary>m"], Self::edit_memory);
        self.register(app, "appearance", &["<Primary><Shift>t"], Self::palettes);
        self.register(app, "accept", &[], |ui| ui.apply());
        self.register(app, "reject", &[], |ui| ui.reject());
        self.register(app, "source-save", &["<Primary>s"], |ui| ui.save_source());
        self.register(app, "source-reset", &[], |ui| ui.reload_source());
        self.register(app, "external", &[], |ui| ui.open_external(false));
        self.register(app, "pdf", &[], |ui| ui.open_external(true));
        self.source_save.set_action_name(Some("win.source-save"));
        self.source_reset.set_action_name(Some("win.source-reset"));
        self.external.set_action_name(Some("win.external"));
        self.open_pdf.set_action_name(Some("win.pdf"));
        let weak = Rc::downgrade(self);
        // Opening the compact sidebar can focus or select a row; only an
        // activation (click or Enter) should load the file and dismiss it.
        self.files.connect_row_activated(move |_, row| {
            if let Some(ui) = weak.upgrade() {
                let path = ui.state.borrow().files.get(row.index() as usize).cloned();
                if let Some(path) = path {
                    ui.load_document(&path);
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.reader.buffer().connect_mark_set(move |_, _, mark| {
            if !mark
                .name()
                .is_some_and(|s| matches!(s.as_str(), "insert" | "selection_bound"))
            {
                return;
            }
            if let Some(ui) = weak.upgrade()
                && !ui.reloading.get()
                && !ui.pending_signal.replace(true)
            {
                let weak = Rc::downgrade(&ui);
                glib::idle_add_local_once(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.pending_signal.set(false);
                        ui.update_selection();
                    }
                });
            }
        });
        let weak = Rc::downgrade(self);
        self.source.buffer().connect_changed(move |buf| {
            if let Some(ui) = weak.upgrade()
                && !ui.reloading.get()
            {
                let value = text(buf);
                let dirty = ui
                    .state
                    .borrow()
                    .doc
                    .as_ref()
                    .and_then(|doc| doc.source())
                    .is_some_and(|s| s != value);
                ui.dirty.set(dirty);
                ui.preview.source_changed();
                ui.layout_controls();
            }
        });
        let weak = Rc::downgrade(self);
        self.tabs.connect_visible_child_name_notify(move |tabs| {
            if let Some(ui) = weak.upgrade() {
                let reading = tabs.visible_child_name().is_some_and(|s| s == "content");
                ui.inspector_button.set_visible(reading);
            }
        });
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            if weak.upgrade().is_none_or(|ui| ui.can_leave()) {
                glib::Propagation::Proceed
            } else {
                glib::Propagation::Stop
            }
        });
        let bp =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 1080sp").unwrap());
        bp.add_setter(&self.project_split, "collapsed", Some(&true.to_value()));
        bp.add_setter(&self.inspector, "collapsed", Some(&true.to_value()));
        let weak = Rc::downgrade(self);
        bp.connect_apply(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.inspector.set_show_sidebar(false);
                ui.project_split.set_show_sidebar(false);
            }
        });
        self.window.add_breakpoint(bp);
    }

    fn notice(&self, value: &str) {
        let toast = adw::Toast::new(value);
        toast.set_use_markup(false);
        self.toast.add_toast(toast);
    }
    fn result(&self, result: Result<()>) {
        if let Err(e) = result {
            message(&self.window, &e);
        }
    }
    fn can_leave(&self) -> bool {
        if self.dirty.get() {
            self.notice("排版页有未保存的草稿。请先保存或还原。");
            false
        } else {
            true
        }
    }
    fn reload(self: &Rc<Self>) {
        let path = {
            let state = self.state.borrow();
            state
                .doc
                .as_ref()
                .map(|d| d.path.clone())
                .or_else(|| state.project.as_ref().map(|p| p.root.clone()))
        };
        if let Some(path) = path
            && self.can_leave()
        {
            self.result(self.open_location(&path));
        }
    }

    fn open_location(&self, path: &Path) -> Result<()> {
        if !self.can_leave() {
            return Ok(());
        }
        let (project, selected) = Project::open(path)?;
        let mut files = project.documents();
        if let Some(path) = selected.as_ref().filter(|p| !files.contains(*p)) {
            files.insert(0, path.clone());
        }
        let doc = selected
            .as_ref()
            .or_else(|| files.first())
            .map(|path| Document::load(path))
            .transpose()?;
        let same_project = self
            .state
            .borrow()
            .project
            .as_ref()
            .is_some_and(|p| p.root == project.root);
        let (template, skill) = if same_project {
            self.bank_selection()
        } else {
            (String::new(), String::new())
        };
        self.load_banks(&project, &template, &skill)?;
        {
            let mut state = self.state.borrow_mut();
            state.project = Some(project);
            state.files = files;
        }
        if !same_project {
            self.isolated.set_active(true);
            self.prompt.buffer().set_text("");
        }
        self.draw_files();
        self.set_document(doc, 0);
        self.tabs.set_visible_child_name("content");
        self.sync_selection();
        Ok(())
    }

    fn load_document(&self, path: &Path) {
        if self.can_leave() {
            match Document::load(path) {
                Ok(doc) => {
                    self.set_document(Some(doc), 0);
                    if self.project_split.is_collapsed() {
                        self.project_split.set_show_sidebar(false);
                    }
                }
                Err(e) => message(&self.window, &e),
            }
        }
        self.sync_selection();
    }

    fn draw_files(&self) {
        self.files.remove_all();
        let state = self.state.borrow();
        if let Some(project) = &state.project {
            self.project_title.set_label(&filename(&project.root));
            self.project_title.set_tooltip_text(project.root.to_str());
            self.project_detail
                .set_label(&format!("{} 份文稿", state.files.len()));
            for path in &state.files {
                let title = gtk::Box::new(V, 2);
                title.set_hexpand(true);
                let format = Format::of(path).unwrap();
                let line = label(&filename(path), &[], false);
                fit_label(&line);
                title.append(&line);
                let metadata = path
                    .parent()
                    .and_then(|p| p.strip_prefix(&project.root).ok())
                    .filter(|p| !p.as_os_str().is_empty())
                    .map_or_else(
                        || format.label().to_owned(),
                        |p| p.to_string_lossy().into_owned(),
                    );
                let line = label(&metadata, &["caption", "dim-label"], false);
                fit_label(&line);
                title.append(&line);
                let row = gtk::Box::new(H, 9);
                margins(&row, 6, 5, 6);
                let icon = match format {
                    Format::Markdown => "text-x-generic-symbolic",
                    Format::Latex => "text-x-script-symbolic",
                    Format::Docx => "x-office-document-symbolic",
                };
                row.append(&gtk::Image::from_icon_name(icon));
                row.append(&title);
                let item = gtk::ListBoxRow::builder()
                    .tooltip_text(path.to_string_lossy())
                    .child(&row)
                    .build();
                self.files.append(&item);
            }
        }
    }

    fn sync_selection(&self) {
        let state = self.state.borrow();
        let row = state
            .doc
            .as_ref()
            .and_then(|d| state.files.iter().position(|p| p == &d.path))
            .and_then(|i| self.files.row_at_index(i as i32));
        self.files.select_row(row.as_ref());
    }

    fn set_document(&self, doc: Option<Arc<Document>>, selected: usize) {
        self.request.set(self.request.get().wrapping_add(1));
        self.busy.set(false);
        self.status.set_label("");
        self.sidebar.set_visible_child_name("form");
        self.reloading.set(true);
        self.active_block.set(None);
        self.content
            .set_visible_child_name(if doc.is_some() { "paper" } else { "empty" });
        let buf = self.reader.buffer();
        buf.set_text("");
        let mut spans = Vec::new();
        if let Some(doc) = &doc {
            self.doc_title
                .set_label(&doc.path.file_stem().unwrap_or_default().to_string_lossy());
            self.doc_title.set_tooltip_text(doc.path.to_str());
            self.doc_format
                .set_label(&format!("{}  /  正文", doc.format.label().to_uppercase()));
            let mut cursor = buf.end_iter();
            for b in &doc.blocks {
                if !spans.is_empty() {
                    buf.insert(&mut cursor, "\n\n");
                }
                let from = cursor.offset();
                if !b.marker.is_empty() {
                    buf.insert_with_tags_by_name(
                        &mut cursor,
                        &format!("{}  ", b.marker),
                        &["marker"],
                    );
                }
                let start = cursor.offset();
                let heading = if let Kind::Heading(level) = b.kind {
                    Some(format!("h{}", level.min(6)))
                } else {
                    None
                };
                for p in &b.pieces {
                    let mut tags = Vec::new();
                    if let Some(tag) = heading.as_deref() {
                        tags.push(tag);
                    }
                    if b.kind == Kind::Opaque {
                        tags.push("opaque");
                    } else if p.origin.is_none() {
                        tags.push("protected");
                    }
                    if p.face != Face::Normal {
                        tags.push(match p.face {
                            Face::Bold => "bold",
                            Face::Italic => "italic",
                            Face::Mono => "mono",
                            Face::Normal => unreachable!(),
                        });
                    }
                    buf.insert_with_tags_by_name(&mut cursor, &p.text, &tags);
                }
                spans.push((from, start, cursor.offset()));
            }
            if spans.is_empty() {
                buf.set_text("没有可显示的正文，请在排版页查看原稿。");
            } else {
                let mut iter = buf.iter_at_offset(spans[selected.min(spans.len() - 1)].1);
                buf.place_cursor(&iter);
                self.reader.scroll_to_iter(&mut iter, 0.12, false, 0.0, 0.0);
            }
        }
        {
            let mut state = self.state.borrow_mut();
            state.doc = doc;
            state.spans = spans;
            state.proposal = None;
            state.selected = None;
        }
        self.reloading.set(false);
        self.reload_source();
        self.update_selection();
    }

    fn update_selection(&self) {
        let buf = self.reader.buffer();
        let range = buf.selection_bounds();
        let whole = range.is_none();
        let (left, right) = range
            .map(|(a, b)| (a.offset(), b.offset()))
            .unwrap_or_else(|| {
                let pos = buf.cursor_position();
                (pos, pos)
            });
        let mut state = self.state.borrow_mut();
        let mut active = None;
        let choice = if let Some(doc) = &state.doc
            && let Some((i, (_, start, end))) = state
                .spans
                .iter()
                .enumerate()
                .find(|(_, (from, _, end))| (*from..=*end).contains(&left))
        {
            if whole {
                doc.select(i, None)
            } else if right > *end {
                Err(anyhow::anyhow!("请在同一个段落内拖选文字。"))
            } else {
                let value = &doc.blocks[i].text;
                doc.select(
                    i,
                    Some(
                        char_offset(value, left.saturating_sub(*start).max(0) as usize)
                            ..char_offset(value, (right - start).max(0) as usize),
                    ),
                )
            }
        } else {
            Err(anyhow::anyhow!("点击任意可编辑的段落，或者拖选文字。"))
        };
        match choice {
            Ok(selection) => {
                let description = if whole {
                    "当前段落"
                } else {
                    "所选文字"
                };
                self.selection_title.set_label(description);
                self.selection_body
                    .set_label(&preview(selection.text(), 245));
                self.reader_info.set_label(&format!(
                    "段落 {} / {}    ·    {description} · {} 字符",
                    selection.block + 1,
                    state.spans.len(),
                    selection.text().chars().count()
                ));
                if whole {
                    active = Some(selection.block);
                }
                state.selected = Some(selection);
            }
            Err(err) => {
                self.selection_title.set_label("选区");
                self.selection_body.set_label(&err.to_string());
                self.reader_info.set_label("未选中正文");
                state.selected = None;
            }
        }
        if active != self.active_block.get() {
            if let Some(i) = self.active_block.get()
                && let Some((from, _, end)) = state.spans.get(i)
            {
                buf.remove_tag_by_name(
                    "active-block",
                    &buf.iter_at_offset(*from),
                    &buf.iter_at_offset(*end),
                );
            }
            if let Some(i) = active {
                let (from, _, end) = state.spans[i];
                buf.apply_tag_by_name(
                    "active-block",
                    &buf.iter_at_offset(from),
                    &buf.iter_at_offset(end),
                );
            }
            self.active_block.set(active);
        }
        drop(state);
        self.controls();
    }

    fn controls(&self) {
        let enabled = !self.busy.get() && self.state.borrow().selected.is_some();
        self.manual.set_sensitive(enabled);
        self.suggest
            .set_sensitive(enabled && self.model.configured());
        self.suggest.set_label(if self.busy.get() {
            "生成中…"
        } else {
            "生成建议"
        });
    }

    fn reload_source(&self) {
        self.reloading.set(true);
        let (doc, root) = {
            let state = self.state.borrow();
            (
                state.doc.clone(),
                state.project.as_ref().map(|project| project.root.clone()),
            )
        };
        let source = self.source.buffer();
        let persisted = doc.as_ref().and_then(|d| d.source()).unwrap_or("");
        let replaced = text(&source) != persisted;
        if replaced {
            source.set_text(persisted);
        }
        self.preview.set_document(doc, root, replaced);
        self.dirty.set(false);
        self.reloading.set(false);
        self.layout_controls();
    }
    fn layout_controls(&self) {
        let doc = self.state.borrow().doc.clone();
        let editable = doc.as_ref().is_some_and(|d| d.source().is_some());
        self.layout
            .set_visible_child_name(if editable { "source" } else { "external" });
        self.layout_empty.set_title(if doc.is_some() {
            "DOCX 排版交给原编辑器"
        } else {
            "还没有文稿"
        });
        self.layout_empty.set_description(Some(if doc.is_some() {
            "在外部处理分页和样式，改完后回到这里重新载入。"
        } else {
            "打开文稿后再查看排版。"
        }));
        self.source_reset.set_visible(editable);
        self.source_save.set_visible(editable);
        self.source_reset.set_sensitive(self.dirty.get());
        self.source_save.set_sensitive(self.dirty.get());
        self.external.set_sensitive(doc.is_some());
        self.open_pdf.set_visible(
            doc.as_ref().is_some_and(|d| {
                d.format == Format::Latex && d.path.with_extension("pdf").is_file()
            }),
        );
        self.layout_help.set_label(&if let Some(doc) = &doc {
            format!(
                "{}  ·  {}",
                filename(&doc.path),
                if self.dirty.get() {
                    "有未保存的排版草稿"
                } else if editable {
                    "这里编辑源结构，不调用模型"
                } else {
                    "这里不还原分页和样式"
                }
            )
        } else {
            "打开项目或文稿后查看排版。".to_owned()
        });
    }
    fn save_source(&self) {
        if !self.dirty.get()
            || !self
                .tabs
                .visible_child_name()
                .is_some_and(|s| s == "layout")
        {
            return;
        }
        let document = self.state.borrow().doc.clone();
        let project = self.state.borrow().project.clone();
        if let (Some(doc), Some(project)) = (document, project) {
            match project.save_source(&doc, &text(&self.source.buffer())) {
                Ok(updated) => {
                    self.set_document(Some(updated), 0);
                    self.notice("排版已保存 · 原稿已备份");
                }
                Err(err) => message(&self.window, &err),
            }
        }
    }
    fn open_external(&self, pdf: bool) {
        if let Some(doc) = self.state.borrow().doc.clone() {
            self.result(doc.open_external(pdf));
        }
    }

    fn bank_selection(&self) -> (String, String) {
        let s = self.state.borrow();
        let value = |names: &[String], idx: u32| {
            idx.checked_sub(1)
                .and_then(|i| names.get(i as usize))
                .cloned()
                .unwrap_or_default()
        };
        (
            value(&s.templates, self.template.selected()),
            value(&s.skills, self.skill.selected()),
        )
    }
    fn load_banks(&self, project: &Project, template: &str, skill: &str) -> Result<()> {
        let templates: Vec<_> = project.templates()?.into_keys().collect();
        let skills = project.skills();
        for (row, names, selected) in [
            (&self.template, &templates, template),
            (&self.skill, &skills, skill),
        ] {
            let labels = std::iter::once("不使用")
                .chain(names.iter().map(String::as_str))
                .collect::<Vec<_>>();
            row.set_model(Some(&gtk::StringList::new(&labels)));
            row.set_selected(
                names
                    .iter()
                    .position(|s| s == selected)
                    .map_or(0, |i| i as u32 + 1),
            );
        }
        let mut state = self.state.borrow_mut();
        state.templates = templates;
        state.skills = skills;
        Ok(())
    }

    fn edit_memory(self: &Rc<Self>) {
        let Some(project) = self.state.borrow().project.clone() else {
            self.notice("请先打开项目。");
            return;
        };
        let memory = match project.memory() {
            Ok(m) => m,
            Err(e) => {
                message(&self.window, &e);
                return;
            }
        };
        let weak = Rc::downgrade(self);
        editor(
            &self.window,
            "项目记忆",
            "记录术语、文风和背景。独立润色不会发送这里的内容。",
            &memory,
            "保存",
            false,
            move |text| {
                project.save_memory(text)?;
                if let Some(ui) = weak.upgrade() {
                    ui.notice("项目记忆已保存");
                }
                Ok(())
            },
        );
    }
    fn save_template(self: &Rc<Self>) {
        let Some(project) = self.state.borrow().project.clone() else {
            self.notice("请先打开项目。");
            return;
        };
        let prompt = text(&self.prompt.buffer());
        let weak = Rc::downgrade(self);
        editor(
            &self.window,
            "存为提示词模板",
            "模板保存在当前项目，改稿时可以重新选用。",
            "",
            "存档",
            true,
            move |label| {
                project.save_template(
                    label,
                    if prompt.trim().is_empty() {
                        DEFAULT_PROMPT
                    } else {
                        &prompt
                    },
                )?;
                if let Some(ui) = weak.upgrade() {
                    let (_, selected_skill) = ui.bank_selection();
                    ui.load_banks(&project, label.trim(), &selected_skill)?;
                    ui.prompt.buffer().set_text("");
                    ui.notice("提示词模板已存档");
                }
                Ok(())
            },
        );
    }

    fn edit_selection(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let selection = {
            let state = self.state.borrow();
            state
                .proposal
                .as_ref()
                .map(|p| (p.selection.clone(), p.encoded.clone()))
                .or_else(|| state.selected.as_ref().map(|s| (s.clone(), s.encoded())))
        };
        let Some((sel, initial)) = selection else {
            return;
        };
        let details = sel
            .anchors
            .iter()
            .enumerate()
            .map(|(i, a)| {
                format!(
                    "{} {}",
                    anchor(i),
                    if a.text.is_empty() { a.kind } else { &a.text }
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let hint = format!(
            "只修改本次选区，保留 ⟦数字⟧ 标记。{}",
            if details.is_empty() {
                String::new()
            } else {
                format!("\n{}", preview(&details, 240))
            }
        );
        let weak = Rc::downgrade(self);
        editor(
            &self.window,
            "手动修改",
            &hint,
            &initial,
            "预览改动",
            false,
            move |text| {
                let proposed = sel.propose(text)?;
                if let Some(ui) = weak.upgrade() {
                    ui.review(proposed)?;
                }
                Ok(())
            },
        );
    }
    fn generate(self: &Rc<Self>) {
        if self.busy.get()
            || !self
                .tabs
                .visible_child_name()
                .is_some_and(|s| s == "content")
        {
            return;
        }
        if !self.model.configured() {
            self.notice("设置 WRITER_BASE_URL 和 WRITER_MODEL，或者点「手动改」。");
            return;
        }
        self.update_selection();
        let (target, project) = {
            let state = self.state.borrow();
            if state.proposal.is_some() {
                return;
            }
            (state.selected.clone(), state.project.clone())
        };
        let (Some(target), Some(project)) = (target, project) else {
            return;
        };
        let (template, skill) = self.bank_selection();
        let ctx = RevisionContext {
            isolated: self.isolated.is_active(),
            template,
            skill,
        };
        let prompt = text(&self.prompt.buffer());
        let model = self.model.clone();
        self.inspector.set_show_sidebar(true);
        self.busy.set(true);
        self.controls();
        self.status.set_label(&format!(
            "正在请求 {} · {}",
            model.host(),
            if ctx.isolated {
                "仅选区"
            } else {
                "含项目语境"
            }
        ));
        let id = self.request.get().wrapping_add(1);
        self.request.set(id);
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(model.revise(&target, &prompt, &project, &ctx));
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(80), move || {
            let Some(ui) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if ui.request.get() != id {
                return glib::ControlFlow::Break;
            }
            let pending = match receiver.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("模型请求意外结束。")),
            };
            ui.busy.set(false);
            ui.status.set_label("");
            ui.controls();
            ui.result(pending.and_then(|p| ui.review(p)));
            glib::ControlFlow::Break
        });
    }
    fn review(&self, prop: Proposal) -> Result<()> {
        let mut state = self.state.borrow_mut();
        ensure!(
            state
                .doc
                .as_ref()
                .is_some_and(|d| Arc::ptr_eq(d, &prop.selection.document)),
            "文稿已切换，建议没有应用。"
        );
        state.proposal = Some(prop);
        drop(state);
        self.paint_diff();
        self.sidebar.set_visible_child_name("review");
        if self
            .tabs
            .visible_child_name()
            .is_some_and(|s| s == "content")
        {
            self.inspector.set_show_sidebar(true);
        }
        Ok(())
    }
    fn paint_diff(&self) {
        let state = self.state.borrow();
        let Some(prop) = state.proposal.as_ref() else {
            return;
        };
        self.review_scope.set_label(&format!(
            "段落 {} · 只作用于生成时的选区",
            prop.selection.block + 1
        ));
        let (old, new) = changed(prop.before(), &prop.after);
        let system = crate::palette::system_sample(adw::StyleManager::default().is_dark());
        let palette = self.theme.borrow();
        let active = palette.as_ref().unwrap_or(&system);
        for (parts, label, color, strike) in [
            (old, &self.old, active.before, true),
            (new, &self.new, active.after, false),
        ] {
            let mut markup = String::new();
            for (segment, differs) in parts {
                let escaped = glib::markup_escape_text(&segment);
                if differs {
                    markup.push_str(&format!(
                        "<span background=\"{color}\" strikethrough=\"{strike}\">{escaped}</span>"
                    ));
                } else {
                    markup.push_str(&escaped);
                }
            }
            label.set_markup(if markup.is_empty() {
                "<i>（空）</i>"
            } else {
                &markup
            });
        }
    }
    fn reject(&self) {
        self.state.borrow_mut().proposal = None;
        self.sidebar.set_visible_child_name("form");
        self.notice("已拒绝 · 原稿未变");
    }
    fn apply(&self) {
        if !self.can_leave() {
            return;
        }
        let update = {
            let state = self.state.borrow();
            let (Some(prop), Some(project)) = (&state.proposal, &state.project) else {
                return;
            };
            project.apply(prop).map(|doc| (doc, prop.selection.block))
        };
        match update {
            Ok((doc, block)) => {
                self.set_document(Some(doc), block);
                self.notice("改动已写回 · 原稿已备份");
            }
            Err(err) => message(&self.window, &err),
        }
    }

    fn choose(self: &Rc<Self>, which: Picker) {
        if !matches!(which, Picker::Skill) && !self.can_leave() {
            return;
        }
        let project = self.state.borrow().project.clone();
        if matches!(which, Picker::Skill) && project.is_none() {
            self.notice("请先打开项目。");
            return;
        }
        let title = match which {
            Picker::Folder => "打开项目目录",
            Picker::Manuscript => "打开文稿",
            Picker::Skill => "导入 SKILL.md",
        };
        let chooser = gtk::FileDialog::builder().title(title).build();
        if let Some(project) = &project {
            chooser.set_initial_folder(Some(&gio::File::for_path(&project.root)));
        }
        if !matches!(which, Picker::Folder) {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some(title));
            if matches!(which, Picker::Manuscript) {
                for s in ["md", "markdown", "tex", "docx"] {
                    filter.add_suffix(s);
                }
            } else {
                filter.add_pattern("SKILL.md");
            }
            let store = gio::ListStore::new::<gtk::FileFilter>();
            store.append(&filter);
            chooser.set_filters(Some(&store));
        }
        let weak = Rc::downgrade(self);
        let finished = move |file: Result<gio::File, glib::Error>| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            match file {
                Ok(file) => ui.result((|| {
                    let path = file.path().context("请选择本地文件。")?;
                    if matches!(which, Picker::Skill) {
                        let project = project.as_ref().unwrap();
                        let label = project.import_skill(&path)?;
                        let (template, _) = ui.bank_selection();
                        ui.load_banks(project, &template, &label)?;
                        ui.notice(&format!("已导入技能：{label}"));
                        Ok(())
                    } else {
                        ui.open_location(&path)
                    }
                })()),
                Err(err)
                    if err.matches(gtk::DialogError::Dismissed)
                        || err.matches(gtk::DialogError::Cancelled) => {}
                Err(err) => message(&ui.window, &err.into()),
            }
        };
        if matches!(which, Picker::Folder) {
            chooser.select_folder(Some(&self.window), gio::Cancellable::NONE, finished);
        } else {
            chooser.open(Some(&self.window), gio::Cancellable::NONE, finished);
        }
    }
}

#[derive(Clone, Copy)]
enum Picker {
    Folder,
    Manuscript,
    Skill,
}

pub fn run(path: Option<PathBuf>) -> Result<()> {
    adw::init().context("没有可用的图形环境。可用 --tui 启动终端版。")?;
    let store = Store::user()?;
    let app = adw::Application::builder()
        .application_id("io.github.WriterCopilot")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let live: Rc<RefCell<Option<Rc<Ui>>>> = Rc::new(RefCell::new(None));
    let active = Rc::clone(&live);
    app.connect_activate(move |app| {
        if let Some(ui) = active.borrow().as_ref() {
            ui.window.present();
            return;
        }
        let ui = Ui::build(app, store.clone());
        ui.window.present();
        if let Some(path) = &path {
            ui.result(ui.open_location(path));
        }
        *active.borrow_mut() = Some(ui);
    });
    app.connect_shutdown(move |_| {
        live.borrow_mut().take();
    });
    app.run_with_args::<&str>(&[]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

    fn settle(ms: u64) {
        let start = Instant::now();
        let context = glib::MainContext::default();
        while start.elapsed() < Duration::from_millis(ms) {
            while context.pending() {
                context.iteration(false);
            }
            thread::sleep(Duration::from_millis(8));
        }
    }

    fn descendant<T>(root: &gtk::Widget, test: &impl Fn(&gtk::Widget) -> Option<T>) -> Option<T> {
        if let Some(found) = test(root) {
            return Some(found);
        }
        let mut next = root.first_child();
        while let Some(child) = next {
            if let Some(found) = descendant(&child, test) {
                return Some(found);
            }
            next = child.next_sibling();
        }
        None
    }

    fn toggle_at(root: &gtk::Widget, tooltip: &str) -> Option<gtk::ToggleButton> {
        descendant(root, &|widget| {
            (widget.tooltip_text().as_deref() == Some(tooltip))
                .then(|| widget.clone().downcast().ok())
                .flatten()
        })
    }

    fn button_at(root: &gtk::Widget, title: &str) -> gtk::Button {
        descendant(root, &|widget| {
            let button = widget.clone().downcast::<gtk::Button>().ok()?;
            (button.label().as_deref() == Some(title)
                || button.tooltip_text().as_deref() == Some(title))
            .then_some(button)
        })
        .unwrap_or_else(|| panic!("missing button {title}"))
    }

    fn switch_workspace(ui: &Ui, label: &str) {
        let switcher = descendant(ui.window.upcast_ref(), &|w| {
            w.clone().downcast::<adw::ViewSwitcher>().ok()
        })
        .unwrap();
        let button = descendant(switcher.upcast_ref(), &|w| {
            if w.downcast_ref::<gtk::Label>()?.label() != label {
                return None;
            }
            w.ancestor(gtk::Button::static_type())?
                .downcast::<gtk::Button>()
                .ok()
        })
        .unwrap();
        button.emit_clicked();
        let reading = label == "内容";
        assert_eq!(
            ui.tabs.visible_child_name().as_deref(),
            Some(if reading { "content" } else { "layout" })
        );
        if ui.tabs.find_property("enable-transitions").is_some() {
            assert!(!ui.tabs.property::<bool>("enable-transitions"));
        }
        // Some libadwaita versions unmap the outgoing page on the next frame,
        // even when the visual transition is disabled.
        wait_for(2000, || {
            ui.layout.is_mapped() != reading && ui.inspector.is_mapped() == reading
        });
        assert_eq!(ui.inspector_button.is_visible(), label == "内容");
    }

    #[track_caller]
    fn wait_for(ms: u64, predicate: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_millis(ms);
        while !predicate() {
            assert!(
                Instant::now() < deadline,
                "GTK condition did not become true"
            );
            settle(20);
        }
    }

    fn screenshot(ui: &Ui, paint: &gtk::WidgetPaintable, name: &str) {
        let Some(dir) = std::env::var_os("WRITERCOPILOT_SMOKE_SCREENSHOTS") else {
            return;
        };
        for _ in 0..10 {
            settle(120);
            let snap = gtk::Snapshot::new();
            paint.snapshot(
                &snap,
                f64::from(ui.window.width()),
                f64::from(ui.window.height()),
            );
            if let Some(node) = snap.to_node() {
                let texture = ui.window.renderer().unwrap().render_texture(&node, None);
                texture.save_to_png(PathBuf::from(dir).join(name)).unwrap();
                return;
            }
        }
        panic!("GTK window was not painted");
    }

    fn smoke_workspace(suite: &str) -> (adw::Application, tempfile::TempDir, PathBuf, Store) {
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id(format!("io.github.WriterCopilot.Smoke.{suite}"))
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            dir: temp.path().join("settings"),
        };
        let demos = temp.path().join("文稿示例");
        fs::create_dir(&demos).unwrap();
        for name in ["改稿示例.md", "paper.tex", "revision-sample.docx"] {
            fs::copy(Path::new("examples").join(name), demos.join(name)).unwrap();
        }
        (app, temp, demos, store)
    }

    #[test]
    #[ignore = "requires a graphical login; run with --ignored --test-threads=1"]
    fn gtk_revision_and_live_palette() {
        gtk::test_synced(smoke_revision_and_palette);
    }

    fn smoke_revision_and_palette() {
        let (app, _temp, demos, store) = smoke_workspace("Revision");
        store.choose("paper").unwrap();
        let path = demos.join("改稿示例.md").canonicalize().unwrap();
        let doc = fs::read_to_string(&path).unwrap();
        let ui = Ui::build(&app, store.clone());
        ui.window.present();
        ui.open_location(&path).unwrap();
        let paint = gtk::WidgetPaintable::new(Some(&ui.window));
        settle(750);
        let source = "它也可以只是把一句绕远的话说直，把一个含混的术语说准。";
        let revised = "也可以只是理顺一句话，或者把一个含混的术语说准确。";
        let start = {
            let state = ui.state.borrow();
            let text = &state.doc.as_ref().unwrap().blocks[1].text;
            state.spans[1].1 + text[..text.find(source).unwrap()].chars().count() as i32
        };
        let buffer = ui.reader.buffer();
        buffer.select_range(
            &buffer.iter_at_offset(start + source.chars().count() as i32),
            &buffer.iter_at_offset(start),
        );
        ui.update_selection();
        let sel = ui.state.borrow().selected.clone().unwrap();
        assert_eq!(sel.text(), source);
        ui.review(sel.propose(revised).unwrap()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), doc);
        screenshot(&ui, &paint, "desktop-preview.png");

        // Mimic a higher-priority GTK user stylesheet such as Rewaita. The
        // scoped palette should win only over inherited defaults, and system
        // mode should pick them up again without reloading the app.
        let display = gtk::prelude::WidgetExt::display(&ui.window);
        let system_css = gtk::CssProvider::new();
        system_css
            .load_from_string(":root { --view-fg-color: #147a71; --view-bg-color: #d9ddd2; }");
        gtk::style_context_add_provider_for_display(
            &display,
            &system_css,
            gtk::STYLE_PROVIDER_PRIORITY_USER,
        );
        let reader_ink_is = |hex: &str| ui.reader.color() == gdk::RGBA::parse(hex).unwrap();
        assert!(ui.window.has_css_class("writer-local-palette"));
        wait_for(2000, || reader_ink_is("#312820"));
        ui.palettes();
        settle(310);
        let dialog = ui.window.visible_dialog().unwrap();
        toggle_at(dialog.upcast_ref(), "峡湾 · Fjord")
            .unwrap()
            .set_active(true);
        assert_eq!(store.chosen(), "fjord");
        assert_eq!(ui.theme.borrow().as_ref().unwrap().id, "fjord");
        wait_for(2000, || reader_ink_is("#e6f1f7"));
        toggle_at(dialog.upcast_ref(), "纸本 · Paper")
            .unwrap()
            .set_active(true);
        assert_eq!(store.chosen(), "paper");
        assert!(!ui.theme.borrow().as_ref().unwrap().dark);
        settle(330);
        screenshot(&ui, &paint, "palette-preview.png");
        toggle_at(dialog.upcast_ref(), "跟随系统")
            .unwrap()
            .set_active(true);
        assert_eq!(store.chosen(), crate::palette::SYSTEM);
        assert!(ui.theme.borrow().is_none());
        assert!(!ui.window.has_css_class("writer-local-palette"));
        wait_for(2000, || reader_ink_is("#147a71"));
        gtk::style_context_remove_provider_for_display(&display, &system_css);
        dialog.close();
        ui.reject();
        assert_eq!(fs::read_to_string(&path).unwrap(), doc);
        ui.review(sel.propose(revised).unwrap()).unwrap();
        ui.apply();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            doc.replace(source, revised)
        );
        // Switch using the real header buttons in both directions. Hiding the
        // shared file list must give space back and persist across the pages.
        store.choose("paper").unwrap();
        ui.set_theme(store.current());
        settle(320);
        assert!(!ui.project_split.is_collapsed());
        let files = toggle_at(ui.window.upcast_ref(), "隐藏文稿列表").unwrap();
        assert!(files.is_active());
        let docked_width = ui.tabs.width();
        files.emit_clicked();
        assert!(!ui.project_split.shows_sidebar());
        let dock = ui.project_split.sidebar().unwrap();
        wait_for(2400, || !dock.is_mapped() && ui.tabs.width() > docked_width);
        ui.inspector_button.set_active(false);
        switch_workspace(&ui, "排版");
        assert!(!files.is_active());
        files.emit_clicked();
        assert!(ui.project_split.shows_sidebar() && files.is_active());
        let on_disk = fs::read_to_string(&path).unwrap();
        let draft = format!(
            "{on_disk}\n## 草稿预览\n\n| 项目 | 状态 |\n| --- | --- |\n| 表格 | 待保存 |\n\n预览 **加粗**、`代码`、$x^2$。\n"
        );
        ui.source.buffer().set_text(&draft);
        wait_for(3000, || {
            text(&ui.preview.markdown_buffer()).contains("预览 加粗、代码、x^2。")
        });
        let preview_buf = ui.preview.markdown_buffer();
        let (heading, _) = preview_buf
            .start_iter()
            .forward_search("草稿预览", gtk::TextSearchFlags::TEXT_ONLY, None)
            .unwrap();
        assert!(heading.has_tag(&preview_buf.tag_table().lookup("md-h2").unwrap()));
        assert_eq!(fs::read_to_string(&path).unwrap(), on_disk);
        screenshot(&ui, &paint, "markdown-preview.png");
        switch_workspace(&ui, "内容");
        assert!(!ui.inspector.shows_sidebar());
        ui.save_source();
        ui.load_document(&demos.join("paper.tex"));
        assert!(ui.dirty.get());
        assert_eq!(ui.state.borrow().doc.as_ref().unwrap().path, path);
        assert_eq!(text(&ui.source.buffer()), draft);
        assert_eq!(fs::read_to_string(&path).unwrap(), on_disk);
        switch_workspace(&ui, "排版");
        ui.save_source();
        assert!(!ui.dirty.get());
        assert_eq!(fs::read_to_string(&path).unwrap(), draft);
        ui.load_document(&demos.join("revision-sample.docx"));
        assert_eq!(ui.layout.visible_child_name().as_deref(), Some("external"));
        assert!(!ui.source.is_mapped());
        assert!(!ui.preview.widget.is_mapped());
        ui.window.close();

        // Open a genuinely compact window and exercise both overlay and
        // one-pane modes without changing the source buffer while navigating.
        let compact = Ui::build(&app, store);
        compact.window.set_default_size(720, 620);
        compact.window.present();
        compact.open_location(&path).unwrap();
        wait_for(3000, || {
            compact.project_split.is_collapsed() && compact.inspector.is_collapsed()
        });
        let files = toggle_at(compact.window.upcast_ref(), "显示文稿列表").unwrap();
        assert!(!files.is_active());
        files.emit_clicked();
        assert!(compact.project_split.shows_sidebar());
        settle(300);
        assert!(compact.project_split.shows_sidebar());
        assert_eq!(
            compact.state.borrow().doc.as_ref().unwrap().format,
            Format::Markdown
        );
        files.emit_clicked();
        assert!(!compact.project_split.shows_sidebar());
        switch_workspace(&compact, "排版");
        assert!(compact.source.is_mapped());
        assert!(!compact.preview.widget.is_mapped());
        button_at(compact.layout.upcast_ref(), "预览").emit_clicked();
        wait_for(2000, || compact.preview.widget.is_mapped());
        assert!(!compact.source.is_mapped());
        wait_for(2000, || {
            text(&compact.preview.markdown_buffer()).contains("草稿预览")
        });
        let paint = gtk::WidgetPaintable::new(Some(&compact.window));
        screenshot(&compact, &paint, "compact-preview.png");
        switch_workspace(&compact, "内容");
        switch_workspace(&compact, "排版");
        assert!(compact.preview.widget.is_mapped());
        assert_eq!(text(&compact.source.buffer()), draft);
        files.emit_clicked();
        assert!(compact.project_split.shows_sidebar());
        let tex = compact.files.row_at_index(0).unwrap(); // paper.tex
        compact.files.emit_by_name::<()>("row-activated", &[&tex]);
        assert!(!compact.project_split.shows_sidebar());
        assert_eq!(
            compact.state.borrow().doc.as_ref().unwrap().format,
            Format::Latex
        );
        compact.window.close();
    }

    #[test]
    #[ignore = "requires a graphical login, pdfLaTeX, and Poppler"]
    fn gtk_latex_preview_and_paging() {
        gtk::test_synced(smoke_latex_preview);
    }

    fn smoke_latex_preview() {
        let (app, _temp, demos, store) = smoke_workspace("Latex");
        store.choose("paper").unwrap();
        let path = demos.join("paper.tex");
        let on_disk = fs::read_to_string(&path).unwrap();
        let ui = Ui::build(&app, store);
        ui.window.present();
        ui.open_location(&path).unwrap();
        wait_for(2000, || ui.inspector.is_mapped());
        switch_workspace(&ui, "排版");
        let draft = on_disk.replace(
            "\\end{document}",
            "\\newpage\nLayout draft, second page.\n\\end{document}",
        );
        ui.source.buffer().set_text(&draft);
        let pane = ui.preview.widget.upcast_ref();
        button_at(pane, "编译预览").emit_clicked();
        wait_for(55_000, || ui.preview.pdf_ready());
        assert_eq!(fs::read_to_string(&path).unwrap(), on_disk);
        assert!(!path.with_extension("pdf").exists());
        assert!(ui.dirty.get());
        let paint = gtk::WidgetPaintable::new(Some(&ui.window));
        screenshot(&ui, &paint, "latex-preview.png");
        let has_page_label = |expected| {
            descendant(pane, &|w| {
                w.downcast_ref::<gtk::Label>()
                    .filter(|l| l.label() == expected)
                    .cloned()
            })
            .is_some()
        };
        assert!(has_page_label("1 / 2"));
        let next = button_at(pane, "下一页");
        next.emit_clicked();
        wait_for(15_000, || has_page_label("2 / 2"));
        assert!(!next.is_sensitive());
        toggle_at(pane, "放大页面，可滚动查看")
            .unwrap()
            .set_active(true);
        assert!(toggle_at(pane, "适合整页").unwrap().is_active());
        button_at(pane, "上一页").emit_clicked();
        wait_for(15_000, || has_page_label("1 / 2"));
        ui.source
            .buffer()
            .set_text(&format!("{draft}\n% Further changes"));
        assert!(has_page_label("草稿已改动 · 重新编译可更新 PDF"));
        ui.save_source();
        assert!(ui.preview.pdf_ready());
        ui.window.close();
    }
}
