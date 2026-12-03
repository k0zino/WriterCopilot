//! Source-backed view blocks and checked, anchored revisions.

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use std::{
    fs::File,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Latex,
    Docx,
}
impl Format {
    pub fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "tex" => Some(Self::Latex),
            "docx" => Some(Self::Docx),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Latex => "LaTeX",
            Self::Docx => "DOCX",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Face {
    #[default]
    Normal,
    Bold,
    Italic,
    Mono,
}

#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub text: String,
    pub origin: Option<(usize, usize)>, // target and byte offset in original target
    pub face: Face,
    pub guard: &'static str,
}
impl Piece {
    pub fn literal(text: &str, target: usize, offset: usize, face: Face) -> Self {
        Self {
            text: text.into(),
            origin: Some((target, offset)),
            face,
            guard: "",
        }
    }
    pub fn fixed(text: impl Into<String>, reason: &'static str) -> Self {
        Self {
            text: text.into(),
            origin: None,
            face: Face::Normal,
            guard: reason,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Paragraph,
    Heading(u8),
    List,
    Quote,
    Opaque,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub text: String,
    pub kind: Kind,
    pub marker: String,
    pub(crate) pieces: Vec<Piece>,
}
impl Block {
    /// The visible text runs, with inline style and whether a run is protected.
    pub fn spans(&self) -> impl Iterator<Item = (&str, Face, bool)> {
        self.pieces
            .iter()
            .map(|part| (part.text.as_str(), part.face, part.origin.is_none()))
    }

    pub(crate) fn new(kind: Kind, marker: impl Into<String>, pieces: Vec<Piece>) -> Self {
        let text = pieces.iter().map(|part| part.text.as_str()).collect();
        Self {
            kind,
            marker: marker.into(),
            text,
            pieces,
        }
    }
    pub(crate) fn opaque(label: impl Into<String>) -> Self {
        Self::new(Kind::Opaque, "", vec![Piece::fixed(label, "结构")])
    }
}

#[derive(Debug)]
pub(crate) struct Edit {
    pub target: usize,
    pub range: Range<usize>,
    pub before: String,
    pub after: String,
}

pub(crate) fn patch(
    text: &str,
    edits: &[&Edit],
    escape: impl Fn(&str) -> String,
) -> Result<String> {
    let mut edits = edits.to_vec();
    edits.sort_unstable_by_key(|edit| edit.range.start);
    let mut written = String::with_capacity(text.len());
    let mut from = 0;
    for edit in edits {
        ensure!(
            edit.range.start >= from && text.get(edit.range.clone()) == Some(&edit.before),
            "建议和原稿偏移不一致。"
        );
        written.push_str(&text[from..edit.range.start]);
        written.push_str(&escape(&edit.after));
        from = edit.range.end;
    }
    written.push_str(&text[from..]);
    Ok(written)
}

#[derive(Debug)]
enum Storage {
    Utf8 { source: String, bom: bool },
    Docx(crate::formats::docx::Body),
}

#[derive(Debug)]
pub struct Document {
    pub path: PathBuf,
    pub format: Format,
    pub blocks: Vec<Block>,
    pub(crate) raw: Vec<u8>,
    storage: Storage,
}

impl Document {
    pub fn load(path: &Path) -> Result<Arc<Self>> {
        let path = canonical_path(path)?;
        let format = Format::of(&path).context("请选择 .md、.tex 或 .docx 文稿。")?;
        let file = File::open(&path)?;
        Self::read_snapshot(path, format, file)
    }

    /// Read a bounded snapshot from a stream (for example a sandbox file handle).
    /// A plain file name supplies the format, not a path for project write-back.
    pub fn read_from(name: &str, reader: impl Read) -> Result<Arc<Self>> {
        let name = Path::new(name);
        ensure!(
            name.file_name() == Some(name.as_os_str()),
            "请输入文稿文件名。"
        );
        let format = Format::of(name).context("请选择 .md、.tex 或 .docx 文稿。")?;
        Self::read_snapshot(name.to_owned(), format, reader)
    }

    fn read_snapshot(path: PathBuf, format: Format, reader: impl Read) -> Result<Arc<Self>> {
        let mut raw = Vec::new();
        reader
            .take(limit(format) as u64 + 1)
            .read_to_end(&mut raw)?;
        Self::decode(path, raw)
    }

    pub(crate) fn decode(path: PathBuf, raw: Vec<u8>) -> Result<Arc<Self>> {
        use crate::formats::{docx, latex, markdown};
        let format = Format::of(&path).context("不支持的文稿扩展名。")?;
        ensure!(
            raw.len() <= limit(format),
            "文稿超过当前版本的 {} MB 限制。",
            limit(format) >> 20
        );
        let (blocks, storage) = if format == Format::Docx {
            let (blocks, body) = docx::parse(&raw)?;
            (blocks, Storage::Docx(body))
        } else {
            let bom = raw.starts_with(b"\xef\xbb\xbf");
            let source = std::str::from_utf8(&raw[if bom { 3 } else { 0 }..])
                .context("仅支持 UTF-8 编码的文本稿件。")?;
            ensure!(!source.contains('\0'), "文稿含 NUL 字符。");
            (
                if format == Format::Markdown {
                    markdown::parse(source)
                } else {
                    latex::parse(source)
                },
                Storage::Utf8 {
                    source: source.into(),
                    bom,
                },
            )
        };
        Ok(Arc::new(Self {
            path,
            format,
            blocks,
            raw,
            storage,
        }))
    }

    /// Exact file bytes of this snapshot, without any re-encoding.
    pub fn bytes(&self) -> &[u8] {
        &self.raw
    }

    pub fn source(&self) -> Option<&str> {
        match &self.storage {
            Storage::Utf8 { source, .. } => Some(source),
            _ => None,
        }
    }
    /// Reparse edited layout source without writing it anywhere.
    pub fn with_source(self: &Arc<Self>, value: &str) -> Result<Arc<Self>> {
        let bytes = self.encode_source(value)?;
        if bytes == self.raw {
            return Ok(Arc::clone(self));
        }
        Self::decode(self.path.clone(), bytes)
    }

    fn encode_source(&self, value: &str) -> Result<Vec<u8>> {
        let Storage::Utf8 { bom, .. } = self.storage else {
            bail!("DOCX 排版请在外部编辑器中修改。")
        };
        ensure!(
            value.len() + if bom { 3 } else { 0 } <= limit(self.format),
            "文稿超过当前版本的 {} MB 限制。",
            limit(self.format) >> 20
        );
        Ok(if bom {
            [b"\xef\xbb\xbf".as_slice(), value.as_bytes()].concat()
        } else {
            value.as_bytes().into()
        })
    }
    pub fn open_external(&self, prefer_pdf: bool) -> Result<()> {
        let pdf = self.path.with_extension("pdf");
        open::that_detached(
            if prefer_pdf && self.format == Format::Latex && pdf.is_file() {
                &pdf
            } else {
                &self.path
            },
        )?;
        Ok(())
    }

    pub fn select(
        self: &Arc<Self>,
        index: usize,
        range: Option<Range<usize>>,
    ) -> Result<Selection> {
        let block = self.blocks.get(index).context("请选择一个正文段落。")?;
        let range = range.unwrap_or(0..block.text.len());
        let text = block
            .text
            .get(range.clone())
            .filter(|s| !s.trim().is_empty())
            .context("请选择段落中的文字。")?;
        ensure!(text.chars().count() <= 9000, "选区不能超过 9000 个字符。");
        let mut slots = vec![None];
        let mut anchors = Vec::new();
        let mut position = 0;
        for part in &block.pieces {
            let end = position + part.text.len();
            let left = range.start.max(position);
            let right = range.end.min(end);
            if left < right {
                let slice = &part.text[left - position..right - position];
                if let Some((target, offset)) = part.origin {
                    ensure!(
                        !slice.contains(['⟦', '⟧']),
                        "选区包含保留的标记字符 ⟦ 或 ⟧。"
                    );
                    if slots.last().is_some_and(Option::is_some) {
                        anchors.push(Anchor {
                            text: "".into(),
                            kind: "格式边界",
                        });
                        slots.push(None);
                    }
                    let start = offset + left - position;
                    *slots.last_mut().unwrap() = Some(Slot {
                        target,
                        range: start..start + slice.len(),
                        text: slice.into(),
                    });
                } else {
                    ensure!(
                        left == position && right == end,
                        "请完整圈住引用或公式，或把它排除在选区外。"
                    );
                    anchors.push(Anchor {
                        text: part.text.clone(),
                        kind: part.guard,
                    });
                    slots.push(None);
                }
            }
            position = end;
        }
        ensure!(
            anchors.len() <= 120,
            "选区内格式边界太多，请只选要改的句子。"
        );
        ensure!(
            slots.iter().flatten().any(|s| !s.text.trim().is_empty()),
            "这里没有可写回的正文。"
        );
        Ok(Selection {
            document: Arc::clone(self),
            block: index,
            range,
            slots,
            anchors,
        })
    }

    pub(crate) fn pack(&self, edits: &[Edit]) -> Result<Vec<u8>> {
        match &self.storage {
            Storage::Docx(body) => crate::formats::docx::pack(&self.raw, body, edits),
            Storage::Utf8 { source, .. } => self.encode_source(&patch(
                source,
                &edits.iter().collect::<Vec<_>>(),
                |s| match self.format {
                    Format::Markdown => crate::formats::markdown::escape(s),
                    Format::Latex => crate::formats::latex::escape(s),
                    Format::Docx => unreachable!(),
                },
            )?),
        }
    }
}

pub(crate) fn limit(format: Format) -> usize {
    if format == Format::Docx {
        64 << 20
    } else {
        4 << 20
    }
}

pub(crate) fn canonical_path(path: &Path) -> Result<PathBuf> {
    // std::fs::canonicalize is useful to compare paths consistently. Keep the
    // verbatim Windows prefix internally rather than rebuilding path strings.
    Ok(path.canonicalize()?)
}

pub fn char_offset(text: &str, character: usize) -> usize {
    text.char_indices()
        .nth(character)
        .map_or(text.len(), |(i, _)| i)
}

#[derive(Clone, Debug)]
struct Slot {
    target: usize,
    range: Range<usize>,
    text: String,
}
#[derive(Clone, Debug)]
pub struct Anchor {
    pub text: String,
    pub kind: &'static str,
}
#[derive(Clone, Debug)]
pub struct Selection {
    pub document: Arc<Document>,
    pub block: usize,
    pub range: Range<usize>,
    slots: Vec<Option<Slot>>,
    pub anchors: Vec<Anchor>,
}

pub fn anchor(index: usize) -> String {
    format!("⟦{}⟧", index + 1)
}
static TOKENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"⟦[0-9]+⟧").unwrap());

impl Selection {
    pub fn text(&self) -> &str {
        &self.document.blocks[self.block].text[self.range.clone()]
    }
    pub fn encoded(&self) -> String {
        let mut result = String::new();
        for (i, slot) in self.slots.iter().enumerate() {
            if let Some(slot) = slot {
                result.push_str(&slot.text);
            }
            if i < self.anchors.len() {
                result.push_str(&anchor(i));
            }
        }
        result
    }
    pub fn propose(&self, answer: &str) -> Result<Proposal> {
        ensure!(answer.chars().count() <= 18_000, "建议太长，请缩小选区。");
        ensure!(
            TOKENS
                .find_iter(answer)
                .map(|m| m.as_str())
                .eq((0..self.anchors.len()).map(anchor)),
            "引用、公式和格式标记必须原样保留，并保持顺序。"
        );
        let mut edits = Vec::new();
        let mut after = String::new();
        for (i, (slot, value)) in self.slots.iter().zip(TOKENS.split(answer)).enumerate() {
            if let Some(slot) = slot {
                if value != slot.text {
                    ensure!(
                        !value
                            .chars()
                            .any(|c| c.is_control() || "⟦⟧\u{fffe}\u{ffff}".contains(c)),
                        "请只输入正文，不换行或引入新标记。"
                    );
                    edits.push(Edit {
                        target: slot.target,
                        range: slot.range.clone(),
                        before: slot.text.clone(),
                        after: value.into(),
                    });
                }
            } else {
                ensure!(
                    value.is_empty(),
                    "不能把文字插到两个受保护元素之间或选区以外。"
                );
            }
            after.push_str(value);
            if let Some(mark) = self.anchors.get(i) {
                after.push_str(&mark.text);
            }
        }
        ensure!(!edits.is_empty(), "建议与原文相同。");
        Ok(Proposal {
            selection: self.clone(),
            after,
            encoded: answer.into(),
            edits,
        })
    }
}

#[derive(Debug)]
pub struct Proposal {
    pub selection: Selection,
    pub after: String,
    pub encoded: String,
    pub(crate) edits: Vec<Edit>,
}
impl Proposal {
    pub fn before(&self) -> &str {
        self.selection.text()
    }

    /// Apply and reparse the edit in memory. Reject any unintended structural
    /// or textual change; never write the source or its project here.
    pub fn revised_document(&self) -> Result<Arc<Document>> {
        let sel = &self.selection;
        let original = &sel.document;
        let updated = Document::decode(original.path.clone(), original.pack(&self.edits)?)?;
        ensure!(
            original.blocks.len() == updated.blocks.len(),
            "建议会改变段落结构，未写入。请缩小选区。"
        );
        for (i, (a, b)) in original.blocks.iter().zip(&updated.blocks).enumerate() {
            let ok = if i == sel.block {
                b.text
                    == format!(
                        "{}{}{}",
                        &a.text[..sel.range.start],
                        self.after,
                        &a.text[sel.range.end..]
                    )
            } else {
                b.text == a.text
            };
            ensure!(
                ok && a.kind == b.kind && a.marker == b.marker,
                "建议影响了选区以外的结构或文字，未写入。请缩小选区。"
            );
        }
        Ok(updated)
    }
}
