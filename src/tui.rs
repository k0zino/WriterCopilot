//! Crossterm frontend; the terminal build does not link GTK.

use crate::{
    document::{Document, Face, Kind, Proposal, Selection, anchor},
    model::{DEFAULT_PROMPT, Model, RevisionContext},
    palette::{Palette, Rgb, SYSTEM, Store},
    project::Project,
};
use anyhow::{Context, Result, bail, ensure};
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{self, Event, KeyCode as Key, KeyEventKind, KeyModifiers},
    queue,
    style::{self, Attribute, Color},
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use similar::{ChangeTag, TextDiff};
use std::{
    io::{self, IsTerminal, Write},
    ops::Range,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(crate) fn changed(before: &str, after: &str) -> (Vec<(String, bool)>, Vec<(String, bool)>) {
    if before.len().max(after.len()) > 7000 {
        return (vec![(before.into(), true)], vec![(after.into(), true)]);
    }
    let mut old: Vec<(String, bool)> = Vec::new();
    let mut new: Vec<(String, bool)> = Vec::new();
    let append = |parts: &mut Vec<(String, bool)>, v: &str, highlighted| {
        if let Some((text, active)) = parts.last_mut()
            && *active == highlighted
        {
            text.push_str(v);
        } else {
            parts.push((v.into(), highlighted));
        }
    };
    for change in TextDiff::from_chars(before, after).iter_all_changes() {
        if change.tag() != ChangeTag::Insert {
            append(&mut old, change.value(), change.tag() == ChangeTag::Delete);
        }
        if change.tag() != ChangeTag::Delete {
            append(&mut new, change.value(), change.tag() == ChangeTag::Insert);
        }
    }
    (old, new)
}

fn rows(text: &str, columns: usize) -> Vec<Range<usize>> {
    let (mut start, mut w) = (0, 0);
    let mut output = Vec::new();
    for (i, ch) in text.char_indices() {
        if ch == '\n' {
            output.push(start..i);
            start = i + 1;
            w = 0;
            continue;
        }
        let cells = ch.width().unwrap_or(1);
        if w + cells > columns && i > start {
            output.push(start..i);
            start = i;
            w = 0;
        }
        w += cells;
    }
    output.push(start..text.len());
    output
}
fn clipped(text: &str, columns: usize) -> String {
    let mut w = 0;
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take_while(|ch| {
            w += ch.width().unwrap_or(1);
            w <= columns
        })
        .collect()
}
fn row_index(lines: &[Range<usize>], cursor: usize) -> usize {
    lines
        .partition_point(|r| r.start <= cursor)
        .saturating_sub(1)
}
fn prev(text: &str, pos: usize) -> usize {
    text[..pos].char_indices().next_back().map_or(0, |(n, _)| n)
}
fn next(text: &str, pos: usize) -> usize {
    pos + text[pos..].chars().next().map_or(0, char::len_utf8)
}

struct TerminalGuard;
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(
            io::stdout(),
            style::ResetColor,
            style::SetAttribute(Attribute::Reset),
            Show,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

fn key() -> Result<Key> {
    loop {
        match event::read()? {
            Event::Resize(_, _) => return Ok(Key::Null),
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                if k.code == Key::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "已中断").into());
                }
                return Ok(k.code);
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Normal,
    Accent,
    Muted,
    Selected,
    Old,
    New,
    Bold,
}
struct Screen {
    out: io::BufWriter<io::Stdout>,
    cols: u16,
    height: u16,
    colors: Option<Palette>,
    terminal_24bit: bool,
}
impl Screen {
    fn init(colors: Option<Palette>) -> Self {
        let terminal_24bit = std::env::var("COLORTERM")
            .ok()
            .is_some_and(|s| matches!(s.as_str(), "truecolor" | "24bit"))
            || std::env::var_os("WT_SESSION").is_some();
        Self {
            out: io::BufWriter::new(io::stdout()),
            cols: 0,
            height: 0,
            colors,
            terminal_24bit,
        }
    }
    fn color(&self, rgb: Rgb) -> Color {
        if self.terminal_24bit {
            Color::Rgb {
                r: rgb.0,
                g: rgb.1,
                b: rgb.2,
            }
        } else if std::env::var("TERM").is_ok_and(|t| t.contains("256")) {
            let v = |n| (u16::from(n) * 5 + 127) / 255;
            Color::AnsiValue((16 + 36 * v(rgb.0) + 6 * v(rgb.1) + v(rgb.2)) as u8)
        } else {
            Color::Reset
        }
    }
    fn put(&mut self, x: u16, y: u16, text: &str, tone: Tone, limit: Option<u16>) -> Result<()> {
        if x >= self.cols || y >= self.height {
            return Ok(());
        }
        let text = clipped(
            text,
            usize::from(
                limit
                    .unwrap_or(u16::MAX)
                    .min(self.cols - x)
                    .saturating_sub(1),
            ),
        );
        let (fg, bg, attr) = if let Some(p) = &self.colors {
            let bg = self.color(p.canvas);
            match tone {
                Tone::Accent => (self.color(p.accent), bg, Attribute::Bold),
                Tone::Muted => (self.color(p.muted), bg, Attribute::NormalIntensity),
                Tone::Old => (self.color(p.ink), self.color(p.before), Attribute::Bold),
                Tone::New => (self.color(p.ink), self.color(p.after), Attribute::Bold),
                Tone::Selected if self.color(p.accent) != Color::Reset => (
                    self.color(p.accent_ink),
                    self.color(p.accent),
                    Attribute::Bold,
                ),
                Tone::Selected => (Color::Reset, Color::Reset, Attribute::Reverse),
                Tone::Normal => (self.color(p.ink), bg, Attribute::NormalIntensity),
                Tone::Bold => (self.color(p.ink), bg, Attribute::Bold),
            }
        } else {
            match tone {
                Tone::Accent => (Color::Cyan, Color::Reset, Attribute::Bold),
                Tone::Muted => (Color::Reset, Color::Reset, Attribute::Dim),
                Tone::Old => (Color::Red, Color::Reset, Attribute::Bold),
                Tone::New => (Color::Green, Color::Reset, Attribute::Bold),
                Tone::Selected => (Color::Reset, Color::Reset, Attribute::Reverse),
                Tone::Bold => (Color::Reset, Color::Reset, Attribute::Bold),
                Tone::Normal => (Color::Reset, Color::Reset, Attribute::NormalIntensity),
            }
        };
        queue!(
            self.out,
            MoveTo(x, y),
            style::SetAttribute(Attribute::Reset),
            style::SetForegroundColor(fg),
            style::SetBackgroundColor(bg),
            style::SetAttribute(attr),
            style::Print(text)
        )?;
        Ok(())
    }
    fn clear(&mut self) -> Result<()> {
        (self.cols, self.height) = terminal::size()?;
        let background = self
            .colors
            .as_ref()
            .map_or(Color::Reset, |p| self.color(p.canvas));
        queue!(
            self.out,
            Hide,
            style::ResetColor,
            style::SetBackgroundColor(background),
            Clear(ClearType::All)
        )?;
        Ok(())
    }
    fn line(&mut self, y: u16) -> Result<()> {
        self.put(
            1,
            y,
            &"─".repeat(usize::from(self.cols.saturating_sub(2))),
            Tone::Muted,
            None,
        )
    }
    fn show(&mut self, cursor: Option<(u16, u16)>) -> Result<()> {
        if let Some((x, y)) = cursor
            && x < self.cols
            && y < self.height
        {
            queue!(self.out, MoveTo(x, y), Show)?;
        }
        self.out.flush()?;
        Ok(())
    }
    fn modal(&mut self, title: &str, hint: &str) -> Result<()> {
        self.clear()?;
        self.put(
            2,
            0,
            &format!("Writer Copilot  /  {title}"),
            Tone::Accent,
            None,
        )?;
        self.line(1)?;
        self.put(2, 2, hint, Tone::Muted, None)
    }
    fn notice(&mut self, message: &str) -> Result<()> {
        self.modal("提示", "按任意键返回")?;
        for (i, range) in rows(message, usize::from(self.cols.saturating_sub(5)))
            .into_iter()
            .take(usize::from(self.height.saturating_sub(4)))
            .enumerate()
        {
            self.put(2, 4 + i as u16, &message[range], Tone::Normal, None)?;
        }
        self.show(None)?;
        key()?;
        Ok(())
    }
    fn menu(&mut self, title: &str, labels: &[String], selected: usize) -> Result<Option<usize>> {
        if labels.is_empty() {
            self.notice("没有可选择的项目。")?;
            return Ok(None);
        }
        let mut active = selected.min(labels.len() - 1);
        loop {
            self.modal(title, "↑↓ 选择 · Enter 确认 · Esc 返回")?;
            let count = usize::from(self.height.saturating_sub(5)).max(1);
            let start = active.saturating_sub(count - 1);
            for (i, label) in labels.iter().enumerate().skip(start).take(count) {
                self.put(
                    2,
                    4 + (i - start) as u16,
                    &format!("{} {label}", if active == i { '▸' } else { ' ' }),
                    if active == i {
                        Tone::Selected
                    } else {
                        Tone::Normal
                    },
                    None,
                )?;
            }
            self.show(None)?;
            match key()? {
                Key::Enter => return Ok(Some(active)),
                Key::Esc => return Ok(None),
                Key::Up | Key::Char('k') => active = active.saturating_sub(1),
                Key::Down | Key::Char('j') => active = (active + 1).min(labels.len() - 1),
                Key::PageUp => active = active.saturating_sub(count),
                Key::PageDown => active = (active + count).min(labels.len() - 1),
                _ => {}
            }
        }
    }
    fn edit(
        &mut self,
        title: &str,
        hint: &str,
        mut text: String,
        single_line: bool,
    ) -> Result<Option<String>> {
        let mut cursor = text.len();
        loop {
            self.modal(title, hint)?;
            let width = usize::from(self.cols.saturating_sub(5)).max(4);
            let lines = rows(&text, width);
            let active = row_index(&lines, cursor);
            let count = usize::from(self.height.saturating_sub(7)).max(1);
            let start = active.saturating_sub(count - 1);
            for (i, line) in lines.iter().skip(start).take(count).enumerate() {
                self.put(2, 4 + i as u16, &text[line.clone()], Tone::Normal, None)?;
            }
            self.line(self.height.saturating_sub(3))?;
            self.put(
                2,
                self.height.saturating_sub(2),
                if single_line {
                    "Enter 确认 · Esc 取消"
                } else {
                    "F2 确认 · Esc 取消"
                },
                Tone::Accent,
                None,
            )?;
            self.show(Some((
                2 + text[lines[active].start..cursor].width() as u16,
                4 + (active - start) as u16,
            )))?;
            match key()? {
                Key::Esc => return Ok(None),
                Key::F(2) => return Ok(Some(text)),
                Key::Enter if single_line => return Ok(Some(text)),
                Key::Left => cursor = prev(&text, cursor),
                Key::Right => cursor = next(&text, cursor),
                Key::Home => cursor = lines[active].start,
                Key::End => cursor = lines[active].end,
                direction @ (Key::Up | Key::Down) if lines.len() > 1 => {
                    let row = if direction == Key::Up {
                        active.checked_sub(1)
                    } else {
                        Some(active + 1).filter(|i| *i < lines.len())
                    };
                    if let Some(row) = row {
                        let column = text[lines[active].start..cursor].width();
                        let line = &lines[row];
                        let mut cells = 0;
                        cursor = text[line.clone()]
                            .char_indices()
                            .find(|(_, ch)| {
                                cells += ch.width().unwrap_or(1);
                                cells > column
                            })
                            .map_or(line.end, |(pos, _)| line.start + pos);
                    }
                }
                Key::Backspace if cursor > 0 => {
                    let start = prev(&text, cursor);
                    text.replace_range(start..cursor, "");
                    cursor = start;
                }
                Key::Delete if cursor < text.len() => {
                    text.remove(cursor);
                }
                Key::Enter if !single_line => {
                    text.insert(cursor, '\n');
                    cursor += 1;
                }
                Key::Char(ch) if !ch.is_control() => {
                    text.insert(cursor, ch);
                    cursor += ch.len_utf8();
                }
                _ => {}
            }
        }
    }
}

struct App {
    screen: Screen,
    store: Store,
    project: Project,
    files: Vec<PathBuf>,
    doc: Option<Arc<Document>>,
    block: usize,
    cursor: usize,
    mark: Option<usize>,
    scroll: usize,
    layout: bool,
    context: RevisionContext,
    instruction: String,
    model: Model,
    status: String,
}

impl App {
    fn load(&mut self, path: &std::path::Path) -> Result<()> {
        self.set_document(Document::load(path)?, 0);
        self.status = "已打开文稿。".into();
        Ok(())
    }
    fn set_document(&mut self, doc: Arc<Document>, block: usize) {
        self.block = block.min(doc.blocks.len().saturating_sub(1));
        self.doc = Some(doc);
        self.cursor = 0;
        self.mark = None;
        self.scroll = 0;
    }
    fn locate(&mut self, path: PathBuf) -> Result<()> {
        let (project, selected) = Project::open(&path)?;
        let mut files = project.documents();
        if let Some(path) = selected.as_ref().filter(|p| !files.contains(*p)) {
            files.insert(0, path.clone());
        }
        if let Some(selected) = selected.as_ref().or_else(|| files.first()) {
            self.load(selected)?;
        } else {
            self.doc = None;
        }
        self.project = project;
        self.files = files;
        self.context = RevisionContext::default();
        self.instruction.clear();
        self.layout = false;
        Ok(())
    }
    fn selection(&self) -> Result<Selection> {
        let range = self
            .mark
            .filter(|&m| m != self.cursor)
            .map(|m| m.min(self.cursor)..m.max(self.cursor));
        self.doc
            .as_ref()
            .context("先打开一份文稿。")?
            .select(self.block, range)
    }
    fn draw(&mut self) -> Result<()> {
        let s = &mut self.screen;
        s.clear()?;
        let (w, h) = (s.cols, s.height);
        if w < 40 || h < 12 {
            s.put(2, 1, "请放大终端到 40×12。", Tone::Accent, None)?;
            return s.show(None);
        }
        s.put(2, 0, "Writer Copilot", Tone::Accent, None)?;
        s.put(
            20,
            0,
            " 内容 ",
            if self.layout {
                Tone::Muted
            } else {
                Tone::Selected
            },
            None,
        )?;
        s.put(
            28,
            0,
            " 排版 ",
            if self.layout {
                Tone::Selected
            } else {
                Tone::Muted
            },
            None,
        )?;
        if w > 55 {
            s.put(
                w - 13,
                0,
                if self.context.isolated {
                    "独立润色"
                } else {
                    "项目语境"
                },
                Tone::Accent,
                None,
            )?;
        }
        s.line(1)?;
        let mut x = 2;
        if w >= 90 {
            x = 26;
            s.put(
                2,
                2,
                self.project
                    .root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("项目"),
                Tone::Bold,
                Some(21),
            )?;
            s.put(
                2,
                3,
                &format!("文稿 · {}", self.files.len()),
                Tone::Muted,
                Some(21),
            )?;
            for y in 2..h - 4 {
                s.put(22, y, "│", Tone::Muted, None)?;
            }
            let offset = self
                .doc
                .as_ref()
                .and_then(|d| self.files.iter().position(|p| p == &d.path))
                .unwrap_or(0)
                .saturating_sub(usize::from(h - 10));
            for (i, path) in self
                .files
                .iter()
                .skip(offset)
                .take(usize::from(h - 9))
                .enumerate()
            {
                let active = self.doc.as_ref().is_some_and(|d| d.path == *path);
                s.put(
                    2,
                    5 + i as u16,
                    &format!(
                        "{} {}",
                        if active { '▸' } else { ' ' },
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    if active { Tone::Accent } else { Tone::Normal },
                    Some(21),
                )?;
            }
        }
        let mut caret = None;
        let width = usize::from(w - x - 8);
        if let Some(doc) = &self.doc {
            s.put(
                x,
                2,
                &doc.path.file_name().unwrap_or_default().to_string_lossy(),
                Tone::Bold,
                None,
            )?;
            s.put(
                x,
                3,
                &format!(
                    "{}  /  {}",
                    doc.format.label().to_uppercase(),
                    if self.layout { "源结构" } else { "正文" }
                ),
                Tone::Accent,
                None,
            )?;
            let count = usize::from(h - 9);
            if self.layout {
                if let Some(source) = doc.source() {
                    let all = rows(source, width);
                    self.scroll = self.scroll.min(all.len().saturating_sub(count));
                    for (i, range) in all.iter().skip(self.scroll).take(count).enumerate() {
                        s.put(
                            x,
                            5 + i as u16,
                            &format!("{:>4}", self.scroll + i + 1),
                            Tone::Muted,
                            None,
                        )?;
                        s.put(
                            x + 6,
                            5 + i as u16,
                            &source[range.clone()],
                            Tone::Normal,
                            None,
                        )?;
                    }
                } else {
                    s.put(
                        x,
                        5,
                        "DOCX 排版请按 o 在外部编辑器打开。",
                        Tone::Muted,
                        None,
                    )?;
                }
            } else if !doc.blocks.is_empty() {
                let mut lines = Vec::new();
                let mut active_line = 0;
                for (n, block) in doc.blocks.iter().enumerate() {
                    let wrapped = rows(&block.text, width);
                    if n == self.block {
                        active_line = lines.len() + row_index(&wrapped, self.cursor);
                    }
                    lines.extend(
                        wrapped
                            .into_iter()
                            .enumerate()
                            .map(|(i, range)| Some((n, i == 0, range))),
                    );
                    lines.push(None);
                }
                self.scroll = if active_line < self.scroll {
                    active_line
                } else if active_line >= self.scroll + count {
                    active_line + 1 - count
                } else {
                    self.scroll
                };
                for (i, row) in lines.iter().enumerate().skip(self.scroll).take(count) {
                    let Some((n, first, line)) = row else {
                        continue;
                    };
                    let block = &doc.blocks[*n];
                    let y = 5 + (i - self.scroll) as u16;
                    let active = *n == self.block;
                    if active {
                        s.put(x, y, "▏", Tone::Accent, None)?;
                    }
                    if *first {
                        s.put(x + 1, y, &block.marker, Tone::Accent, Some(3))?;
                    }
                    let mut pos = 0;
                    for part in &block.pieces {
                        let end = pos + part.text.len();
                        let (a, b) = (line.start.max(pos), line.end.min(end));
                        if a < b {
                            let tone = if matches!(block.kind, Kind::Heading(_))
                                || part.face == Face::Bold
                            {
                                Tone::Bold
                            } else if part.origin.is_none() {
                                Tone::Muted
                            } else {
                                Tone::Normal
                            };
                            s.put(
                                x + 5 + block.text[line.start..a].width() as u16,
                                y,
                                &block.text[a..b],
                                tone,
                                None,
                            )?;
                        }
                        pos = end;
                    }
                    if active && let Some(mark) = self.mark {
                        let (lo, hi) = (
                            mark.min(self.cursor).max(line.start),
                            mark.max(self.cursor).min(line.end),
                        );
                        if lo < hi {
                            s.put(
                                x + 5 + block.text[line.start..lo].width() as u16,
                                y,
                                &block.text[lo..hi],
                                Tone::Selected,
                                None,
                            )?;
                        }
                    }
                    if i == active_line {
                        caret = Some((
                            x + 5 + block.text[line.start..self.cursor].width() as u16,
                            y,
                        ));
                    }
                }
            }
        }
        s.line(h - 4)?;
        let model = if self.model.configured() {
            self.model.name.as_str()
        } else {
            "未配置模型"
        };
        let place = self
            .doc
            .as_ref()
            .filter(|_| !self.layout)
            .map_or(String::new(), |d| {
                format!(
                    "{} / {} 段 · ",
                    (self.block + 1).min(d.blocks.len()),
                    d.blocks.len()
                )
            });
        s.put(
            2,
            h - 3,
            &format!("{place}{model} · t 配色"),
            Tone::Accent,
            None,
        )?;
        s.put(2, h - 2, &self.status, Tone::Muted, None)?;
        let hints = if self.layout {
            "↑↓ 浏览  e 源码  o 外部打开  Tab 内容  ? 帮助"
        } else {
            "↑↓ 段落  v 选区  a 建议  e 手改  f 文稿  Tab 排版  ? 帮助"
        };
        s.put(2, h - 1, hints, Tone::Muted, None)?;
        s.show(caret)
    }
    fn revise(&mut self, select: Selection, manual: bool) -> Result<Option<Proposal>> {
        if manual {
            return self.manual(&select, select.encoded());
        }
        ensure!(
            self.model.configured(),
            "请设置 WRITER_BASE_URL 和 WRITER_MODEL；也可按 e 手动修改。"
        );
        let (send, receive) = mpsc::channel();
        let (model, project, instruction, ctx) = (
            self.model.clone(),
            self.project.clone(),
            self.instruction.clone(),
            self.context.clone(),
        );
        thread::spawn(move || {
            let _ = send.send(model.revise(&select, &instruction, &project, &ctx));
        });
        self.status = format!("等待 {} 的建议 · Esc 退出等待", self.model.host());
        self.draw()?;
        loop {
            match receive.try_recv() {
                Ok(result) => return result.map(Some),
                Err(mpsc::TryRecvError::Disconnected) => bail!("模型请求已中断。"),
                _ => {}
            }
            if event::poll(Duration::from_millis(110))?
                && let Event::Key(k) = event::read()?
                && k.code == Key::Esc
            {
                self.status = "停止等待。已发送的请求不能撤回。".into();
                return Ok(None);
            }
        }
    }
    fn manual(&mut self, sel: &Selection, initial: String) -> Result<Option<Proposal>> {
        let hint = if sel.anchors.is_empty() {
            "F2 审阅，接受才写回。".into()
        } else {
            sel.anchors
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
                .join(" · ")
        };
        self.screen
            .edit("手动改稿", &hint, initial, false)?
            .map(|text| sel.propose(&text))
            .transpose()
    }
    fn review(&mut self, mut prop: Proposal) -> Result<()> {
        let mut scroll = 0usize;
        loop {
            let s = &mut self.screen;
            s.modal(
                "审阅改动",
                "原稿尚未写入。y 接受 · n 拒绝 · e 调整 · ↑↓ 浏览",
            )?;
            let (old, new) = changed(prop.before(), &prop.after);
            let mut rows_to_draw = Vec::new();
            for (title, pieces, tone) in [("− 原文", old, Tone::Old), ("+ 建议", new, Tone::New)]
            {
                rows_to_draw.push(vec![(title.to_owned(), tone)]);
                let text = pieces.iter().map(|(s, _)| s.as_str()).collect::<String>();
                let mut offset = 0;
                let indices = pieces
                    .iter()
                    .map(|(s, changed)| {
                        let range = offset..offset + s.len();
                        offset += s.len();
                        (range, *changed)
                    })
                    .collect::<Vec<_>>();
                for line in rows(&text, usize::from(s.cols.saturating_sub(6))) {
                    let row = indices
                        .iter()
                        .filter_map(|(r, active)| {
                            let (a, b) = (line.start.max(r.start), line.end.min(r.end));
                            (a < b).then(|| {
                                (
                                    text[a..b].to_owned(),
                                    if *active { tone } else { Tone::Normal },
                                )
                            })
                        })
                        .collect();
                    rows_to_draw.push(row);
                }
                rows_to_draw.push(Vec::new());
            }
            let count = usize::from(s.height.saturating_sub(5));
            scroll = scroll.min(rows_to_draw.len().saturating_sub(count));
            for (i, line) in rows_to_draw.iter().skip(scroll).take(count).enumerate() {
                let mut x = 2;
                for (part, tone) in line {
                    s.put(x, 4 + i as u16, part, *tone, None)?;
                    x += part.width() as u16;
                }
            }
            s.show(None)?;
            match key()? {
                Key::Char('n') | Key::Esc => {
                    self.status = "已拒绝，原稿未变。".into();
                    return Ok(());
                }
                Key::Char('y') => {
                    self.set_document(self.project.apply(&prop)?, prop.selection.block);
                    self.status = "已写回，原稿已备份。".into();
                    return Ok(());
                }
                Key::Char('e') => match self.manual(&prop.selection, prop.encoded.clone()) {
                    Ok(Some(updated)) => prop = updated,
                    Ok(None) => {}
                    Err(err) => self.screen.notice(&format!("{err:#}"))?,
                },
                Key::Up => scroll = scroll.saturating_sub(1),
                Key::Down => scroll += 1,
                _ => {}
            }
        }
    }
    fn manage_bank(&mut self, skills: bool) -> Result<()> {
        let names: Vec<_> = if skills {
            self.project.skills()
        } else {
            self.project.templates()?.into_keys().collect()
        };
        let mut options = vec!["不使用".to_owned()];
        options.extend(names.iter().cloned());
        options.push(
            if skills {
                "导入 SKILL.md…"
            } else {
                "存档本次提示词…"
            }
            .into(),
        );
        let selected = if skills {
            &mut self.context.skill
        } else {
            &mut self.context.template
        };
        let index = options.iter().position(|n| n == selected).unwrap_or(0);
        if let Some(choice) = self.screen.menu(
            if skills {
                "写作技能"
            } else {
                "提示词模板"
            },
            &options,
            index,
        )? {
            match choice {
                0 => selected.clear(),
                n if n <= names.len() => *selected = names[n - 1].clone(),
                _ if skills => {
                    if let Some(path) = self.screen.edit(
                        "导入写作技能",
                        "输入 SKILL.md 的路径。仅加载提示文本。",
                        String::new(),
                        true,
                    )? {
                        *selected = self.project.import_skill(&PathBuf::from(path.trim()))?;
                    }
                }
                _ => {
                    if let Some(label) =
                        self.screen
                            .edit("存档模板", "输入模板名称。", String::new(), true)?
                    {
                        self.project.save_template(
                            &label,
                            if self.instruction.trim().is_empty() {
                                DEFAULT_PROMPT
                            } else {
                                &self.instruction
                            },
                        )?;
                        *selected = label.trim().into();
                        self.instruction.clear();
                    }
                }
            }
            self.status = format!(
                "{}：{}",
                if skills { "技能" } else { "模板" },
                if selected.is_empty() {
                    "不使用"
                } else {
                    selected.as_str()
                }
            );
        }
        Ok(())
    }
    fn theme(&mut self) -> Result<()> {
        let palettes = self.store.catalog();
        let mut labels = vec!["跟随终端 · System".to_owned()];
        labels.extend(palettes.iter().map(|p| p.name.clone()));
        labels.push("导入 Ptyxis .palette…".into());
        let selected = self.store.chosen();
        let index = palettes
            .iter()
            .position(|p| p.id == selected)
            .map_or(0, |i| i + 1);
        let Some(choice) = self.screen.menu("配色方案", &labels, index)? else {
            return Ok(());
        };
        let selected = match choice {
            0 => None,
            n if n <= palettes.len() => Some(palettes[n - 1].clone()),
            _ => {
                let Some(path) = self.screen.edit(
                    "导入调色板",
                    "输入 .palette 文件路径。",
                    String::new(),
                    true,
                )?
                else {
                    return Ok(());
                };
                let loaded = self.store.import(&PathBuf::from(path.trim()))?;
                if loaded.len() == 1 {
                    loaded.into_iter().next()
                } else {
                    let Some(i) = self.screen.menu(
                        "选择导入变体",
                        &loaded.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
                        0,
                    )?
                    else {
                        return Ok(());
                    };
                    Some(loaded[i].clone())
                }
            }
        };
        self.store
            .choose(selected.as_ref().map_or(SYSTEM, |p| &p.id))?;
        self.status = format!(
            "配色：{}",
            selected.as_ref().map_or("跟随终端", |p| &p.name)
        );
        self.screen.colors = selected;
        Ok(())
    }
    fn handle(&mut self, k: Key) -> Result<()> {
        match k {
            Key::Char('?') => self.screen.notice("↑↓ 定位段落，←→ 移动，v 标记选区，a 生成建议，e 手动改。\n\nx 独立润色，i 本次提示，m 项目记忆，p 模板，k 技能，t 配色。\n\nf 文稿，g 打开项目或文稿路径，r 重载，Tab 切换内容/排版，o 外部打开，q 退出。")?,
            Key::Tab => { self.layout = !self.layout; self.scroll = 0; }
            Key::Char('x') => { self.context.isolated = !self.context.isolated; self.status = if self.context.isolated { "不附带项目记忆及附近正文。" } else { "会附带项目记忆及附近正文。" }.into(); }
            Key::Char('g') => if let Some(path) = self.screen.edit("打开路径", "输入项目或单个文稿路径。", String::new(), true)? && !path.trim().is_empty() { self.locate(PathBuf::from(path.trim()))?; },
            Key::Char('f') => {
                let filenames = self.files.iter().map(|p| p.strip_prefix(&self.project.root).unwrap_or(p).to_string_lossy().into_owned()).collect::<Vec<_>>();
                let active = self.doc.as_ref().and_then(|d| self.files.iter().position(|p| p == &d.path)).unwrap_or(0);
                if let Some(i) = self.screen.menu("项目文稿", &filenames, active)? { self.load(&self.files[i].clone())?; }
            }
            Key::Char('r') => if let Some(doc) = self.doc.clone() { self.load(&doc.path)?; },
            Key::Char('o') => if let Some(doc) = &self.doc { doc.open_external(self.layout)?; },
            Key::Char('m') => if let Some(text) = self.screen.edit("项目记忆", "独立润色不会使用记忆。", self.project.memory()?, false)? { self.project.save_memory(&text)?; self.status = "项目记忆已保存。".into(); },
            Key::Char('i') => if let Some(text) = self.screen.edit("本次提示词", "留空使用默认润色。按 p 可以存为模板。", self.instruction.clone(), false)? { self.instruction = text; self.status = "已更新本次提示。".into(); },
            Key::Char('k' | 'p') => self.manage_bank(k == Key::Char('k'))?,
            Key::Char('t') => self.theme()?,
            Key::Char('e') if self.layout => if let Some(doc) = self.doc.clone() {
                let Some(source) = doc.source() else { bail!("DOCX 排版请按 o 打开外部编辑器。") };
                if let Some(text) = self.screen.edit("排版源码", "F2 后还需确认写盘。", source.into(), false)? && text != source
                    && self.screen.menu("保存排版改动？", &["保持原稿".into(), "写入并备份旧稿".into()], 0)? == Some(1) {
                    self.set_document(self.project.save_source(&doc, &text)?, self.block);
                    self.status = "排版已保存。".into();
                }
            },
            Key::Char('a' | 'e') if !self.layout => if let Some(proposal) = self.revise(self.selection()?, k == Key::Char('e'))? { self.review(proposal)?; },
            Key::Up | Key::Down | Key::PageUp | Key::PageDown if self.layout => {
                let n = if matches!(k, Key::PageUp | Key::PageDown) { 12 } else { 1 };
                if matches!(k, Key::Up | Key::PageUp) { self.scroll = self.scroll.saturating_sub(n); } else { self.scroll += n; }
            }
            _ if !self.layout => if let Some(doc) = &self.doc && !doc.blocks.is_empty() {
                let text = &doc.blocks[self.block].text;
                match k {
                    Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                        let n = if matches!(k, Key::PageUp | Key::PageDown) { 5 } else { 1 };
                        self.block = if matches!(k, Key::Up | Key::PageUp) { self.block.saturating_sub(n) } else { (self.block + n).min(doc.blocks.len() - 1) };
                        self.mark = None; self.cursor = 0;
                    }
                    Key::Left => self.cursor = prev(text, self.cursor), Key::Right => self.cursor = next(text, self.cursor),
                    Key::Home => self.cursor = 0, Key::End => self.cursor = text.len(),
                    Key::Char('v') => self.mark = if self.mark.is_none() { self.status = "← / → 扩张选区，再按 v 清除。".into(); Some(self.cursor) } else { self.status = "当前目标为整段。".into(); None },
                    Key::Esc => self.mark = None, _ => {}
                }
            },
            _ => {}
        }
        Ok(())
    }
}

pub fn run(path: PathBuf) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "--tui 需要交互式终端。"
    );
    let (project, _) = Project::open(&path)?;
    let store = Store::user()?;
    let mut app = App {
        screen: Screen::init(store.current()),
        store,
        project,
        files: Vec::new(),
        doc: None,
        block: 0,
        cursor: 0,
        mark: None,
        scroll: 0,
        layout: false,
        context: RevisionContext::default(),
        instruction: String::new(),
        model: Model::from_env(),
        status: "g 打开项目或文稿。".into(),
    };
    app.locate(path)?;
    terminal::enable_raw_mode()?;
    let _restore = TerminalGuard;
    crossterm::execute!(io::stdout(), EnterAlternateScreen, Hide)?;
    let result = (|| -> Result<()> {
        loop {
            app.draw()?;
            let k = key()?;
            if k == Key::Char('q') {
                return Ok(());
            }
            if let Err(err) = app.handle(k) {
                if interrupted(&err) {
                    return Err(err);
                }
                app.screen.notice(&format!("{err:#}"))?;
            }
        }
    })();
    result.or_else(|err| if interrupted(&err) { Ok(()) } else { Err(err) })
}

fn interrupted(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|err| err.kind() == io::ErrorKind::Interrupted)
}
