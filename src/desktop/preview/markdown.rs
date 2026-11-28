//! Native Markdown preview; no HTML execution or remote resource requests.

use super::super::widgets::{H, label, margins};
use adw::prelude::*;
use gtk::{gdk, gdk_pixbuf, glib, pango};
use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd};
use std::path::Path;
use unicode_width::UnicodeWidthStr;

const HEADINGS: [&str; 6] = ["md-h1", "md-h2", "md-h3", "md-h4", "md-h5", "md-h6"];

pub(super) fn view() -> gtk::TextView {
    let view = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(20)
        .bottom_margin(32)
        .left_margin(22)
        .right_margin(22)
        .pixels_inside_wrap(3)
        .pixels_below_lines(2)
        .build();
    view.add_css_class("markdown-preview");
    let table = view.buffer().tag_table();
    for (name, scale) in HEADINGS
        .into_iter()
        .zip([1.62, 1.33, 1.18, 1.10, 1.03, 1.0])
    {
        table.add(
            &gtk::TextTag::builder()
                .name(name)
                .weight(700)
                .scale(scale)
                .pixels_above_lines(4)
                .build(),
        );
    }
    let faint = gdk::RGBA::new(0.5, 0.5, 0.5, 0.13);
    for tag in [
        gtk::TextTag::builder()
            .name("md-strong")
            .weight(700)
            .build(),
        gtk::TextTag::builder()
            .name("md-emphasis")
            .style(pango::Style::Italic)
            .build(),
        gtk::TextTag::builder()
            .name("md-strike")
            .strikethrough(true)
            .build(),
        gtk::TextTag::builder()
            .name("md-link")
            .underline(pango::Underline::Single)
            .build(),
        gtk::TextTag::builder()
            .name("md-code")
            .family("monospace")
            .scale(0.91)
            .background_rgba(&faint)
            .build(),
        gtk::TextTag::builder()
            .name("md-block-code")
            .family("monospace")
            .scale(0.9)
            .left_margin(34)
            .right_margin(30)
            .paragraph_background_rgba(&faint)
            .build(),
        gtk::TextTag::builder()
            .name("md-quote")
            .style(pango::Style::Italic)
            .left_margin(40)
            .paragraph_background_rgba(&faint)
            .build(),
        gtk::TextTag::builder()
            .name("md-math")
            .family("monospace")
            .justification(gtk::Justification::Center)
            .paragraph_background_rgba(&faint)
            .build(),
        gtk::TextTag::builder().name("md-muted").scale(0.86).build(),
    ] {
        table.add(&tag);
    }
    view
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<String>>,
    cell: Option<String>,
    alignments: Vec<Alignment>,
}
impl Table {
    fn feed(&mut self, event: Event<'_>) {
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow) if self.rows.len() <= 40 => {
                self.rows.push(Vec::new())
            }
            Event::Start(Tag::TableCell) => self.cell = Some(String::new()),
            Event::End(TagEnd::TableCell) => {
                if let (Some(row), Some(cell)) = (self.rows.last_mut(), self.cell.take())
                    && row.len() <= 12
                {
                    row.push(cell);
                }
            }
            Event::Text(s) | Event::Code(s) | Event::InlineMath(s) => {
                if let Some(cell) = self.cell.as_mut()
                    && cell.len() < 1024
                {
                    cell.extend(s.chars().take(300));
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(cell) = self.cell.as_mut() {
                    cell.push(' ');
                }
            }
            _ => {}
        }
    }
}

struct Image {
    url: String,
    alt: String,
    depth: usize,
}

struct Render<'a> {
    view: &'a gtk::TextView,
    buffer: gtk::TextBuffer,
    cursor: gtk::TextIter,
    trailing: usize,
    heading: Option<&'static str>,
    inline: Vec<&'static str>,
    quote: usize,
    list: Vec<Option<u64>>,
    list_prefix: bool,
    in_code: bool,
    metadata: bool,
    table: Option<Table>,
    image: Option<Image>,
    images: usize,
}

impl Render<'_> {
    fn add(&mut self, s: &str, extra: Option<&'static str>) {
        if s.is_empty() {
            return;
        }
        let mut tags = self.inline.clone();
        tags.extend(self.heading);
        tags.extend((self.quote > 0).then_some("md-quote"));
        tags.extend(self.in_code.then_some("md-block-code"));
        tags.extend(extra);
        self.buffer
            .insert_with_tags_by_name(&mut self.cursor, s, &tags);
        self.trailing = s.chars().rev().take_while(|&ch| ch == '\n').count();
    }
    fn space(&mut self, lines: usize) {
        if self.cursor.offset() > 0 && self.trailing < lines {
            // Keep block styling off inter-block whitespace.
            self.buffer
                .insert(&mut self.cursor, &"\n".repeat(lines - self.trailing));
            self.trailing = lines;
        }
    }
    fn widget(&mut self, widget: &impl IsA<gtk::Widget>) {
        let anchor = self.buffer.create_child_anchor(&mut self.cursor);
        self.view.add_child_at_anchor(widget, &anchor);
        self.trailing = 0;
    }
    fn table(&mut self, table: Table) {
        self.space(2);
        let clipped = table.rows.len() > 40 || table.rows.iter().any(|row| row.len() > 12);
        let grid = gtk::Grid::new();
        grid.add_css_class("md-table");
        let widths: Vec<_> = (0..table.alignments.len().min(12))
            .map(|x| {
                table
                    .rows
                    .iter()
                    .filter_map(|row| row.get(x))
                    .map(|text| text.width())
                    .max()
                    .unwrap_or(0)
                    .clamp(6, 18) as i32
            })
            .collect();
        for (y, row) in table.rows.into_iter().take(40).enumerate() {
            for (x, (cell, &width)) in row.into_iter().zip(&widths).enumerate() {
                let l = label(
                    &cell,
                    if y == 0 {
                        &["md-table-cell", "heading"]
                    } else {
                        &["md-table-cell"]
                    },
                    true,
                );
                // TextView measures anchored widgets at their minimum width.
                // Give the cells a readable width before allowing wrapping.
                l.set_width_chars(width);
                l.set_max_width_chars(width);
                l.set_xalign(match table.alignments[x] {
                    Alignment::Right => 1.0,
                    Alignment::Center => 0.5,
                    _ => 0.0,
                });
                l.set_selectable(true);
                grid.attach(&l, x as i32, y as i32, 1, 1);
            }
        }
        self.widget(&grid);
        self.space(2);
        if clipped {
            self.add("（其余表格内容请在源码中查看）", Some("md-muted"));
            self.space(2);
        }
    }
    fn picture(&mut self, image: Image, doc: &Path, project: &Path) {
        let alt = if image.alt.is_empty() {
            "图片"
        } else {
            &image.alt
        };
        if self.images < 16
            && let Some(texture) = local_image(&image.url, doc, project)
        {
            // Use a small inline thumbnail to keep the pane usable on narrow windows.
            self.space(1);
            let image = gtk::Picture::for_paintable(&texture);
            image.set_can_shrink(false);
            image.set_alternative_text(Some(alt));
            image.set_halign(gtk::Align::Start);
            self.widget(&image);
            self.images += 1;
            self.space(1);
        } else {
            self.add(&format!("〔图片 · {alt}〕"), Some("md-muted"));
        }
    }
    fn event(&mut self, event: Event<'_>, doc: &Path, project: &Path) {
        if let Some(table) = self.table.as_mut() {
            if matches!(event, Event::End(TagEnd::Table)) {
                let table = self.table.take().unwrap();
                self.table(table);
            } else {
                table.feed(event);
            }
            return;
        }
        if let Some(image) = self.image.as_mut() {
            match event {
                Event::End(TagEnd::Image) if image.depth == 0 => {
                    let image = self.image.take().unwrap();
                    self.picture(image, doc, project);
                }
                Event::Start(_) => image.depth += 1,
                Event::End(_) => image.depth = image.depth.saturating_sub(1),
                Event::Text(s) | Event::Code(s) => image.alt.push_str(&s),
                _ => {}
            }
            return;
        }
        if self.metadata && !matches!(event, Event::End(TagEnd::MetadataBlock(_))) {
            return;
        }
        match event {
            Event::Start(Tag::MetadataBlock(_)) => self.metadata = true,
            Event::End(TagEnd::MetadataBlock(_)) => self.metadata = false,
            Event::Start(Tag::Heading { level, .. }) => {
                self.space(2);
                self.heading = Some(HEADINGS[level as usize - 1]);
            }
            Event::End(TagEnd::Heading(_)) => {
                self.heading = None;
                self.space(2);
            }
            Event::Start(Tag::Paragraph) => {
                if !self.list_prefix {
                    self.space(if self.list.is_empty() { 2 } else { 1 });
                }
                self.list_prefix = false;
            }
            Event::End(TagEnd::Paragraph) => self.space(if self.list.is_empty() { 2 } else { 1 }),
            Event::Start(Tag::BlockQuote(_)) => {
                self.space(2);
                self.quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                self.quote = self.quote.saturating_sub(1);
                self.space(2);
            }
            Event::Start(Tag::List(start)) => {
                self.space(if self.list.is_empty() { 2 } else { 1 });
                self.list.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                self.list.pop();
                self.space(if self.list.is_empty() { 2 } else { 1 });
            }
            Event::Start(Tag::Item) => {
                self.space(1);
                let marker = self.list.last_mut().and_then(Option::as_mut).map_or_else(
                    || "•".into(),
                    |n| {
                        let label = format!("{n}.");
                        *n = n.saturating_add(1);
                        label
                    },
                );
                self.add(
                    &format!(
                        "{}{marker}  ",
                        "    ".repeat(self.list.len().saturating_sub(1).min(6))
                    ),
                    None,
                );
                self.list_prefix = true;
            }
            Event::End(TagEnd::Item) => {
                self.list_prefix = false;
                self.space(1);
            }
            Event::Start(Tag::Emphasis) => self.inline.push("md-emphasis"),
            Event::Start(Tag::Strong) => self.inline.push("md-strong"),
            Event::Start(Tag::Strikethrough) => self.inline.push("md-strike"),
            Event::Start(Tag::Link { .. }) => self.inline.push("md-link"),
            Event::End(
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link,
            ) => {
                self.inline.pop();
            }
            Event::Start(Tag::CodeBlock(lang)) => {
                self.space(2);
                if let pulldown_cmark::CodeBlockKind::Fenced(lang) = lang
                    && !lang.is_empty()
                {
                    self.add(&lang, Some("md-muted"));
                    self.space(1);
                }
                self.in_code = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                self.in_code = false;
                self.space(2);
            }
            Event::Start(Tag::Table(alignments)) => {
                self.table = Some(Table {
                    alignments,
                    ..Table::default()
                })
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                self.image = Some(Image {
                    url: dest_url.into_string(),
                    alt: String::new(),
                    depth: 0,
                })
            }
            Event::Start(Tag::FootnoteDefinition(s)) => {
                self.space(2);
                self.add(&format!("[{s}]  "), Some("md-muted"));
            }
            Event::FootnoteReference(s) => self.add(&format!("[{s}]"), Some("md-muted")),
            Event::TaskListMarker(done) => self.add(if done { "☑  " } else { "☐  " }, None),
            Event::Rule => {
                self.space(2);
                let line = gtk::Separator::new(H);
                line.set_width_request(150);
                margins(&line, 3, 0, 3);
                self.widget(&line);
                self.space(2);
            }
            Event::Text(s) => {
                self.list_prefix = false;
                self.add(&s, None);
            }
            Event::SoftBreak => self.add(" ", None),
            Event::HardBreak => self.add("\n", None),
            Event::Code(s) | Event::InlineMath(s) => self.add(&s, Some("md-code")),
            Event::DisplayMath(s) => {
                self.space(2);
                self.add(&s, Some("md-math"));
                self.space(2);
            }
            Event::Html(s) | Event::InlineHtml(s) => self.add(&s, Some("md-code")),
            _ => {}
        }
    }
}

pub(super) fn render(view: &gtk::TextView, source: &str, doc: &Path, project: &Path) {
    let buffer = view.buffer();
    buffer.set_text("");
    if source.len() > 4 << 20 {
        buffer.set_text("Markdown 草稿超过实时预览限制（4 MB）。");
        return;
    }
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut render = Render {
        view,
        cursor: buffer.start_iter(),
        buffer,
        trailing: 0,
        heading: None,
        inline: Vec::new(),
        quote: 0,
        list: Vec::new(),
        list_prefix: false,
        in_code: false,
        metadata: false,
        table: None,
        image: None,
        images: 0,
    };
    for event in Parser::new_ext(source, options) {
        render.event(event, doc, project);
    }
}

fn local_image(url: &str, doc: &Path, project: &Path) -> Option<gdk::Texture> {
    let decoded = glib::uri_unescape_string(url, None::<&str>)?;
    let relative = Path::new(decoded.as_str());
    if relative.is_absolute() || decoded.contains([':', '\\']) {
        return None;
    }
    let image = doc.parent()?.join(relative).canonicalize().ok()?;
    if !image.starts_with(project)
        || !image.extension()?.to_str().is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif"
            )
        })
    {
        return None;
    }
    let metadata = image.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 4 << 20 {
        return None;
    }
    let (format, width, height) = gdk_pixbuf::Pixbuf::file_info(&image)?;
    if !matches!(format.name()?.as_str(), "png" | "jpeg" | "webp" | "gif")
        || width <= 0
        || height <= 0
        || i64::from(width) * i64::from(height) > 20_000_000
    {
        return None;
    }
    let pixbuf =
        gdk_pixbuf::Pixbuf::from_file_at_scale(&image, width.min(330), height.min(220), true)
            .ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}
