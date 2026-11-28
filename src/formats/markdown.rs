use crate::document::{Block, Face, Kind, Piece};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use std::sync::LazyLock;

static CITATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]\r\n]*@[\p{L}\p{N}_][^\]\r\n]*\]").unwrap());

fn protect_citations(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut contiguous: Vec<Piece> = Vec::new();
    for piece in pieces {
        if let Some(last) = contiguous.last_mut()
            && let (Some((left_target, left)), Some((right_target, right))) =
                (last.origin, piece.origin)
            && left_target == right_target
            && left + last.text.len() == right
            && last.face == piece.face
        {
            last.text.push_str(&piece.text);
        } else {
            contiguous.push(piece);
        }
    }
    let mut result = Vec::new();
    for part in contiguous {
        if let Some((target, offset)) = part.origin
            && CITATION.is_match(&part.text)
        {
            let mut previous = 0;
            for citation in CITATION.find_iter(&part.text) {
                if citation.start() > previous {
                    result.push(Piece::literal(
                        &part.text[previous..citation.start()],
                        target,
                        offset + previous,
                        part.face,
                    ));
                }
                result.push(Piece::fixed(citation.as_str(), "引用"));
                previous = citation.end();
            }
            if previous < part.text.len() {
                result.push(Piece::literal(
                    &part.text[previous..],
                    target,
                    offset + previous,
                    part.face,
                ));
            }
        } else {
            result.push(part);
        }
    }
    result
}

pub fn parse(source: &str) -> Vec<Block> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut blocks = Vec::new();
    let mut pieces = Vec::new();
    let mut kind = Kind::Paragraph;
    let mut marker = String::new();
    let mut faces = Vec::new();
    let (mut quote, mut list, mut skip) = (0usize, 0usize, 0usize);
    let flush = |pieces: &mut Vec<Piece>, kind: &Kind, marker: &str, blocks: &mut Vec<Block>| {
        if !pieces.is_empty() {
            blocks.push(Block::new(
                kind.clone(),
                marker,
                protect_citations(std::mem::take(pieces)),
            ));
        }
    };
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        if skip > 0 {
            match event {
                Event::Start(_) => skip += 1,
                Event::End(_) => skip -= 1,
                _ => {}
            }
            continue;
        }
        let default_kind = || {
            if list > 0 {
                Kind::List
            } else if quote > 0 {
                Kind::Quote
            } else {
                Kind::Paragraph
            }
        };
        match event {
            Event::Start(Tag::BlockQuote(_)) => quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => quote = quote.saturating_sub(1),
            Event::Start(Tag::Item) => {
                flush(&mut pieces, &kind, &marker, &mut blocks);
                list += 1;
                kind = Kind::List;
                marker = "•".into();
            }
            Event::End(TagEnd::Item) => {
                flush(&mut pieces, &kind, &marker, &mut blocks);
                list = list.saturating_sub(1);
            }
            Event::Start(Tag::Paragraph) => {
                flush(&mut pieces, &kind, &marker, &mut blocks);
                kind = default_kind();
                marker = match kind {
                    Kind::List => "•",
                    Kind::Quote => "│",
                    _ => "",
                }
                .into();
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut pieces, &kind, &marker, &mut blocks);
                kind = Kind::Heading(level as u8);
                marker.clear();
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_)) => {
                flush(&mut pieces, &kind, &marker, &mut blocks)
            }
            Event::Start(
                tag @ (Tag::CodeBlock(_)
                | Tag::Table(_)
                | Tag::HtmlBlock
                | Tag::FootnoteDefinition(_)
                | Tag::MetadataBlock(_)
                | Tag::Image { .. }),
            ) => {
                let name = match tag {
                    Tag::CodeBlock(_) => "代码块",
                    Tag::Table(_) => "表格",
                    Tag::HtmlBlock => "HTML",
                    Tag::FootnoteDefinition(_) => "脚注定义",
                    Tag::MetadataBlock(_) => "文档元数据",
                    _ => "图片",
                };
                if matches!(tag, Tag::Image { .. }) {
                    pieces.push(Piece::fixed("〔图片〕", "图片"));
                } else {
                    flush(&mut pieces, &kind, &marker, &mut blocks);
                    blocks.push(Block::opaque(format!("〔{name}〕")));
                }
                skip = 1;
            }
            Event::Start(Tag::Strong) => faces.push(Face::Bold),
            Event::Start(Tag::Emphasis | Tag::Strikethrough) => faces.push(Face::Italic),
            Event::End(TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough) => {
                faces.pop();
            }
            Event::Text(text) => {
                let face = faces.last().copied().unwrap_or_default();
                let raw = &source[range.clone()];
                let escaped_start = source.as_bytes()[..range.start]
                    .iter()
                    .rev()
                    .take_while(|&&b| b == b'\\')
                    .count()
                    % 2
                    != 0;
                if raw == text.as_ref() && !escaped_start && !text.chars().any(char::is_control) {
                    pieces.push(Piece::literal(raw, 0, range.start, face));
                } else {
                    pieces.push(Piece::fixed(
                        text.replace(['\n', '\r', '\t'], " "),
                        "Markdown 转义或实体",
                    ));
                }
            }
            Event::InlineMath(s) => pieces.push(Piece::fixed(format!("${s}$"), "公式")),
            Event::DisplayMath(_) => pieces.push(Piece::fixed("〔陈列公式〕", "公式")),
            Event::Code(s) => pieces.push(Piece {
                face: Face::Mono,
                ..Piece::fixed(s.into_string(), "行内代码")
            }),
            Event::SoftBreak | Event::HardBreak => pieces.push(Piece::fixed(" ", "源文件换行")),
            Event::TaskListMarker(checked) => marker = if checked { "☑" } else { "☐" }.into(),
            Event::FootnoteReference(s) => {
                pieces.push(Piece::fixed(format!("〔脚注 · {s}〕"), "脚注"))
            }
            Event::Rule => {
                flush(&mut pieces, &kind, &marker, &mut blocks);
                blocks.push(Block::opaque("────────"));
            }
            Event::Html(_) | Event::InlineHtml(_) => pieces.push(Piece::fixed("〔HTML〕", "HTML")),
            _ => {}
        }
    }
    flush(&mut pieces, &kind, &marker, &mut blocks);
    blocks
}

pub fn escape(text: &str) -> String {
    let leading = text.trim_start_matches(' ');
    let marker = leading.starts_with(['-', '+', '=']);
    let digits = leading.bytes().take_while(|c| c.is_ascii_digit()).count();
    let punctuation = text.len() - leading.len() + digits;
    let mut result = String::new();
    for (i, c) in text.char_indices() {
        if "\\`*_{}[]<>#|~$&".contains(c)
            || i == punctuation && (marker || digits > 0 && matches!(c, '.' | ')'))
        {
            result.push('\\');
        }
        result.push(c);
    }
    result
}
