use crate::document::{Block, Face, Kind, Piece};
use regex::Regex;
use std::sync::LazyLock;

static ENV: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\\(begin|end)\s*\{([^{}]+)\}").unwrap());
static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*\\(title|part|chapter|section|subsection|subsubsection|paragraph|subparagraph)\*?\s*",
    )
    .unwrap()
});
static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\\item(?:[ \t]+|$)").unwrap());
static MACRO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\\(?:[a-zA-Z@]+\*?|[^\r\n])").unwrap());
static STRUCTURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*\\(?:maketitle|input|include|bibliography|bibliographystyle|printbibliography|newpage|clearpage|tableofcontents)\b").unwrap()
});
static DEFINITIONS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*\\(?:def|gdef|xdef|edef|newcommand|renewcommand|providecommand|newenvironment|renewenvironment|catcode|let)\b").unwrap()
});
const PROSE: &[&str] = &[
    "abstract",
    "quote",
    "quotation",
    "itemize",
    "enumerate",
    "description",
];

fn close(text: &str, token: &str, pos: usize) -> Option<usize> {
    text[pos..]
        .match_indices(token)
        .map(|(i, _)| i + pos)
        .find(|&i| {
            text.as_bytes()[..i]
                .iter()
                .rev()
                .take_while(|&&c| c == b'\\')
                .count()
                % 2
                == 0
        })
}

fn group(text: &str, pos: usize, open: u8, end: u8) -> Option<usize> {
    let mut cursor = pos + 1;
    let mut depth = 1;
    let raw = text.as_bytes();
    while cursor < raw.len() {
        match raw[cursor] {
            b'\\' => cursor += 1,
            b'%' => {
                cursor += raw[cursor..]
                    .iter()
                    .position(|&b| b == b'\n' || b == b'\r')?;
                continue;
            }
            b if b == open => depth += 1,
            b if b == end => {
                depth -= 1;
                if depth == 0 {
                    return Some(cursor + 1);
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}

fn arguments(text: &str, start: usize) -> Option<(usize, Vec<(usize, usize)>)> {
    let mut at = start;
    let mut args = Vec::new();
    loop {
        let from = text[at..].trim_start_matches([' ', '\t']);
        let pos = text.len() - from.len();
        let stop = match from.as_bytes().first() {
            Some(b'[') => group(text, pos, b'[', b']')?,
            Some(b'{') => group(text, pos, b'{', b'}')?,
            _ => return Some((at, args)),
        };
        args.push((pos, stop));
        at = stop;
    }
}

fn atom(text: &str, i: usize, origin: usize, depth: usize) -> Option<(usize, Vec<Piece>)> {
    let tail = &text[i..];
    let ch = tail.chars().next()?;
    let fixed = |end, label: &str, reason| Some((end, vec![Piece::fixed(label, reason)]));
    let math = if tail.starts_with(r"\[") {
        Some((2, r"\]"))
    } else if tail.starts_with(r"\(") {
        Some((2, r"\)"))
    } else if tail.starts_with("$$") {
        Some((2, "$$"))
    } else if ch == '$' {
        Some((1, "$"))
    } else {
        None
    };
    if let Some((opening, ending)) = math {
        let end = close(text, ending, i + opening).map_or(text.len(), |j| j + ending.len());
        return fixed(end, &text[i..end].replace(['\r', '\n'], " "), "公式");
    }
    match ch {
        '\r' | '\n' | '\t' => {
            return fixed(
                i + if tail.starts_with("\r\n") { 2 } else { 1 },
                " ",
                "源文件换行",
            );
        }
        '%' => {
            return fixed(
                i + tail.find(['\n', '\r']).unwrap_or(tail.len()),
                "〔注释〕",
                "TeX 注释",
            );
        }
        '~' => return fixed(i + 1, "\u{a0}", "不可断行空格"),
        '{' => {
            return fixed(
                group(text, i, b'{', b'}').unwrap_or(text.len()),
                "〔TeX 分组〕",
                "TeX 分组",
            );
        }
        '}' | '^' | '_' | '&' | '#' => return fixed(i + 1, &tail[..1], "TeX 符号"),
        '\\' => {}
        _ => return None,
    }
    let Some(cmd) = MACRO.find(tail) else {
        return fixed(i + 1, "\\", "TeX 符号");
    };
    let name = cmd.as_str();
    let at = i + cmd.end();
    if let Some(c) = name
        .strip_prefix('\\')
        .filter(|s| s.len() == 1 && "{}%&#$_".contains(s))
    {
        return fixed(at, c, "TeX 转义");
    }
    if matches!(name, r"\verb" | r"\verb*")
        && let Some(ch) = text[at..].chars().next()
    {
        let end = text[at + ch.len_utf8()..]
            .find(ch)
            .map_or(text.len(), |j| at + 2 * ch.len_utf8() + j);
        return fixed(end, "〔代码〕", "行内代码");
    }
    let Some((end, args)) = arguments(text, at) else {
        return fixed(text.len(), "〔未结束的命令〕", "TeX 命令");
    };
    let face = match name {
        r"\textbf" => Face::Bold,
        r"\emph" | r"\textit" | r"\textsl" => Face::Italic,
        r"\texttt" => Face::Mono,
        _ => Face::Normal,
    };
    if face != Face::Normal
        && let [(start, stop)] = args.as_slice()
        && text.as_bytes()[*start] == b'{'
    {
        let parts = inline(
            &text[start + 1..stop - 1],
            origin + start + 1,
            face,
            depth + 1,
        );
        if !parts.is_empty() {
            return Some((end, parts));
        }
    }
    match &text[i..end] {
        r"\textbackslash{}" => return fixed(end, "\\", "TeX 转义"),
        r"\textasciitilde{}" => return fixed(end, "~", "TeX 转义"),
        r"\textasciicircum{}" => return fixed(end, "^", "TeX 转义"),
        _ => {}
    }
    if name == r"\\" {
        return fixed(end, " ", "TeX 换行");
    }
    let lower = name.to_ascii_lowercase();
    let label = if lower.contains("cite") {
        "引用"
    } else if lower.contains("ref") {
        "交叉引用"
    } else {
        name
    };
    let detail = if label != name {
        args.iter()
            .filter(|(a, _)| text.as_bytes()[*a] == b'{')
            .map(|(a, b)| &text[a + 1..b - 1])
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        String::new()
    };
    fixed(
        end,
        &format!(
            "〔{label}{}〕",
            if detail.is_empty() {
                detail
            } else {
                format!(" · {detail}")
            }
        ),
        "TeX 命令",
    )
}

fn inline(text: &str, origin: usize, face: Face, depth: usize) -> Vec<Piece> {
    if depth >= 12 {
        return vec![Piece::fixed(text, "复杂宏命令")];
    }
    let (mut cursor, mut literal) = (0, 0);
    let mut parts = Vec::new();
    while cursor < text.len() {
        if let Some((end, mut tokens)) = atom(text, cursor, origin, depth) {
            if cursor > literal {
                parts.push(Piece::literal(
                    &text[literal..cursor],
                    0,
                    origin + literal,
                    face,
                ));
            }
            parts.append(&mut tokens);
            cursor = end;
            literal = end;
        } else {
            cursor += text[cursor..].chars().next().unwrap().len_utf8();
        }
    }
    if literal < text.len() {
        parts.push(Piece::literal(&text[literal..], 0, origin + literal, face));
    }
    parts
}

fn boundary(line: &str) -> bool {
    let s = line.trim_start();
    s.is_empty()
        || s.starts_with(['%'])
        || s.starts_with("$$")
        || s.starts_with(r"\[")
        || ENV.is_match(line)
        || HEAD.is_match(line)
        || ITEM.is_match(line)
        || STRUCTURE.is_match(line)
        || DEFINITIONS.is_match(line)
}

pub fn parse(source: &str) -> Vec<Block> {
    let mut offset = 0;
    let lines: Vec<_> = source
        .split_inclusive('\n')
        .map(|line| {
            let start = offset;
            offset += line.len();
            (start, line.trim_end_matches(['\r', '\n']))
        })
        .collect();
    let mut preamble = lines.iter().any(|(_, line)| {
        ENV.captures(line)
            .is_some_and(|c| &c[1] == "begin" && &c[2] == "document")
    });
    let mut blocks = Vec::new();
    let mut i = 0;
    while let Some(&(offset, line)) = lines.get(i) {
        i += 1;
        if let Some(env) = ENV.captures(line) {
            let (action, name) = (&env[1], &env[2]);
            if name == "document" {
                if action == "end" {
                    break;
                }
                preamble = false;
            } else if !preamble && action == "begin" {
                if PROSE.contains(&name) {
                    if name == "abstract" {
                        blocks.push(Block::new(
                            Kind::Heading(2),
                            "",
                            vec![Piece::fixed("摘要", "摘要环境")],
                        ));
                    }
                } else {
                    let stop = format!(r"\end{{{name}}}");
                    let begin = format!(r"\begin{{{name}}}");
                    let mut nesting = 1usize;
                    let mut chunk = &line[env.get(0).unwrap().end()..];
                    loop {
                        let one = chunk.split('%').next().unwrap_or("");
                        nesting = (nesting + one.matches(&begin).count())
                            .saturating_sub(one.matches(&stop).count());
                        if nesting == 0 {
                            break;
                        }
                        let Some(&(_, next)) = lines.get(i) else {
                            break;
                        };
                        chunk = next;
                        i += 1;
                    }
                    blocks.push(Block::opaque(format!("〔TeX 环境 · {name}〕")));
                }
            }
            continue;
        }
        if let Some(head) = HEAD.captures(line) {
            if !preamble || &head[1] == "title" {
                if let Some((_, args)) = arguments(line, head.get(0).unwrap().end())
                    && let Some(&(start, end)) = args.last()
                    && line.as_bytes()[start] == b'{'
                {
                    let level = match &head[1] {
                        "title" | "part" | "chapter" => 1,
                        "section" => 2,
                        "subsection" => 3,
                        "subsubsection" => 4,
                        _ => 5,
                    };
                    blocks.push(Block::new(
                        Kind::Heading(level),
                        "",
                        inline(
                            &line[start + 1..end - 1],
                            offset + start + 1,
                            Face::Normal,
                            0,
                        ),
                    ));
                } else if !preamble {
                    while i < lines.len() && !boundary(lines[i].1) {
                        i += 1;
                    }
                    blocks.push(Block::opaque("〔TeX 标题〕"));
                }
            }
            continue;
        }
        let trimmed = line.trim_start();
        if preamble || trimmed.is_empty() || trimmed.starts_with('%') {
            continue;
        }
        if STRUCTURE.is_match(line) {
            blocks.push(Block::opaque("〔TeX 文档结构〕"));
            continue;
        }
        if DEFINITIONS.is_match(line) {
            while i < lines.len() && !boundary(lines[i].1) {
                i += 1;
            }
            blocks.push(Block::opaque("〔TeX 定义〕"));
            continue;
        }
        if let Some(stop) = trimmed
            .strip_prefix(r"\[")
            .map(|_| r"\]")
            .or_else(|| trimmed.strip_prefix("$$").map(|_| "$$"))
        {
            let mut rest = &trimmed[2..];
            while !rest.contains(stop) && i < lines.len() {
                rest = lines[i].1;
                i += 1;
            }
            blocks.push(Block::opaque("〔陈列公式〕"));
            continue;
        }
        let item = ITEM.find(line);
        let start = offset + item.map_or(0, |m| m.end());
        let mut end = offset + line.len();
        while i < lines.len() && !boundary(lines[i].1) {
            end = lines[i].0 + lines[i].1.len();
            i += 1;
        }
        let parts = inline(&source[start..end], start, Face::Normal, 0);
        if !parts.is_empty() {
            blocks.push(Block::new(
                if item.is_some() {
                    Kind::List
                } else {
                    Kind::Paragraph
                },
                if item.is_some() { "•" } else { "" },
                parts,
            ));
        }
    }
    blocks
}

pub fn escape(text: &str) -> String {
    let mut result = String::new();
    for c in text.chars() {
        match c {
            '\\' => result.push_str(r"\textbackslash{}"),
            '^' => result.push_str(r"\textasciicircum{}"),
            '~' => result.push_str(r"\textasciitilde{}"),
            '{' | '}' | '%' | '&' | '#' | '$' | '_' => {
                result.push('\\');
                result.push(c);
            }
            _ => result.push(c),
        }
    }
    result
}
