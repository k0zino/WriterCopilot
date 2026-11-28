//! Shared project files and atomic, non-stale write-back.

use crate::document::{Document, Format, Proposal, canonical_path};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::{Builder, NamedTempFile};

pub const STATE: &str = ".writercopilot";
const MAX_NOTE: usize = 24_000;
const MAX_FILES: usize = 500;

pub(crate) fn read_limited(path: &Path, limit: usize) -> Result<String> {
    let mut text = String::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_string(&mut text)?;
    ensure!(
        text.len() <= limit && !text.contains('\0'),
        "{} 的内容过大或含有 NUL。",
        path.display()
    );
    Ok(text.trim_start_matches('\u{feff}').into())
}

fn check_original(path: &Path, expected: &[u8]) -> Result<()> {
    let mut data = Vec::new();
    File::open(path)?
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(
        data == expected,
        "原稿已在外部修改，请重新载入。未覆盖任何文件。"
    );
    Ok(())
}

pub(crate) fn atomically(path: &Path, data: &[u8], original: Option<&[u8]>) -> Result<()> {
    let mut tmp = NamedTempFile::new_in(path.parent().context("没有父目录。")?)?;
    if original.is_some() {
        tmp.as_file()
            .set_permissions(fs::metadata(path)?.permissions())?;
    }
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    if let Some(raw) = original {
        check_original(path, raw)?;
    }
    tmp.persist(path)
        .with_context(|| format!("无法写入 {}，请确认它未被其他编辑器锁定。", path.display()))?;
    Ok(())
}

fn note(text: &str) -> Result<&str> {
    ensure!(
        text.chars().count() <= MAX_NOTE && !text.contains('\0'),
        "文本最多 {MAX_NOTE} 个字符，不能包含 NUL。"
    );
    Ok(text)
}

fn name(text: &str) -> Result<&str> {
    let text = text.trim();
    ensure!(
        !text.is_empty()
            && !text.starts_with('.')
            && !text.ends_with('.')
            && text.chars().count() <= 60
            && !text
                .chars()
                .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)),
        "名称必须是 1–60 个字符，不能包含路径字符或首尾的点。"
    );
    Ok(text)
}

#[derive(Clone, Debug)]
pub struct Project {
    pub root: PathBuf,
}
impl Project {
    pub fn open(location: &Path) -> Result<(Self, Option<PathBuf>)> {
        let path = canonical_path(location)?;
        if path.is_dir() {
            return Ok((Self { root: path }, None));
        }
        ensure!(
            path.is_file() && Format::of(&path).is_some(),
            "请选择项目目录或 .md / .tex / .docx 文稿。"
        );
        let root = path
            .ancestors()
            .skip(1)
            .find(|p| p.join(STATE).is_dir())
            .or_else(|| path.parent())
            .context("无法找到项目目录。")?
            .into();
        Ok((Self { root }, Some(path)))
    }
    pub fn state(&self) -> PathBuf {
        self.root.join(STATE)
    }
    pub fn documents(&self) -> Vec<PathBuf> {
        fn visit(path: &Path, output: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(path) else {
                return;
            };
            let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
            entries.sort_by_cached_key(|e| e.file_name().to_string_lossy().to_lowercase());
            for entry in entries {
                if output.len() >= MAX_FILES {
                    return;
                }
                let name = entry.file_name();
                let label = name.to_string_lossy();
                if label.starts_with('.') || label.starts_with("~$") {
                    continue;
                }
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_dir()
                    && !matches!(
                        label.as_ref(),
                        "build" | "_build" | "node_modules" | "target"
                    )
                {
                    visit(&entry.path(), output);
                } else if ft.is_file() && Format::of(&entry.path()).is_some() {
                    output.push(entry.path());
                }
            }
        }
        let mut output = Vec::new();
        visit(&self.root, &mut output);
        output
    }
    pub fn memory(&self) -> Result<String> {
        let path = self.state().join("memory.md");
        if !path.is_file() {
            return Ok(String::new());
        }
        let text = read_limited(&path, MAX_NOTE * 4)?;
        note(&text)?;
        Ok(text)
    }
    pub fn save_memory(&self, text: &str) -> Result<()> {
        let text = note(text)?;
        fs::create_dir_all(self.state())?;
        atomically(&self.state().join("memory.md"), text.as_bytes(), None)
    }
    pub fn templates(&self) -> Result<BTreeMap<String, String>> {
        let path = self.state().join("templates.json");
        if !path.is_file() {
            return Ok(BTreeMap::new());
        }
        let map: BTreeMap<String, String> =
            serde_json::from_str(&read_limited(&path, 2 << 20)?).context("项目模板库无法读取。")?;
        for text in map.values() {
            note(text)?;
        }
        Ok(map)
    }
    pub fn save_template(&self, label: &str, prompt: &str) -> Result<()> {
        let label = name(label)?;
        let prompt = note(prompt.trim())?;
        ensure!(!prompt.is_empty(), "请先填写提示词。");
        let mut map = self.templates()?;
        ensure!(!map.contains_key(label), "同名模板已经存在，请换个名字。");
        map.insert(label.into(), prompt.into());
        let data = serde_json::to_vec_pretty(&map)?;
        ensure!(data.len() <= 2 << 20, "模板库已超过 2 MB。");
        fs::create_dir_all(self.state())?;
        atomically(&self.state().join("templates.json"), &data, None)
    }
    pub fn skills(&self) -> Vec<String> {
        let mut results = Vec::new();
        if let Ok(entries) = fs::read_dir(self.state().join("skills")) {
            for entry in entries.filter_map(Result::ok) {
                if entry.path().join("SKILL.md").is_file()
                    && let Ok(label) = entry.file_name().into_string()
                    && name(&label).is_ok()
                {
                    results.push(label);
                }
            }
        }
        results.sort_unstable();
        results
    }
    pub fn skill(&self, label: &str) -> Result<String> {
        let text = read_limited(
            &self
                .state()
                .join("skills")
                .join(name(label)?)
                .join("SKILL.md"),
            MAX_NOTE * 4,
        )?;
        note(&text)?;
        Ok(text)
    }
    pub fn import_skill(&self, path: &Path) -> Result<String> {
        ensure!(
            path.file_name().is_some_and(|n| n == "SKILL.md") && path.is_file(),
            "请选择名为 SKILL.md 的文件。"
        );
        let text = read_limited(path, MAX_NOTE * 4)?;
        note(&text)?;
        let mut lines = text.lines();
        let declared = if lines.next() == Some("---") {
            lines
                .take_while(|line| line.trim() != "---")
                .find_map(|line| line.strip_prefix("name:"))
                .map(|s| s.trim().trim_matches(['\'', '"']))
        } else {
            None
        };
        let label = name(
            declared
                .or_else(|| path.parent()?.file_name()?.to_str())
                .context("技能缺少名称。")?,
        )?;
        let root = self.state().join("skills").join(label);
        let dest = root.join("SKILL.md");
        ensure!(!dest.exists(), "同名技能已在项目中。");
        fs::create_dir_all(&root)?;
        atomically(&dest, text.as_bytes(), None)?;
        Ok(label.into())
    }
    pub fn apply(&self, proposal: &Proposal) -> Result<Arc<Document>> {
        let doc = &proposal.selection.document;
        self.commit(doc, doc.pack(&proposal.edits)?, Some(proposal))
    }
    pub fn save_source(&self, original: &Arc<Document>, source: &str) -> Result<Arc<Document>> {
        self.commit(original, original.encode_source(source)?, None)
    }
    fn commit(
        &self,
        original: &Arc<Document>,
        bytes: Vec<u8>,
        proposal: Option<&Proposal>,
    ) -> Result<Arc<Document>> {
        ensure!(
            original.path.starts_with(&self.root),
            "不写入项目目录以外的文件。"
        );
        check_original(&original.path, &original.raw)?;
        if bytes == original.raw {
            return Ok(Arc::clone(original));
        }
        let updated = Document::decode(original.path.clone(), bytes)?;
        if let Some(prop) = proposal {
            let sel = &prop.selection;
            ensure!(
                original.blocks.len() == updated.blocks.len(),
                "建议会改变段落结构，未写入。请缩小选区或使用排版页。"
            );
            for (i, (a, b)) in original.blocks.iter().zip(&updated.blocks).enumerate() {
                let ok = if i == sel.block {
                    b.text
                        == format!(
                            "{}{}{}",
                            &a.text[..sel.range.start],
                            prop.after,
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
        }
        let backups = self.state().join("backups");
        fs::create_dir_all(&backups)?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let stem: String = original
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("draft")
            .chars()
            .take(36)
            .collect();
        let extension = original
            .path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("txt");
        let mut backup = Builder::new()
            .prefix(&format!("{stem}-{stamp}-"))
            .suffix(&format!(".{extension}"))
            .tempfile_in(backups)?;
        backup.write_all(&original.raw)?;
        backup.as_file().sync_all()?;
        backup.keep()?;
        atomically(&original.path, &updated.raw, Some(&original.raw))?;
        Ok(updated)
    }
}
