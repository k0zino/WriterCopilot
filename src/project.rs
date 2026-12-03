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

/// A snapshot written before a change is committed to a manuscript.
#[derive(Clone, Debug)]
pub struct Backup {
    pub path: PathBuf,
    pub modified: SystemTime,
    pub size: u64,
}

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
    // Best effort: fsync the directory entry so a crash after the rename does
    // not lose the new file. Some filesystems do not support directory fsync.
    let _ = sync_parent(path);
    Ok(())
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn sync_parent(_: &Path) -> Result<()> {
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

    fn state_child(&self, suffix: impl AsRef<Path>) -> Result<PathBuf> {
        // Do not follow a project-controlled state directory or file outside the
        // chosen project, including when using memory as model context.
        let relative = Path::new(STATE).join(suffix);
        let mut path = self.root.clone();
        for component in relative.components() {
            let std::path::Component::Normal(name) = component else {
                anyhow::bail!("项目状态路径无效。");
            };
            path.push(name);
            match fs::symlink_metadata(&path) {
                Ok(meta) => ensure!(!meta.file_type().is_symlink(), "项目状态不能使用符号链接。"),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err).context("无法访问项目状态。"),
            }
        }
        Ok(path)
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
        let path = self.state_child("memory.md")?;
        if !path.is_file() {
            return Ok(String::new());
        }
        let text = read_limited(&path, MAX_NOTE * 4)?;
        note(&text)?;
        Ok(text)
    }
    pub fn save_memory(&self, text: &str) -> Result<()> {
        let text = note(text)?;
        let path = self.state_child("memory.md")?;
        fs::create_dir_all(self.state())?;
        atomically(&path, text.as_bytes(), None)
    }
    pub fn templates(&self) -> Result<BTreeMap<String, String>> {
        let path = self.state_child("templates.json")?;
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
        let path = self.state_child("templates.json")?;
        fs::create_dir_all(self.state())?;
        atomically(&path, &data, None)
    }
    pub fn skills(&self) -> Vec<String> {
        let mut results = Vec::new();
        if let Ok(skills) = self.state_child("skills")
            && let Ok(entries) = fs::read_dir(skills)
        {
            for entry in entries.filter_map(Result::ok) {
                if let Ok(label) = entry.file_name().into_string()
                    && name(&label).is_ok()
                    && self.skill_path(&label).is_ok_and(|p| p.is_file())
                {
                    results.push(label);
                }
            }
        }
        results.sort_unstable();
        results
    }
    fn skill_path(&self, label: &str) -> Result<PathBuf> {
        self.state_child(Path::new("skills").join(name(label)?).join("SKILL.md"))
    }

    pub fn skill(&self, label: &str) -> Result<String> {
        let text = read_limited(&self.skill_path(label)?, MAX_NOTE * 4)?;
        note(&text)?;
        Ok(text)
    }
    pub fn import_skill(&self, path: &Path) -> Result<String> {
        ensure!(
            path.file_name().is_some_and(|n| n == "SKILL.md") && path.is_file(),
            "请选择名为 SKILL.md 的文件。"
        );
        let text = read_limited(path, MAX_NOTE * 4)?;
        self.import_skill_text(&text, path.parent().and_then(|p| p.file_name()?.to_str()))
    }

    /// Imports only the selected UTF-8 snapshot; never follows skill references.
    pub fn import_skill_text(&self, text: &str, parent_name: Option<&str>) -> Result<String> {
        let text = note(text.trim_start_matches('\u{feff}'))?;
        let mut lines = text.lines();
        let declared = if lines.next() == Some("---") {
            lines
                .take_while(|line| line.trim() != "---")
                .find_map(|line| line.strip_prefix("name:"))
                .map(|s| s.trim().trim_matches(['\'', '"']))
        } else {
            None
        };
        let label = name(declared.or(parent_name).context("技能缺少名称。")?)?;
        let dest = self.skill_path(label)?;
        ensure!(!dest.exists(), "同名技能已在项目中。");
        let root = dest.parent().context("无法建立技能目录。")?;
        fs::create_dir_all(root)?;
        let mut file = NamedTempFile::new_in(root)?;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist_noclobber(&dest)
            .context("无法导入技能；同名技能可能已存在。")?;
        Ok(label.into())
    }
    fn backup_key(&self, document: &Path) -> String {
        let relative = document.strip_prefix(&self.root).unwrap_or(document);
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in relative.to_string_lossy().as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    fn backup_dir(&self, document: &Path) -> Result<PathBuf> {
        self.state_child(Path::new("backups").join(self.backup_key(document)))
    }

    /// Backups for this exact project-relative path, newest first. The path
    /// hash directory prevents two `chapter.md` files in different folders from
    /// restoring each other. Flat backups from older versions are shown as a
    /// fallback only when this manuscript has no path-scoped backups yet.
    pub fn backups_for(&self, document: &Path) -> Result<Vec<Backup>> {
        let exact = self.backup_dir(document)?;
        let mut backups = backups_in(&exact, document)?;
        if backups.is_empty() {
            backups = backups_in(&self.state_child("backups")?, document)?;
        }
        sort_backups(&mut backups);
        Ok(backups)
    }

    pub fn latest_backup(&self, document: &Path) -> Result<Option<Backup>> {
        Ok(self.backups_for(document)?.into_iter().next())
    }

    /// Replace a manuscript with a backup. The current file is checked against
    /// the caller's snapshot and is itself backed up before the atomic write,
    /// so a restore can be undone in the same way as a normal revision.
    pub fn restore_backup(&self, original: &Arc<Document>, backup: &Path) -> Result<Arc<Document>> {
        ensure!(
            original.path.starts_with(&self.root),
            "不写入项目目录以外的文件。"
        );
        ensure!(
            original.path.canonicalize()? == original.path,
            "文稿路径已变更，请重新载入。"
        );
        let backups = self
            .state_child("backups")?
            .canonicalize()
            .context("找不到备份目录。")?;
        let source = backup.canonicalize().context("找不到备份文件。")?;
        ensure!(
            source != backups && source.starts_with(&backups),
            "请选择当前项目备份目录中的文件。"
        );
        ensure!(
            fs::symlink_metadata(&source)?.file_type().is_file(),
            "备份文件必须是普通文件。"
        );
        ensure!(
            self.backups_for(&original.path)?
                .iter()
                .any(|backup| backup.path.canonicalize().is_ok_and(|path| path == source)),
            "这份备份不属于当前文稿，或文件已移动。"
        );
        let limit = crate::document::limit(original.format);
        let mut raw = Vec::new();
        File::open(&source)?
            .take(limit as u64 + 1)
            .read_to_end(&mut raw)?;
        ensure!(raw.len() <= limit, "备份超过当前文稿格式的大小限制。");
        if raw == original.raw {
            return Ok(Arc::clone(original));
        }
        let restored = Document::decode(original.path.clone(), raw.clone())?;
        ensure!(
            restored.format == original.format,
            "备份格式与当前文稿不一致。"
        );
        check_original(&original.path, &original.raw)?;
        self.backup(original)?;
        atomically(&original.path, &raw, Some(&original.raw))?;
        Ok(Document::load(&original.path)?)
    }

    pub fn apply(&self, proposal: &Proposal) -> Result<Arc<Document>> {
        self.commit(&proposal.selection.document, || proposal.revised_document())
    }
    pub fn save_source(&self, original: &Arc<Document>, source: &str) -> Result<Arc<Document>> {
        self.commit(original, || original.with_source(source))
    }
    fn backup(&self, original: &Arc<Document>) -> Result<PathBuf> {
        let backups = self.backup_dir(&original.path)?;
        fs::create_dir_all(&backups)?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let stem = backup_stem(&original.path);
        let extension = original
            .path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("txt");
        let mut backup = Builder::new()
            .prefix(&format!("{stem}-{stamp}-"))
            .suffix(&format!(".{extension}"))
            .tempfile_in(backups)?;
        backup.write_all(&original.raw)?;
        backup.as_file().sync_all()?;
        let (_, path) = backup.keep()?;
        let _ = sync_parent(&path);
        Ok(path)
    }
    fn commit(
        &self,
        original: &Arc<Document>,
        prepare: impl FnOnce() -> Result<Arc<Document>>,
    ) -> Result<Arc<Document>> {
        ensure!(
            original.path.starts_with(&self.root),
            "不写入项目目录以外的文件。"
        );
        ensure!(
            original.path.canonicalize()? == original.path,
            "文稿路径已变更，请重新载入。"
        );
        check_original(&original.path, &original.raw)?;
        let updated = prepare()?;
        if Arc::ptr_eq(&updated, original) || updated.raw == original.raw {
            return Ok(Arc::clone(original));
        }
        self.backup(original)?;
        atomically(&original.path, &updated.raw, Some(&original.raw))?;
        Ok(updated)
    }
}

fn backup_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("draft")
        .chars()
        .take(36)
        .collect()
}

fn backups_in(dir: &Path, document: &Path) -> Result<Vec<Backup>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let stem = backup_stem(document);
    let prefix = format!("{stem}-");
    let extension = document
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("txt")
        .to_ascii_lowercase();
    let mut backups = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !name.starts_with(&prefix)
            || !lower.ends_with(&format!(".{extension}"))
            || !name
                .as_bytes()
                .get(prefix.len())
                .is_some_and(u8::is_ascii_digit)
        {
            continue;
        }
        if !entry.file_type()?.is_file() {
            continue;
        }
        let metadata = entry.metadata()?;
        backups.push(Backup {
            path: entry.path(),
            modified: metadata.modified().unwrap_or(UNIX_EPOCH),
            size: metadata.len(),
        });
    }
    Ok(backups)
}

fn sort_backups(backups: &mut [Backup]) {
    backups.sort_unstable_by(|left, right| {
        right
            .modified
            .cmp(&left.modified)
            .then_with(|| right.path.cmp(&left.path))
    });
}
