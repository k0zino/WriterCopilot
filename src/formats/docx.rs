use crate::document::{Block, Edit, Face, Kind, Piece, patch};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use roxmltree::{Document, Node};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{Cursor, Read, Write},
    ops::Range,
    sync::LazyLock,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAIN: &str = "word/document.xml";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
static OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^<(?:[^>"']|"[^"]*"|'[^']*')*>"#).unwrap());
static SPACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(\sxml:space\s*=\s*)(["'])(?:default|preserve)["']"#).unwrap());
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:heading|标题)\s*([1-9])$").unwrap());

#[derive(Debug)]
struct Leaf {
    text: String,
    start: usize,
    open_end: usize,
    close: usize,
    preserve: bool,
}
#[derive(Debug)]
pub struct Body {
    xml: String,
    leaves: Vec<Leaf>,
}

fn w(n: Node, local: &str) -> bool {
    n.has_tag_name((W, local))
}
fn val<'a, 'd>(n: Node<'a, 'd>) -> Option<&'a str> {
    n.attribute((W, "val"))
}
fn child<'a, 'd>(n: Node<'a, 'd>, local: &str) -> Option<Node<'a, 'd>> {
    n.children().find(|n| w(*n, local))
}
fn heading(label: &str) -> Option<u8> {
    if label.eq_ignore_ascii_case("title") || label == "标题" {
        return Some(1);
    }
    HEADING.captures(label.trim())?[1].parse().ok()
}
fn outline(n: Node) -> Option<u8> {
    val(n)?
        .parse::<u8>()
        .ok()
        .filter(|n| *n <= 9)
        .map(|n| if n == 9 { 0 } else { n + 1 })
}
fn styles(archive: &mut ZipArchive<Cursor<&[u8]>>) -> HashMap<String, u8> {
    let Ok(input) = archive.by_name("word/styles.xml") else {
        return HashMap::new();
    };
    let mut xml = String::new();
    if input.size() > 2 << 20 || input.take((2 << 20) + 1).read_to_string(&mut xml).is_err() {
        return HashMap::new();
    }
    let Ok(doc) = Document::parse(&xml) else {
        return HashMap::new();
    };
    let values: HashMap<_, _> = doc
        .root_element()
        .children()
        .filter(|n| w(*n, "style") && n.attribute((W, "type")) == Some("paragraph"))
        .filter_map(|styles| {
            let id = styles.attribute((W, "styleId"))?;
            let level = child(styles, "pPr")
                .and_then(|n| child(n, "outlineLvl"))
                .and_then(outline)
                .or_else(|| child(styles, "name").and_then(val).and_then(heading))
                .or_else(|| heading(id));
            Some((id, (level, child(styles, "basedOn").and_then(val))))
        })
        .collect();
    let mut resolved = HashMap::new();
    for &id in values.keys() {
        let mut seen = HashSet::new();
        let mut next = Some(id);
        while let Some(at) = next {
            if seen.len() >= 128 || !seen.insert(at) {
                break;
            }
            let (level, based_on) = values.get(at).copied().unwrap_or((heading(at), None));
            if let Some(level) = level {
                resolved.insert(id.to_owned(), level);
                break;
            }
            next = based_on;
        }
    }
    resolved
}

fn guards(n: Node) -> bool {
    n.tag_name().namespace() == Some(W)
        && matches!(
            n.tag_name().name(),
            "fldChar"
                | "fldSimple"
                | "instrText"
                | "ins"
                | "del"
                | "moveFrom"
                | "moveTo"
                | "sdt"
                | "customXml"
        )
}
fn object(n: Node) -> Option<&'static str> {
    match (n.tag_name().namespace(), n.tag_name().name()) {
        (Some(W), "drawing" | "pict" | "object") => Some("〔图形〕"),
        (Some(M), "oMath" | "oMathPara") => Some("〔公式〕"),
        _ => None,
    }
}

pub fn parse(raw: &[u8]) -> Result<(Vec<Block>, Body)> {
    let mut archive = ZipArchive::new(Cursor::new(raw)).context("DOCX 容器无法读取。")?;
    ensure!(archive.len() <= 10_000, "DOCX 包内容过大。");
    // Many Word-compatible tools use ZIP data descriptors; the archive's
    // aggregate size is then unavailable even though its directory has sizes.
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        total = total.saturating_add(entry.size());
        ensure!(total <= 200 << 20, "DOCX 包内容过大。");
        ensure!(
            !entry.encrypted()
                && !entry
                    .name()
                    .to_ascii_lowercase()
                    .starts_with("_xmlsignatures/"),
            "不修改已签名或加密的 DOCX。"
        );
    }
    let mut xml = String::new();
    let main = archive.by_name(MAIN).context("DOCX 缺少主正文。")?;
    ensure!(main.size() <= 12 << 20, "DOCX 正文 XML 超过 12 MB。");
    main.take((12 << 20) + 1)
        .read_to_string(&mut xml)
        .context("仅支持 UTF-8 DOCX 正文。")?;
    ensure!(xml.len() <= 12 << 20, "DOCX 正文 XML 超过 12 MB。");
    let styles = styles(&mut archive);
    let doc = Document::parse(&xml).context("无法读取 DOCX 的正文 XML。")?;
    let root = doc.root_element();
    ensure!(w(root, "document"), "此 WordprocessingML 格式暂不支持。");
    let body = child(root, "body").context("DOCX 缺少正文区域。")?;
    let mut blocks = Vec::new();
    let mut leaves = Vec::new();
    for para in body
        .descendants()
        .filter(|el| w(*el, "p") && !el.ancestors().skip(1).any(|a| w(a, "p")))
    {
        let properties = child(para, "pPr");
        let level = properties
            .and_then(|p| child(p, "outlineLvl"))
            .and_then(outline)
            .or_else(|| {
                let id = val(child(properties?, "pStyle")?)?;
                styles.get(id).copied().or_else(|| heading(id))
            })
            .unwrap_or(0);
        let numbered = properties.and_then(|p| child(p, "numPr")).is_some();
        let guarded = para.descendants().any(guards) || para.ancestors().any(guards);
        let kind = if level > 0 {
            Kind::Heading(level)
        } else if numbered {
            Kind::List
        } else {
            Kind::Paragraph
        };
        let mut pieces = Vec::new();
        for node in para.descendants().filter(|n| n.is_element() && *n != para) {
            if node
                .ancestors()
                .skip(1)
                .take_while(|n| *n != para)
                .any(|n| w(n, "p") || object(n).is_some())
            {
                continue;
            }
            if let Some(label) = object(node) {
                pieces.push(Piece::fixed(label, "Word 对象"));
            } else if let Some(mark) = [
                ("br", " ↵ "),
                ("cr", " ↵ "),
                ("tab", " ⇥ "),
                ("footnoteReference", "〔脚注〕"),
                ("endnoteReference", "〔尾注〕"),
            ]
            .iter()
            .find_map(|(name, label)| w(node, name).then_some(*label))
            {
                pieces.push(Piece::fixed(mark, "Word 标记"));
            } else if w(node, "t") && node.parent().is_some_and(|p| w(p, "r")) {
                let text: String = node
                    .children()
                    .filter(|n| n.is_text())
                    .filter_map(|n| n.text())
                    .collect();
                if text.is_empty() {
                    continue;
                }
                let range = node.range();
                let snippet = &xml[range.clone()];
                let (Some(end), Some(close)) = (OPEN.find(snippet), snippet.rfind("</")) else {
                    continue;
                };
                if guarded
                    || node.children().any(|n| n.is_element())
                    || text.chars().any(char::is_control)
                {
                    pieces.push(Piece::fixed(
                        text.replace(['\n', '\r', '\t'], " "),
                        "Word 字段、修订或控件",
                    ));
                    continue;
                }
                let prefs = node.parent().and_then(|r| child(r, "rPr"));
                let check = |s| {
                    prefs
                        .and_then(|p| child(p, s))
                        .is_some_and(|n| !matches!(val(n), Some("0" | "false" | "off")))
                };
                let face = if check("b") {
                    Face::Bold
                } else if check("i") {
                    Face::Italic
                } else {
                    Face::Normal
                };
                pieces.push(Piece::literal(&text, leaves.len(), 0, face));
                leaves.push(Leaf {
                    text,
                    start: range.start,
                    open_end: range.start + end.end(),
                    close: range.start + close,
                    preserve: node.attribute((XML, "space")) == Some("preserve"),
                });
            }
        }
        if !pieces.is_empty() {
            blocks.push(Block::new(kind, if numbered { "•" } else { "" }, pieces));
        }
    }
    Ok((blocks, Body { xml, leaves }))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn pack(raw: &[u8], body: &Body, edits: &[Edit]) -> Result<Vec<u8>> {
    let mut targets: BTreeMap<usize, Vec<&Edit>> = BTreeMap::new();
    for edit in edits {
        targets.entry(edit.target).or_default().push(edit);
    }
    let mut xml = String::with_capacity(body.xml.len());
    let mut from = 0;
    for (target, changes) in targets {
        let leaf = &body.leaves[target];
        let value = patch(&leaf.text, &changes, str::to_owned)?;
        let opening = &body.xml[Range {
            start: leaf.start,
            end: leaf.open_end,
        }];
        xml.push_str(&body.xml[from..leaf.start]);
        if !leaf.preserve
            && (value.starts_with(char::is_whitespace) || value.ends_with(char::is_whitespace))
        {
            if SPACE.is_match(opening) {
                xml.push_str(&SPACE.replace(opening, "${1}\"preserve\""));
            } else {
                xml.push_str(&opening[..opening.len() - 1]);
                xml.push_str(" xml:space=\"preserve\">");
            }
        } else {
            xml.push_str(opening);
        }
        xml.push_str(&escape(&value));
        from = leaf.close;
    }
    xml.push_str(&body.xml[from..]);
    let mut original = ZipArchive::new(Cursor::new(raw))?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer.set_raw_comment(original.comment().into());
    for i in 0..original.len() {
        let file = original.by_index(i)?;
        if file.name() == MAIN {
            writer.start_file(
                MAIN,
                SimpleFileOptions::default().compression_method(file.compression()),
            )?;
            writer.write_all(xml.as_bytes())?;
        } else {
            writer.raw_copy_file(file)?;
        }
    }
    Ok(writer.finish()?.into_inner())
}
