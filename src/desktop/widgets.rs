use adw::prelude::*;
use gtk::{Align, Orientation, pango};

pub const V: Orientation = Orientation::Vertical;
pub const H: Orientation = Orientation::Horizontal;

pub fn label(value: &str, classes: &[&str], wrap: bool) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(value)
        .xalign(0.0)
        .wrap(wrap)
        .build();
    if wrap {
        l.set_wrap_mode(pango::WrapMode::WordChar);
    }
    for class in classes {
        l.add_css_class(class);
    }
    l
}
pub fn fit_label(l: &gtk::Label) {
    l.set_ellipsize(pango::EllipsizeMode::End);
}
pub fn margins(w: &impl IsA<gtk::Widget>, top: i32, sides: i32, bottom: i32) {
    w.set_margin_top(top);
    w.set_margin_bottom(bottom);
    w.set_margin_start(sides);
    w.set_margin_end(sides);
}
pub fn scroll(widget: &impl IsA<gtk::Widget>, horizontal: bool) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(if horizontal {
            gtk::PolicyType::Automatic
        } else {
            gtk::PolicyType::Never
        })
        .child(widget)
        .build()
}
pub fn clamp(widget: &impl IsA<gtk::Widget>) -> adw::Clamp {
    adw::Clamp::builder()
        .maximum_size(780)
        .tightening_threshold(550)
        .child(widget)
        .build()
}
pub fn icon_button(icon: &str, title: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(title)
        .build()
}
pub fn primary(title: &str) -> gtk::Button {
    let button = gtk::Button::with_label(title);
    button.add_css_class("suggested-action");
    button
}
pub fn flat(title: &str) -> gtk::Button {
    let button = gtk::Button::with_label(title);
    button.add_css_class("flat");
    button
}
pub fn buttonbox() -> gtk::Box {
    gtk::Box::new(H, 8)
}
pub fn text(buffer: &gtk::TextBuffer) -> String {
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .to_string()
}
pub fn preview(text: &str, limit: usize) -> String {
    let mut clipped: String = text.chars().take(limit).collect();
    if clipped.len() < text.len() {
        clipped.push('…');
    }
    clipped
}
pub fn filename(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub fn message(root: &adw::ApplicationWindow, error: &anyhow::Error) {
    let dialog = adw::AlertDialog::builder()
        .heading("未能完成操作")
        .body(format!("{error:#}"))
        .build();
    dialog.add_response("close", "关闭");
    dialog.set_close_response("close");
    dialog.present(Some(root));
}

pub fn editor(
    root: &adw::ApplicationWindow,
    title: &str,
    hint: &str,
    initial: &str,
    approve: &str,
    one_line: bool,
    submit: impl Fn(&str) -> anyhow::Result<()> + 'static,
) {
    let dialog = adw::Dialog::builder()
        .content_width(560)
        .content_height(if one_line { 170 } else { 420 })
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(title, "")));
    let save = primary(approve);
    header.pack_end(&save);
    toolbar.add_top_bar(&header);
    let body = gtk::Box::new(V, 12);
    margins(&body, 14, 16, 16);
    body.append(&label(hint, &["dim-label"], true));
    let (field, value) = if one_line {
        let entry = gtk::Entry::builder().text(initial).build();
        let btn = save.downgrade();
        entry.connect_activate(move |_| {
            if let Some(btn) = btn.upgrade() {
                btn.emit_clicked();
            }
        });
        (
            entry.clone().upcast::<gtk::Widget>(),
            Box::new(move || entry.text().to_string()) as Box<dyn Fn() -> String>,
        )
    } else {
        let view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .left_margin(10)
            .right_margin(10)
            .top_margin(10)
            .bottom_margin(10)
            .build();
        view.buffer().set_text(initial);
        let frame = gtk::Frame::new(None);
        frame.set_child(Some(&scroll(&view, false)));
        body.append(&frame);
        (
            view.clone().upcast::<gtk::Widget>(),
            Box::new(move || text(&view.buffer())) as Box<dyn Fn() -> String>,
        )
    };
    if one_line {
        body.append(&field);
    }
    let error = label("", &["error"], true);
    error.set_visible(false);
    body.append(&error);
    let weak = dialog.downgrade();
    save.connect_clicked(move |_| match submit(&value()) {
        Ok(()) => {
            if let Some(dialog) = weak.upgrade() {
                dialog.close();
            }
        }
        Err(err) => {
            error.set_label(&format!("{err:#}"));
            error.set_visible(true);
        }
    });
    toolbar.set_content(Some(&body));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(root));
    field.grab_focus();
}

pub fn legend(title: &str, children: &gtk::Box) -> gtk::Label {
    let card = gtk::Box::new(V, 8);
    card.add_css_class("context-card");
    card.append(&label(title, &["heading"], false));
    let body = label("", &[], true);
    body.set_selectable(true);
    body.set_halign(Align::Fill);
    card.append(&body);
    children.append(&card);
    body
}
