use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use rustix::fs::{CWD, OFlags, openat};
use std::{
    ffi::OsStr,
    fmt::{self, Write as _},
    fs::File,
    io::Read,
    os::fd::OwnedFd,
    path::{Component, Path},
};

const SOURCE_LIMIT: usize = 1024 * 1024;
const IMAGE_COUNT_LIMIT: usize = 24;
const IMAGE_BYTES_LIMIT: usize = 2 * 1024 * 1024;
const TOTAL_IMAGE_BYTES_LIMIT: usize = 6 * 1024 * 1024;
const IMAGE_PATH_LIMIT: usize = 1024;
const IMAGE_DEPTH_LIMIT: usize = 32;
const IMAGE_PIXEL_LIMIT: u32 = 8_000_000;
const TOTAL_IMAGE_PIXEL_LIMIT: u32 = 20_000_000;
const HTML_LIMIT: usize = 12 * 1024 * 1024;

const PAGE_START: &str = r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<style>
:root { color-scheme: light dark; }
body { padding: 0 16px; font: 16px/1.65 system-ui,sans-serif; overflow-wrap: anywhere; }
main { max-width: 54rem; margin: 1rem auto 2rem; }
img { max-width: 100%; height: auto; }
blockquote { border-inline-start: .22em solid GrayText; margin-inline: 0; padding-inline: 1em; }
pre { overflow: auto; padding: .8em; background: color-mix(in srgb, Canvas 92%, CanvasText); }
pre, code { font-family: ui-monospace, monospace; }
table { border-collapse: collapse; }
th, td { border: 1px solid GrayText; padding: .25em .55em; }
</style>"#;

pub(crate) struct Style<'a> {
    pub canvas: &'a str,
    pub ink: &'a str,
    pub dark: bool,
}

pub(crate) fn render(
    source: &str,
    document: &Path,
    project_root: Option<&Path>,
    style: Option<Style<'_>>,
) -> Result<String> {
    ensure!(
        source.len() <= SOURCE_LIMIT,
        "Markdown 超过 1 MiB，无法预览。"
    );
    let mut assets = Assets::new(document, project_root);
    let mut images = Vec::new();
    let mut image_open = false;
    let events = Parser::new_ext(
        source,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    )
    .filter_map(|event| match event {
        Event::Html(_)
        | Event::InlineHtml(_)
        | Event::Start(Tag::Link { .. })
        | Event::End(TagEnd::Link) => None,
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            // A denied image becomes its visible alt text. Nested images inside an image's
            // alt text never become HTML resources and must not trigger filesystem reads.
            let url = if image_open {
                None
            } else {
                assets.embed(&dest_url)
            };
            images.push(url.is_some());
            image_open |= url.is_some();
            url.map(|url| {
                Event::Start(Tag::Image {
                    link_type,
                    dest_url: url.into(),
                    title,
                    id,
                })
            })
        }
        Event::End(TagEnd::Image) => {
            if images.pop().unwrap_or(false) {
                image_open = false;
                Some(Event::End(TagEnd::Image))
            } else {
                None
            }
        }
        event => Some(event),
    });
    let mut page = PreviewHtml(String::from(PAGE_START));
    let color = |s: &str| {
        s.len() == 7 && s.starts_with('#') && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
    };
    if let Some(style) = style.filter(|style| color(style.canvas) && color(style.ink)) {
        let scheme = if style.dark { "dark" } else { "light" };
        write!(
            page.0,
            "<style>:root{{color-scheme:{scheme};background:{};color:{}}}</style>",
            style.canvas, style.ink
        )?;
    }
    page.0.push_str("</head><body><main>");
    html::write_html_fmt(&mut page, events)
        .and_then(|()| page.write_str("</main></body></html>"))
        .map_err(|_| anyhow::anyhow!("Markdown 内容过多，无法生成预览。"))?;
    Ok(page.0)
}

struct PreviewHtml(String);

impl fmt::Write for PreviewHtml {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() > HTML_LIMIT - self.0.len() {
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

struct Assets {
    location: Option<AssetLocation>,
    remaining: usize,
    remaining_pixels: u32,
    attempts: usize,
}

struct AssetLocation {
    root: OwnedFd,
    document_directory: Vec<std::ffi::OsString>,
}

impl AssetLocation {
    fn new(document: &Path, project_root: Option<&Path>) -> Option<Self> {
        if !document.is_absolute() || project_root.is_some_and(|root| !root.is_absolute()) {
            return None;
        }
        let directory = document.parent()?.canonicalize().ok()?;
        let root = match project_root {
            Some(root) => root.canonicalize().ok()?,
            None => directory.clone(),
        };
        // A picker-only document gets at most its own directory; a project document can
        // reference sibling directories, but only under the explicitly authorized root.
        let document_directory = directory
            .strip_prefix(&root)
            .ok()?
            .iter()
            .map(Into::into)
            .collect();
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut fd = openat(CWD, "/", flags, rustix::fs::Mode::empty()).ok()?;
        // Walk by descriptor rather than canonicalizing an untrusted asset path and reopening
        // it by name. Neither a final symlink nor a swapped intermediate symlink can escape.
        for component in root.components() {
            if let Component::Normal(component) = component {
                fd = openat(&fd, component, flags, rustix::fs::Mode::empty()).ok()?;
            }
        }
        Some(Self {
            root: fd,
            document_directory,
        })
    }

    fn open(&self, url: &str) -> Option<File> {
        let decoded = decode_image_path(url)?;
        let mut components: Vec<&OsStr> = self
            .document_directory
            .iter()
            .map(|part| part.as_os_str())
            .collect();
        for (depth, component) in Path::new(&decoded).components().enumerate() {
            if depth >= IMAGE_DEPTH_LIMIT {
                return None;
            }
            match component {
                Component::Normal(name) => components.push(name),
                Component::CurDir => (),
                Component::ParentDir => {
                    components.pop()?;
                }
                _ => return None,
            }
        }
        let (name, directories) = components.split_last()?;
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut current = None;
        for directory in directories {
            let next = openat(
                current.as_ref().unwrap_or(&self.root),
                *directory,
                flags,
                rustix::fs::Mode::empty(),
            )
            .ok()?;
            current = Some(next);
        }
        let fd = openat(
            current.as_ref().unwrap_or(&self.root),
            *name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            rustix::fs::Mode::empty(),
        )
        .ok()?;
        Some(File::from(fd))
    }
}

impl Assets {
    fn new(document: &Path, project_root: Option<&Path>) -> Self {
        Self {
            location: AssetLocation::new(document, project_root),
            remaining: TOTAL_IMAGE_BYTES_LIMIT,
            remaining_pixels: TOTAL_IMAGE_PIXEL_LIMIT,
            attempts: 0,
        }
    }

    fn embed(&mut self, url: &str) -> Option<String> {
        if self.attempts >= IMAGE_COUNT_LIMIT || self.remaining == 0 || self.remaining_pixels == 0 {
            return None;
        }
        self.attempts += 1;
        let file = self.location.as_ref()?.open(url)?;
        let metadata = file.metadata().ok()?;
        let limit = IMAGE_BYTES_LIMIT.min(self.remaining);
        if !metadata.is_file() || metadata.len() > limit as u64 {
            return None;
        }
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        let read = file.take(limit as u64 + 1).read_to_end(&mut bytes);
        // Count even failed/invalid reads so many bogus images cannot bypass the byte budget.
        self.remaining = self.remaining.saturating_sub(bytes.len());
        if read.is_err() || bytes.len() > limit {
            return None;
        }
        let (mime, width, height) = raster_dimensions(&bytes)?;
        let pixels = width.saturating_mul(height);
        if width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || pixels > IMAGE_PIXEL_LIMIT.min(self.remaining_pixels)
        {
            return None;
        }
        self.remaining_pixels -= pixels;
        Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
    }
}

fn decode_image_path(url: &str) -> Option<String> {
    if url.is_empty() || url.len() > IMAGE_PATH_LIMIT {
        return None;
    }
    let hex = |byte: u8| char::from(byte).to_digit(16).map(|digit| digit as u8);
    let mut bytes = url.bytes();
    let mut decoded = Vec::with_capacity(url.len());
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            hex(bytes.next()?)? << 4 | hex(bytes.next()?)?
        } else {
            byte
        };
        if byte.is_ascii_control() || matches!(byte, b':' | b'\\' | b'?' | b'#') {
            return None;
        }
        decoded.push(byte);
    }
    if decoded.first() == Some(&b'/') || decoded.last() == Some(&b'/') {
        return None;
    }
    String::from_utf8(decoded).ok()
}

fn raster_dimensions(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    if let Some(mut chunks) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") {
        let mut dimensions = None;
        while chunks.len() >= 12 {
            let length = u32::from_be_bytes(chunks[..4].try_into().ok()?) as usize;
            let data = chunks.get(8..8usize.checked_add(length)?)?;
            match &chunks[4..8] {
                b"IHDR" if dimensions.is_none() && length == 13 => {
                    let width = u32::from_be_bytes(data[..4].try_into().ok()?);
                    let height = u32::from_be_bytes(data[4..8].try_into().ok()?);
                    dimensions = Some(("image/png", width, height));
                }
                // Only static images; reject extra image headers and animation chunks.
                b"IHDR" | b"acTL" | b"fcTL" | b"fdAT" => return None,
                b"IEND" if length == 0 && chunks.len() == 12 => return dimensions,
                _ if dimensions.is_none() => return None,
                _ => (),
            }
            chunks = chunks.get(12usize.checked_add(length)?..)?;
        }
    } else if let Some(mut segments) = bytes.strip_prefix(b"\xff\xd8") {
        while let Some(marker) = segments.strip_prefix(b"\xff") {
            let code = *marker.first()?;
            segments = &marker[1..];
            if code == 0xff {
                segments = marker;
                continue;
            }
            if code == 0xda || code == 0xd9 {
                break;
            }
            let size = usize::from(u16::from_be_bytes(segments.get(..2)?.try_into().ok()?));
            if size < 2 {
                break;
            }
            let segment = segments.get(..size)?;
            if matches!(code, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                let height = u16::from_be_bytes(segment.get(3..5)?.try_into().ok()?);
                let width = u16::from_be_bytes(segment.get(5..7)?.try_into().ok()?);
                return Some(("image/jpeg", u32::from(width), u32::from(height)));
            }
            segments = &segments[size..];
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR42mNoAAAAggCB2kUIOwAAAABJRU5ErkJggg==";

    fn render(source: &str, document: &Path, project_root: Option<&Path>) -> Result<String> {
        super::render(source, document, project_root, None)
    }

    #[test]
    fn preview_style_accepts_only_validated_hex() -> Result<()> {
        let styled = |canvas| {
            super::render(
                "# Hi",
                Path::new(""),
                None,
                Some(Style {
                    canvas,
                    ink: "#FFFFFF",
                    dark: true,
                }),
            )
        };
        assert!(styled("#182422")?.contains("color-scheme:dark;background:#182422;color:#FFFFFF"));
        assert!(!styled("</style><script>")?.contains("<script>"));
        Ok(())
    }

    #[test]
    fn render_keeps_markdown_structure_but_not_html_or_link_targets() -> Result<()> {
        let source = "# 标题\n\n- item\n\n> quote\n\n```html\n<script>literal</script>\n```\n\n| A | B |\n|---|---|\n| x | y |\n\n<span onclick=\"evil()\">text</span> [remote](https://x.invalid) <file:///etc/passwd>\n\n<div>raw block</div>\n";
        let html = render(source, Path::new(""), None)?;
        for text in [
            "<h1>标题</h1>",
            "<ul>",
            "<blockquote>",
            "<pre><code",
            "<table>",
            "&lt;script&gt;literal&lt;/script&gt;",
            "text remote",
            "default-src 'none'",
        ] {
            assert!(html.contains(text), "missing {text}");
        }
        for forbidden in [
            "<div>",
            "<span",
            "<script",
            "onclick",
            "href=",
            "https://x.invalid",
        ] {
            assert!(!html.contains(forbidden), "found {forbidden}");
        }
        assert!(render(&"x".repeat(SOURCE_LIMIT + 1), Path::new(""), None).is_err());
        Ok(())
    }

    #[test]
    fn render_embeds_only_contained_local_raster_images() -> Result<()> {
        let outside = tempfile::tempdir()?;
        let project = outside.path().join("project");
        let notes = project.join("notes");
        fs::create_dir_all(&notes)?;
        let document = notes.join("document.md");
        let png = STANDARD.decode(PIXEL)?;
        fs::write(outside.path().join("secret.png"), &png)?;
        fs::write(project.join("图 表.png"), &png)?;
        fs::write(notes.join("local.png"), &png)?;
        fs::write(notes.join("fake.png"), "<svg onload='bad()'/>")?;
        symlink(
            outside.path().join("secret.png"),
            notes.join("file-link.png"),
        )?;
        symlink(outside.path(), notes.join("dir-link"))?;
        symlink(&project, notes.join("inside-link"))?;
        let source = "![shared](../图%20表.png) ![local](local.png) ![escape](../../secret.png) \
            ![encoded](%2e%2e/%2e%2e/secret.png) ![absolute](/secret.png) ![slash](%2fsecret.png) \
            ![protocol](//domain.invalid/secret.png) ![scheme](http://domain.invalid/secret.png) \
            ![file](file-link.png) ![directory](dir-link/secret.png) ![data](data:image/png;base64,Foo) \
            ![substitute](inside-link/notes/local.png) ![fake](fake.png) ![nested ![outside](dir-link/secret.png)](local.png)";
        let html = render(source, &document, Some(&project))?;
        assert!(
            !render(
                &format!(
                    "![absolute]({})",
                    outside.path().join("secret.png").display()
                ),
                &document,
                Some(&project),
            )?
            .contains("<img ")
        );
        assert!(
            !render(
                "![external](secret.png)",
                &notes.join("dir-link/document.md"),
                Some(&project),
            )?
            .contains("<img ")
        );
        assert_eq!(
            html.matches(&format!("src=\"data:image/png;base64,{PIXEL}\""))
                .count(),
            3
        );
        assert!(html.contains("alt=\"nested outside\""));
        assert!(html.contains(
            "escape encoded absolute slash protocol scheme file directory data substitute fake"
        ));
        assert_eq!(render(source, &document, None)?.matches("<img ").count(), 2);
        assert_eq!(
            render(source, &document, Some(&notes.join("dir-link/nowhere")))?
                .matches("<img ")
                .count(),
            0
        );
        assert_eq!(
            render(source, &document, Some(&outside.path().join("secret.png")))?
                .matches("<img ")
                .count(),
            0
        );
        Ok(())
    }

    #[test]
    fn render_accepts_static_jpeg_but_not_animated_png() -> Result<()> {
        const JPEG: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAAAP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AP//Z";
        let tmp = tempfile::tempdir()?;
        let document = tmp.path().join("document.md");
        fs::write(tmp.path().join("image.jpg"), STANDARD.decode(JPEG)?)?;
        let mut png = STANDARD.decode(PIXEL)?;
        png.splice(33..33, *b"\0\0\0\x08acTL\0\0\0\x01\0\0\0\0\xb4\x2d\xe9\xa0");
        fs::write(tmp.path().join("animated.png"), png)?;
        let html = render(
            "![static](image.jpg) ![animation](animated.png)",
            &document,
            None,
        )?;
        assert!(html.contains(&format!("src=\"data:image/jpeg;base64,{JPEG}\"")));
        assert!(!html.contains("src=\"data:image/png"));
        Ok(())
    }

    #[test]
    fn render_applies_attempt_byte_and_dimension_limits() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let document = tmp.path().join("document.md");
        let pixel = STANDARD.decode(PIXEL)?;
        fs::write(tmp.path().join("pixel.png"), &pixel)?;
        let over = "![missing](missing.png) ".repeat(IMAGE_COUNT_LIMIT) + "![pixel](pixel.png)";
        assert!(!render(&over, &document, None)?.contains("<img "));

        // A legal PNG ancillary chunk can consume most of the compressed byte budget.
        let chunk_size = IMAGE_BYTES_LIMIT - pixel.len() - 12;
        let mut large = pixel[..pixel.len() - 12].to_vec();
        large.extend_from_slice(&(chunk_size as u32).to_be_bytes());
        large.extend_from_slice(b"vpAg");
        large.resize(large.len() + chunk_size, 0);
        large.extend_from_slice(&0x87e64c5eu32.to_be_bytes());
        large.extend_from_slice(&pixel[pixel.len() - 12..]);
        fs::write(tmp.path().join("large.png"), &large)?;
        let mut huge = pixel.clone();
        huge[16..20].copy_from_slice(&5000u32.to_be_bytes());
        fs::write(tmp.path().join("huge.png"), huge)?;
        let source = "![huge](huge.png) ".to_string() + &"![large](large.png) ".repeat(8);
        assert_eq!(
            render(&source, &document, None)?.matches("<img ").count(),
            2
        );
        large.push(0);
        fs::write(tmp.path().join("over.png"), &large)?;
        assert!(!render("![over](over.png)", &document, None)?.contains("<img "));
        Ok(())
    }
}
