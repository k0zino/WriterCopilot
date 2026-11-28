//! Layout-only previews. Unsaved source changes never touch the original file.

mod markdown;
mod tex;

use super::widgets::{H, V, buttonbox, icon_button, label, margins, primary, scroll, text};
use crate::document::{Document, Format};
use adw::prelude::*;
use anyhow::{Context, Result};
use gtk::{Align, gdk, gio, glib, pango};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use tex::{Engine, Pdf};

/// The same editor and preview widgets stay alive across the breakpoint so
/// resizing cannot drop an edit, reset a page, or restart a compile.
pub(super) fn workspace(source: &gtk::Box, preview: &gtk::Box) -> adw::BreakpointBin {
    let panes = gtk::Paned::builder()
        .orientation(H)
        .start_child(source)
        .end_child(preview)
        .resize_start_child(true)
        .resize_end_child(true)
        .shrink_start_child(false)
        .shrink_end_child(false)
        .vexpand(true)
        .build();
    panes.set_position(460);
    let narrow = gtk::Box::new(H, 0);
    narrow.add_css_class("linked");
    narrow.set_halign(Align::Center);
    margins(&narrow, 8, 0, 3);
    narrow.set_visible(false);
    let edit = gtk::ToggleButton::builder()
        .label("源码")
        .active(true)
        .build();
    let read = gtk::ToggleButton::builder()
        .label("预览")
        .group(&edit)
        .build();
    narrow.append(&edit);
    narrow.append(&read);
    let body = gtk::Box::new(V, 0);
    body.append(&narrow);
    body.append(&panes);
    let container = adw::BreakpointBin::new();
    // BreakpointBin intentionally doesn't report its child's minimum size.
    container.set_size_request(420, 245);
    container.set_child(Some(&body));
    let sync = Rc::new({
        let source = source.downgrade();
        let preview = preview.downgrade();
        let narrow = narrow.downgrade();
        let edit = edit.downgrade();
        move || {
            if let (Some(source), Some(preview), Some(narrow), Some(edit)) = (
                source.upgrade(),
                preview.upgrade(),
                narrow.upgrade(),
                edit.upgrade(),
            ) {
                let compact = narrow.is_visible();
                source.set_visible(!compact || edit.is_active());
                preview.set_visible(!compact || !edit.is_active());
            }
        }
    });
    let on_toggle = sync.clone();
    edit.connect_toggled(move |_| on_toggle());
    narrow.connect_visible_notify(move |_| sync());
    let compact =
        adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 800sp").unwrap());
    compact.add_setter(&narrow, "visible", Some(&true.to_value()));
    container.add_breakpoint(compact);
    container
}

#[derive(Default)]
struct State {
    doc: Option<Arc<Document>>,
    project: Option<PathBuf>,
    pdf: Option<Page>,
}

#[derive(Clone)]
struct Page {
    pdf: Arc<Pdf>,
    index: u32,
    revision: Option<u64>, // None for a PDF from disk rather than the draft.
}

pub(super) struct Preview {
    pub widget: gtk::Box,
    source: gtk::TextBuffer,
    stack: gtk::Stack,
    md: gtk::TextView,
    picture: gtk::Picture,
    enlarged: gtk::Picture,
    info: gtk::Label,
    warning: gtk::Label,
    controls: gtk::Box,
    pager: gtk::Box,
    page_label: gtk::Label,
    compile: gtk::Button,
    load: gtk::Button,
    previous: gtk::Button,
    next: gtk::Button,
    zoom: gtk::ToggleButton,
    engine: gtk::DropDown,
    state: RefCell<State>,
    busy: Cell<bool>,
    job: Cell<u64>,
    source_revision: Cell<u64>,
    markdown_queued: Cell<bool>,
    markdown_dirty: Cell<bool>,
}

impl Preview {
    pub fn new(source: &gtk::TextBuffer) -> Rc<Self> {
        let widget = gtk::Box::new(V, 0);
        widget.add_css_class("layout-preview");
        let header = gtk::Box::new(H, 8);
        margins(&header, 13, 16, 12);
        let heading = gtk::Box::new(V, 8);
        heading.set_hexpand(true);
        heading.append(&label("预览", &["heading", "eyebrow"], false));
        let info = label("", &["caption", "dim-label"], true);
        heading.append(&info);
        header.append(&heading);
        let controls = buttonbox();
        controls.set_valign(Align::Center);
        let engine = gtk::DropDown::from_strings(&["pdfLaTeX", "XeLaTeX", "LuaLaTeX"]);
        engine.set_tooltip_text(Some("选择本机的 LaTeX 编译引擎"));
        let compile = primary("编译预览");
        compile.set_tooltip_text(Some("只编译可信的文稿，在临时目录中使用当前草稿。"));
        let load = gtk::Button::with_label("载入 PDF…");
        controls.append(&engine);
        controls.append(&compile);
        controls.append(&load);
        header.append(&controls);
        widget.append(&header);
        widget.append(&gtk::Separator::new(H));

        let warning = label("", &["error", "caption"], true);
        warning.set_selectable(true);
        warning.set_lines(4);
        warning.set_ellipsize(pango::EllipsizeMode::End);
        margins(&warning, 8, 16, 4);
        warning.set_visible(false);
        widget.append(&warning);
        let stack = gtk::Stack::builder().vexpand(true).build();
        let md = markdown::view();
        let md_area = adw::ClampScrollable::builder()
            .maximum_size(760)
            .tightening_threshold(580)
            .child(&md)
            .build();
        stack.add_named(&scroll(&md_area, true), Some("markdown"));
        let empty = adw::StatusPage::builder()
            .icon_name("application-pdf-symbolic")
            .title("LaTeX 预览")
            .description("在临时目录编译当前草稿，或载入已有 PDF。仅编译你信任的文稿。")
            .build();
        empty.add_css_class("compact");
        stack.add_named(&scroll(&empty, false), Some("empty"));
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk::ContentFit::Contain)
            .alternative_text("PDF 页面预览")
            .vexpand(true)
            .hexpand(true)
            .build();
        margins(&picture, 10, 16, 10);
        stack.add_named(&picture, Some("pdf"));
        let enlarged = gtk::Picture::builder()
            .can_shrink(false)
            .halign(Align::Center)
            .valign(Align::Start)
            .alternative_text("放大的 PDF 页面")
            .build();
        stack.add_named(&scroll(&enlarged, true), Some("pdf-enlarged"));
        widget.append(&stack);
        let pager = buttonbox();
        margins(&pager, 6, 9, 9);
        pager.set_halign(Align::Center);
        let previous = icon_button("go-previous-symbolic", "上一页");
        let page_label = label("", &["caption"], false);
        let next = icon_button("go-next-symbolic", "下一页");
        let zoom = gtk::ToggleButton::builder()
            .icon_name("zoom-in-symbolic")
            .tooltip_text("放大页面，可滚动查看")
            .build();
        pager.append(&previous);
        pager.append(&page_label);
        pager.append(&next);
        pager.append(&zoom);
        widget.append(&pager);

        let preview = Rc::new(Self {
            widget,
            source: source.clone(),
            stack,
            md,
            picture,
            enlarged,
            info,
            warning,
            controls,
            pager,
            page_label,
            compile,
            load,
            previous,
            next,
            zoom,
            engine,
            state: RefCell::new(State::default()),
            busy: false.into(),
            job: 0.into(),
            source_revision: 0.into(),
            markdown_queued: false.into(),
            markdown_dirty: false.into(),
        });
        for (button, callback) in [
            (&preview.compile, Self::compile_source as fn(&Rc<Self>)),
            (&preview.load, Self::choose_pdf),
            (&preview.previous, |p: &Rc<Self>| p.change_page(false)),
            (&preview.next, |p: &Rc<Self>| p.change_page(true)),
        ] {
            let weak = Rc::downgrade(&preview);
            button.connect_clicked(move |_| {
                if let Some(preview) = weak.upgrade() {
                    callback(&preview);
                }
            });
        }
        let weak = Rc::downgrade(&preview);
        preview.md.connect_map(move |_| {
            if let Some(view) = weak.upgrade() {
                view.queue_markdown();
            }
        });
        let weak = Rc::downgrade(&preview);
        preview.zoom.connect_toggled(move |zoom| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            let enlarged = zoom.is_active();
            zoom.set_icon_name(if enlarged {
                "zoom-fit-best-symbolic"
            } else {
                "zoom-in-symbolic"
            });
            zoom.set_tooltip_text(Some(if enlarged {
                "适合整页"
            } else {
                "放大页面，可滚动查看"
            }));
            if view.state.borrow().pdf.is_some() {
                view.show_pdf();
            }
        });
        preview
    }

    pub fn set_document(
        self: &Rc<Self>,
        doc: Option<Arc<Document>>,
        project: Option<PathBuf>,
        replaced: bool,
    ) {
        let format = doc.as_ref().map(|d| d.format);
        let same_file = {
            let state = self.state.borrow();
            state.project == project
                && state
                    .doc
                    .as_ref()
                    .zip(doc.as_ref())
                    .is_some_and(|(old, new)| old.path == new.path)
        };
        // Saving the draft, or reverting a change, should not close its preview.
        if same_file {
            self.state.borrow_mut().doc = doc;
            if replaced {
                self.source_changed();
            }
            return;
        }
        self.job.set(self.job.get().wrapping_add(1));
        self.source_revision.set(0);
        self.busy.set(false);
        *self.state.borrow_mut() = State {
            doc,
            project,
            pdf: None,
        };
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.enlarged.set_paintable(gdk::Paintable::NONE);
        self.zoom.set_active(false);
        self.warning.set_visible(false);
        self.md.buffer().set_text("");
        self.markdown_dirty.set(format == Some(Format::Markdown));
        self.controls.set_visible(format == Some(Format::Latex));
        self.stack
            .set_visible_child_name(if format == Some(Format::Markdown) {
                "markdown"
            } else {
                "empty"
            });
        self.queue_markdown();
        self.update_controls();
    }

    pub fn source_changed(self: &Rc<Self>) {
        self.source_revision
            .set(self.source_revision.get().wrapping_add(1));
        let format = self.state.borrow().doc.as_ref().map(|d| d.format);
        if format == Some(Format::Markdown) {
            self.markdown_dirty.set(true);
            self.queue_markdown();
        }
        self.update_controls();
    }

    fn queue_markdown(self: &Rc<Self>) {
        if !self.markdown_dirty.get() || !self.md.is_mapped() || self.markdown_queued.replace(true)
        {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(130), move || {
            let Some(view) = weak.upgrade() else {
                return;
            };
            view.markdown_queued.set(false);
            if !view.md.is_mapped() || !view.markdown_dirty.replace(false) {
                return;
            }
            let active = view.state.borrow();
            if let (Some(doc), Some(project)) = (&active.doc, &active.project)
                && doc.format == Format::Markdown
            {
                markdown::render(&view.md, &text(&view.source), &doc.path, project);
            }
        });
    }

    fn update_controls(&self) {
        let state = self.state.borrow();
        let busy = self.busy.get();
        self.compile.set_sensitive(!busy);
        self.load.set_sensitive(!busy);
        self.engine.set_sensitive(!busy);
        self.pager.set_visible(state.pdf.is_some());
        if let Some(page) = &state.pdf {
            self.previous.set_sensitive(!busy && page.index > 1);
            self.next
                .set_sensitive(!busy && page.index < page.pdf.pages);
            self.page_label
                .set_label(&format!("{} / {}", page.index, page.pdf.pages));
        }
        if busy {
            return;
        }
        let doc_format = state.doc.as_ref().map(|d| d.format);
        let status = if doc_format == Some(Format::Markdown) {
            "随源码更新 · 公式显示为文本".to_owned()
        } else if let Some(page) = &state.pdf {
            let outdated = page
                .revision
                .is_some_and(|rev| rev != self.source_revision.get());
            if outdated {
                "草稿已改动 · 重新编译可更新 PDF".to_owned()
            } else {
                page.pdf.title.clone()
            }
        } else {
            "手动编译，不修改原稿".to_owned()
        };
        self.info.set_label(&status);
    }

    fn compile_source(self: &Rc<Self>) {
        let (doc, project) = {
            let active = self.state.borrow();
            (active.doc.clone(), active.project.clone())
        };
        let (Some(doc), Some(project)) = (doc, project) else {
            return;
        };
        if self.busy.get() || doc.format != Format::Latex {
            return;
        }
        let engine = match self.engine.selected() {
            1 => Engine::XeLaTex,
            2 => Engine::LuaLaTex,
            _ => Engine::PdfLaTex,
        };
        let draft = text(&self.source);
        let revision = self.source_revision.get();
        self.start("正在临时目录编译…", move || {
            let pdf = Arc::new(tex::compile(&project, &doc.path, &draft, engine)?);
            Ok(Page {
                pdf,
                index: 1,
                revision: Some(revision),
            })
        });
    }

    fn choose_pdf(self: &Rc<Self>) {
        let Some(doc) = self.state.borrow().doc.clone() else {
            return;
        };
        if self.busy.get() || doc.format != Format::Latex {
            return;
        }
        let companion = doc.path.with_extension("pdf");
        let Some(window) = self.widget.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("PDF"));
        filter.add_suffix("pdf");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("载入已有 PDF")
            .filters(&filters)
            .build();
        if companion.is_file() {
            dialog.set_initial_file(Some(&gio::File::for_path(companion)));
        } else if let Some(parent) = doc.path.parent() {
            dialog.set_initial_folder(Some(&gio::File::for_path(parent)));
        }
        let weak = Rc::downgrade(self);
        dialog.open(Some(&window), gio::Cancellable::NONE, move |result| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            if !view
                .state
                .borrow()
                .doc
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &doc))
            {
                return;
            }
            match result {
                Ok(file) => match file.path().context("请选择本地 PDF。") {
                    Ok(path) => view.load_pdf(path),
                    Err(err) => view.show_error(&err),
                },
                Err(err)
                    if err.matches(gtk::DialogError::Dismissed)
                        || err.matches(gtk::DialogError::Cancelled) => {}
                Err(err) => view.show_error(&err.into()),
            }
        });
    }

    fn load_pdf(self: &Rc<Self>, path: PathBuf) {
        self.start("正在读取 PDF…", move || {
            Ok(Page {
                pdf: Arc::new(Pdf::open(&path)?),
                index: 1,
                revision: None,
            })
        });
    }

    fn change_page(self: &Rc<Self>, forward: bool) {
        let Some(mut page) = self.state.borrow().pdf.clone() else {
            return;
        };
        page.index = if forward {
            page.index.saturating_add(1)
        } else {
            page.index.saturating_sub(1)
        };
        if self.busy.get() || !(1..=page.pdf.pages).contains(&page.index) {
            return;
        }
        self.start("正在渲染页面…", move || Ok(page));
    }

    fn start(self: &Rc<Self>, status: &str, get: impl FnOnce() -> Result<Page> + Send + 'static) {
        if self.busy.replace(true) {
            return;
        }
        let job = self.job.get().wrapping_add(1);
        self.job.set(job);
        self.warning.set_visible(false);
        self.info.set_label(status);
        self.update_controls();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let result = get().and_then(|page| {
                let png = page.pdf.png(page.index)?;
                Ok((page, png))
            });
            let _ = tx.send(result);
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(55), move || {
            let Some(preview) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if preview.job.get() != job {
                return glib::ControlFlow::Break;
            }
            let result = match rx.try_recv() {
                Ok(item) => item,
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("预览进程意外结束。")),
            };
            preview.busy.set(false);
            match result.and_then(|(page, bytes)| {
                Ok((
                    page,
                    gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes))?,
                ))
            }) {
                Ok((page, texture)) => {
                    preview.picture.set_paintable(Some(&texture));
                    preview.enlarged.set_paintable(Some(&texture));
                    preview.state.borrow_mut().pdf = Some(page);
                    preview.show_pdf();
                }
                Err(err) => preview.show_error(&err),
            }
            preview.update_controls();
            glib::ControlFlow::Break
        });
    }

    fn show_pdf(&self) {
        self.stack.set_visible_child_name(if self.zoom.is_active() {
            "pdf-enlarged"
        } else {
            "pdf"
        });
    }

    fn show_error(&self, err: &anyhow::Error) {
        let message = format!("{err:#}").chars().take(1600).collect::<String>();
        self.warning.set_label(&message);
        self.warning.set_tooltip_text(Some(&message));
        self.warning.set_visible(true);
    }

    #[cfg(test)]
    pub(super) fn markdown_buffer(&self) -> gtk::TextBuffer {
        self.md.buffer()
    }

    #[cfg(test)]
    pub(super) fn pdf_ready(&self) -> bool {
        self.picture.paintable().is_some()
    }
}
