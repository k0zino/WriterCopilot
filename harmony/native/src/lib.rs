//! Node-API bridge for the native PC workbench. Single files use in-memory
//! snapshots; a picker-selected project can also use the core's backed-up writes.

#[cfg(target_env = "ohos")]
mod appearance;
#[cfg(target_env = "ohos")]
mod ark;
#[cfg(target_env = "ohos")]
mod jobs;
#[cfg(any(target_env = "ohos", all(test, target_os = "linux")))]
mod markdown_preview;
#[cfg(any(target_env = "ohos", all(test, target_os = "linux")))]
mod tex;
#[cfg(target_env = "ohos")]
mod workspace;

#[cfg(any(test, target_env = "ohos"))]
mod draft {
    use anyhow::{Context, Result, bail, ensure};
    use std::{
        fs::OpenOptions,
        io::Write,
        path::{Component, Path, PathBuf},
        sync::Arc,
    };
    use writercopilot::document::{Document, Format, Selection};

    pub fn select(
        doc: &Arc<Document>,
        block: usize,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Result<Selection> {
        let text = &doc.blocks.get(block).context("请选择一个正文段落。")?.text;
        let range = match (start, end) {
            (None, None) => None,
            (Some(a), Some(b)) if a < b => Some(utf16_byte(text, a)?..utf16_byte(text, b)?),
            _ => bail!("请选择段落中的文字。"),
        };
        doc.select(block, range)
    }

    fn utf16_byte(text: &str, target: u32) -> Result<usize> {
        let (mut units, target) = (0, target as usize);
        for (byte, ch) in text.char_indices() {
            if units == target {
                return Ok(byte);
            }
            units += ch.len_utf16();
            ensure!(units <= target, "选区不能截断一个 Unicode 字符。");
        }
        ensure!(units == target, "选区超出段落。请重新圈选。");
        Ok(text.len())
    }

    pub fn project_file(root: &Path, relative: &Path) -> Result<PathBuf> {
        ensure!(
            relative.components().next().is_some()
                && relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_))),
            "项目文稿名称不是有效相对路径。"
        );
        let joined = root.join(relative);
        let path = joined
            .canonicalize()
            .context("文稿已移动，或项目权限已失效。")?;
        ensure!(
            path == joined && path.is_file(),
            "请选择项目内不含符号链接的文稿。"
        );
        Ok(path)
    }

    pub fn save_new_file(doc: &Document, path: &Path) -> Result<()> {
        ensure!(
            Format::of(path) == Some(doc.format),
            "请使用与原稿相同的文稿格式。"
        );
        // No truncate or open-existing fallback, even if the picker allowed
        // choosing an existing file. create_new also refuses symlink targets.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .context("无法新建副本。请选择本地可写目录和未使用的文件名。")?;
        file.write_all(doc.bytes())
            .and_then(|()| file.sync_all())
            .context("副本未完整导出。若目录里出现未完成的文件，请删除后重试。")
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        #[test]
        fn utf16_selection_and_guarded_revision() -> Result<()> {
            let raw = "\u{feff}中文🙂原稿 $x$ 不改。\r\n";
            assert!(Document::read_from("../稿.md", raw.as_bytes()).is_err());
            let doc = Document::read_from("稿.md", raw.as_bytes())?;
            assert!(select(&doc, 0, Some(3), Some(6)).is_err()); // low surrogate
            assert!(select(&doc, 0, Some(2), Some(999)).is_err());
            let selection = select(&doc, 0, Some(2), Some(6))?;
            assert_eq!(selection.text(), "🙂原稿");
            let next = selection.propose("定稿")?.revised_document()?;
            assert_eq!(doc.bytes(), raw.as_bytes());
            assert_eq!(next.bytes(), "\u{feff}中文定稿 $x$ 不改。\r\n".as_bytes());
            assert!(select(&doc, 0, None, None)?.propose("删掉公式").is_err());
            Ok(())
        }

        #[test]
        fn export_keeps_source_and_existing_targets() -> Result<()> {
            let dir = tempfile::tempdir()?;
            let original = dir.path().join("稿.md");
            let copy = dir.path().join("稿-修订稿.md");
            fs::write(&original, "初稿\n")?;
            let doc = Document::load(&original)?;
            let next = select(&doc, 0, None, None)?
                .propose("定稿")?
                .revised_document()?;
            assert!(save_new_file(&next, &original).is_err());
            assert!(save_new_file(&next, &dir.path().join("稿.docx")).is_err());
            let empty = dir.path().join("空稿.md");
            fs::File::create(&empty)?;
            assert!(save_new_file(&next, &empty).is_err());
            assert_eq!(fs::metadata(&empty)?.len(), 0);
            save_new_file(&next, &copy)?;
            assert!(save_new_file(&doc, &copy).is_err());
            assert_eq!(fs::read_to_string(&copy)?, "定稿\n");
            assert_eq!(fs::read_to_string(&original)?, "初稿\n");
            Ok(())
        }

        #[test]
        fn workspace_paths_and_writes_keep_the_backup_and_refuse_stale_drafts() -> Result<()> {
            let dir = tempfile::tempdir()?;
            let (project, _) = writercopilot::project::Project::open(dir.path())?;
            let path = project.root.join("稿.md");
            let original = "\u{feff}初稿\r\n";
            fs::write(&path, original)?;
            assert!(project_file(&project.root, Path::new("../稿.md")).is_err());
            assert!(project_file(&project.root, &path).is_err());
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&path, project.root.join("链接.md"))?;
                assert!(project_file(&project.root, Path::new("链接.md")).is_err());
            }
            let doc = Document::load(&project_file(&project.root, Path::new("稿.md"))?)?;
            let source = "# 新标题\r\n\r\n正文。\r\n";
            let next = project.save_source(&doc, source)?;
            assert_eq!(next.source(), Some(source));
            assert_eq!(fs::read(&path)?, next.bytes());
            let backup = project.latest_backup(&path)?.context("no backup")?;
            assert_eq!(fs::read_to_string(backup.path)?, original);
            assert!(project.save_source(&doc, "不应写入").is_err());
            assert_eq!(fs::read(path)?, next.bytes());
            Ok(())
        }

        #[test]
        fn exported_docx_round_trips_after_multiple_revisions() -> Result<()> {
            let raw = include_bytes!("../../../examples/revision-sample.docx");
            let doc = Document::read_from("原稿.docx", raw.as_slice())?;
            let index = doc
                .blocks
                .iter()
                .position(|p| p.text.starts_with("A good revision"))
                .context("sample paragraph missing")?;
            let first = select(&doc, index, Some(2), Some(6))?
                .propose("careful")?
                .revised_document()?;
            let next = select(&first, index, Some(2), Some(9))?
                .propose("thoughtful")?
                .revised_document()?;
            let dir = tempfile::tempdir()?;
            let copy = dir.path().join("修订稿.docx");
            save_new_file(&next, &copy)?;
            let reopened = Document::load(&copy)?;
            let expected = doc.blocks[index].text.replacen("good", "thoughtful", 1);
            assert_eq!(reopened.blocks[index].text, expected);
            assert_eq!(doc.bytes(), raw);
            Ok(())
        }
    }
}
