use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::TempDir;
use writercopilot::{
    document::{Document, Kind},
    model::{RevisionContext, messages},
    palette::{Rgb, SYSTEM, Store},
    project::Project,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

fn work() -> (TempDir, Project) {
    let temp = tempfile::tempdir().unwrap();
    let (project, _) = Project::open(temp.path()).unwrap();
    (temp, project)
}
fn document(root: &Path, name: &str, raw: impl AsRef<[u8]>) -> Arc<Document> {
    let path = root.join(name);
    fs::write(&path, raw).unwrap();
    Document::load(&path).unwrap()
}

#[test]
fn unicode_range_is_scoped_and_review_does_not_write() {
    let (temp, project) = work();
    let raw = "# 标题\n\n这里是🙂前缀。初稿一句。保留最后一句。\n\n- 项目条目\n";
    let doc = document(temp.path(), "稿件.md", raw);
    assert_eq!(doc.blocks[0].kind, Kind::Heading(1));
    assert_eq!(doc.blocks[2].kind, Kind::List);
    let start = doc.blocks[1].text.find("初稿一句。").unwrap();
    let proposal = doc
        .select(1, Some(start..start + "初稿一句。".len()))
        .unwrap()
        .propose("文章更简洁。")
        .unwrap();
    assert_eq!(proposal.before(), "初稿一句。");
    assert_eq!(fs::read_to_string(&doc.path).unwrap(), raw);
    let updated = project.apply(&proposal).unwrap();
    assert_eq!(
        fs::read_to_string(&updated.path).unwrap(),
        raw.replace("初稿一句。", "文章更简洁。")
    );
    let backup = project.latest_backup(&doc.path).unwrap().unwrap();
    assert_eq!(fs::read_to_string(backup.path).unwrap(), raw);
}

#[test]
fn text_write_preserves_markdown_syntax_and_line_endings() {
    let (temp, project) = work();
    let raw = "\u{feff}# Title\r\n\r\n- The **main finding** came from\r\n  [a paper](https://example.test/?ref=one).\r\n";
    let doc = document(temp.path(), "styles.md", raw);
    let block = doc.select(1, None).unwrap();
    assert!(block.encoded().contains('⟦'));
    let update = project
        .apply(
            &block
                .propose(&block.encoded().replace("main finding", "key result"))
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(&update.path).unwrap(),
        raw.replace("main finding", "key result")
    );
}

#[test]
fn markdown_replacement_is_literal() {
    let (temp, p) = work();
    let doc = document(temp.path(), "literal.md", "Old content.\n");
    let new = p
        .apply(
            &doc.select(0, None)
                .unwrap()
                .propose("# Text *plus* [reference]")
                .unwrap(),
        )
        .unwrap();
    assert_eq!(new.blocks[0].kind, Kind::Paragraph);
    assert_eq!(new.blocks[0].text, "# Text *plus* [reference]");
    assert!(new.source().unwrap().starts_with(r"\# Text"));
}

#[test]
fn markdown_literal_replacement_cannot_create_a_blockquote() {
    let (temp, p) = work();
    let doc = document(temp.path(), "quote.md", "Plain paragraph.\n");
    let updated = p
        .apply(
            &doc.select(0, None)
                .unwrap()
                .propose("> not a quote")
                .unwrap(),
        )
        .unwrap();
    assert_eq!(updated.blocks[0].kind, Kind::Paragraph);
    assert_eq!(updated.source().unwrap(), "\\> not a quote\n");
}

#[test]
fn markdown_pandoc_citations_are_anchors() {
    let (temp, p) = work();
    let doc = document(
        temp.path(),
        "citations.md",
        "We follow [@author2023; @other2024].\n",
    );
    let sel = doc.select(0, None).unwrap();
    assert_eq!(sel.encoded(), "We follow ⟦1⟧.");
    let doc = p.apply(&sel.propose("We cite ⟦1⟧.").unwrap()).unwrap();
    assert_eq!(
        doc.source().unwrap(),
        "We cite [@author2023; @other2024].\n"
    );
}

#[test]
fn markdown_edits_do_not_promote_a_paragraph_to_a_list() {
    let (temp, p) = work();
    let doc = document(temp.path(), "paragraph.md", "Number) point.\n");
    let proposal = doc.select(0, Some(0..6)).unwrap().propose("1").unwrap();
    assert!(p.apply(&proposal).is_err());
    assert_eq!(fs::read_to_string(&doc.path).unwrap(), "Number) point.\n");
}

#[test]
fn latex_protects_macros_inline_math_and_environment() {
    let (temp, project) = work();
    let raw = concat!(
        "\\documentclass{article}\n\\begin{document}\n\\section{Title}\\label{sec:t}\n",
        "We measured $x^2$ following \\cite{ref}.\n\n\\begin{equation}\nx=y\n\\end{equation}\n\\end{document}\n"
    );
    let doc = document(temp.path(), "paper.tex", raw);
    assert_eq!(doc.blocks[0].kind, Kind::Heading(2));
    assert!(doc.select(2, None).is_err());
    let p = doc.select(1, None).unwrap();
    assert!(p.propose("We measured it.").is_err());
    assert!(p.propose("⟦2⟧ then ⟦1⟧").is_err());
    let updated = project
        .apply(&p.propose("We estimated ⟦1⟧ following ⟦2⟧.").unwrap())
        .unwrap();
    assert_eq!(
        updated.source().unwrap(),
        raw.replace("measured", "estimated")
    );
}

#[test]
fn latex_escapes_literal_special_characters_and_guards_boundaries() {
    let (temp, p) = work();
    let doc = document(temp.path(), "esc.tex", "Plain text.\n");
    let edited = p
        .apply(
            &doc.select(0, None)
                .unwrap()
                .propose("Up 12% & stable.")
                .unwrap(),
        )
        .unwrap();
    assert_eq!(edited.source().unwrap(), "Up 12\\% \\& stable.\n");
    let doc = document(temp.path(), "border.tex", "Use \\LaTeX today.\n");
    let proposal = doc.select(0, None).unwrap().propose("Use ⟦1⟧now.").unwrap();
    assert!(p.apply(&proposal).is_err());
    assert_eq!(doc.source().unwrap(), "Use \\LaTeX today.\n");
}

const NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
fn word_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="{NS}" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:w14="urn:test" mc:Ignorable="w14"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    )
}
fn package(xml: &str, styles: &str) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, payload) in [
        ("word/document.xml", xml.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/media/image", b"\x00\xffunchanged".as_slice()),
    ] {
        writer.start_file(name, opt).unwrap();
        writer.write_all(payload).unwrap();
    }
    writer.set_comment("keep this comment");
    writer.finish().unwrap().into_inner()
}
fn content(zip: &mut ZipArchive<Cursor<Vec<u8>>>, name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
    bytes
}

#[test]
fn word_rewrites_only_selected_text_in_a_run_and_keeps_other_package_parts() {
    let (temp, p) = work();
    let xml = word_xml(
        r#"<w:p><w:pPr><w:pStyle w:val="Child"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>Old &amp; title</w:t></w:r></w:p><w:p><w:r><w:t>Keep this.</w:t></w:r></w:p>"#,
    );
    let styles = format!(
        r#"<w:styles xmlns:w="{NS}"><w:style w:type="paragraph" w:styleId="1"><w:name w:val="标题 2"/></w:style><w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="1"/></w:style></w:styles>"#
    );
    let raw = package(&xml, &styles);
    let doc = document(temp.path(), "doc.docx", &raw);
    assert_eq!(doc.blocks[0].kind, Kind::Heading(2));
    let changed = p
        .apply(
            &doc.select(0, Some(0..3))
                .unwrap()
                .propose("New <claim>")
                .unwrap(),
        )
        .unwrap();
    assert_eq!(changed.blocks[0].text, "New <claim> & title");
    let mut after = ZipArchive::new(Cursor::new(fs::read(&doc.path).unwrap())).unwrap();
    let mut before = ZipArchive::new(Cursor::new(raw)).unwrap();
    assert_eq!(before.comment(), after.comment());
    assert_eq!(
        &content(&mut after, "word/document.xml"),
        xml.replace("Old &amp; title", "New &lt;claim&gt; &amp; title")
            .as_bytes()
    );
    for name in ["word/styles.xml", "word/media/image"] {
        assert_eq!(content(&mut before, name), content(&mut after, name));
    }
}

#[test]
fn word_style_boundary_space_and_fields() {
    let (temp, p) = work();
    let xml = word_xml(
        "<w:p><w:r><w:t xml:space='default'>Some</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t> wording.</w:t></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType='begin'/><w:t>3</w:t></w:r></w:p>",
    );
    let doc = document(temp.path(), "runs.docx", package(&xml, ""));
    assert!(doc.select(1, None).is_err());
    let sel = doc.select(0, None).unwrap();
    assert_eq!(sel.encoded(), "Some⟦1⟧ wording.");
    p.apply(&sel.propose(" Revised⟦1⟧ wording.").unwrap())
        .unwrap();
    let mut zip = ZipArchive::new(Cursor::new(fs::read(&doc.path).unwrap())).unwrap();
    assert_eq!(
        content(&mut zip, "word/document.xml"),
        xml.replace(
            "xml:space='default'>Some",
            "xml:space=\"preserve\"> Revised"
        )
        .as_bytes()
    );
}

#[test]
fn shipped_word_sample_can_be_revised_and_reopened() {
    let (temp, project) = work();
    let doc = document(
        temp.path(),
        "sample.docx",
        include_bytes!("../examples/revision-sample.docx"),
    );
    let phrase = "A good revision";
    let index = doc
        .blocks
        .iter()
        .position(|p| p.text.starts_with(phrase))
        .unwrap();
    let revision = doc
        .select(index, Some(0..phrase.len()))
        .unwrap()
        .propose("A careful revision")
        .unwrap();
    project.apply(&revision).unwrap();
    let reopened = Document::load(&doc.path).unwrap();
    assert_eq!(
        reopened.blocks[index].text,
        doc.blocks[index]
            .text
            .replacen(phrase, "A careful revision", 1)
    );
    assert_eq!(reopened.blocks[0].kind, Kind::Heading(1));
}

#[test]
fn backups_are_listed_and_can_be_restored_safely() {
    let (temp, project) = work();
    let raw = "# Title\n\nOld sentence.\n";
    let doc = document(temp.path(), "backup.md", raw);
    let updated = project
        .apply(
            &doc.select(1, None)
                .unwrap()
                .propose("New sentence.")
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(&updated.path).unwrap(),
        raw.replace("Old sentence.", "New sentence.")
    );

    let backups = project.backups_for(&doc.path).unwrap();
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read_to_string(&backups[0].path).unwrap(), raw);

    let restored = project.restore_backup(&updated, &backups[0].path).unwrap();
    assert_eq!(fs::read_to_string(&restored.path).unwrap(), raw);
    assert!(project.restore_backup(&updated, &backups[0].path).is_err());

    // Restoring first snapshots the current file, so the restore itself is undoable.
    let latest = project.latest_backup(&doc.path).unwrap().unwrap();
    assert_eq!(
        fs::read_to_string(&latest.path).unwrap(),
        raw.replace("Old sentence.", "New sentence.")
    );
}

#[test]
fn backup_listing_ignores_other_files_and_formats() {
    let (temp, project) = work();
    let doc = document(temp.path(), "filter.md", "Text.\n");
    project
        .apply(&doc.select(0, None).unwrap().propose("Changed.").unwrap())
        .unwrap();
    let backups = project.state().join("backups");
    fs::write(backups.join("filter-1234-extra.tex"), "not this one").unwrap();
    fs::write(backups.join("another-1234-extra.md"), "not this one").unwrap();
    let found = project.backups_for(&doc.path).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].path.to_string_lossy().contains("filter-"));
}

#[test]
fn same_stem_manuscripts_keep_separate_backup_histories() {
    let (temp, project) = work();
    fs::create_dir(temp.path().join("卷一")).unwrap();
    fs::create_dir(temp.path().join("卷二")).unwrap();
    let first = document(temp.path(), "卷一/第一章.md", "First.\n");
    let second = document(temp.path(), "卷二/第一章.md", "Second.\n");
    project
        .apply(
            &first
                .select(0, None)
                .unwrap()
                .propose("First changed.")
                .unwrap(),
        )
        .unwrap();
    project
        .apply(
            &second
                .select(0, None)
                .unwrap()
                .propose("Second changed.")
                .unwrap(),
        )
        .unwrap();
    let first_backups = project.backups_for(&first.path).unwrap();
    let second_backups = project.backups_for(&second.path).unwrap();
    assert_eq!(first_backups.len(), 1);
    assert_eq!(second_backups.len(), 1);
    assert_ne!(first_backups[0].path, second_backups[0].path);
    assert_eq!(
        fs::read_to_string(&first_backups[0].path).unwrap(),
        "First.\n"
    );
    assert_eq!(
        fs::read_to_string(&second_backups[0].path).unwrap(),
        "Second.\n"
    );
}

#[test]
fn legacy_flat_backup_is_still_restorable() {
    let (temp, project) = work();
    let doc = document(temp.path(), "legacy.md", "Current.\n");
    let backups = project.state().join("backups");
    fs::create_dir_all(&backups).unwrap();
    let legacy = backups.join("legacy-1234-legacy.md");
    fs::write(&legacy, "Older version.\n").unwrap();
    let found = project.backups_for(&doc.path).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, legacy);
    let restored = project.restore_backup(&doc, &legacy).unwrap();
    assert_eq!(
        fs::read_to_string(&restored.path).unwrap(),
        "Older version.\n"
    );
}

#[cfg(unix)]
#[test]
fn backup_listing_and_restore_reject_symlinks() {
    let (temp, project) = work();
    let doc = document(temp.path(), "symlink.md", "Text.\n");
    project
        .apply(&doc.select(0, None).unwrap().propose("Changed.").unwrap())
        .unwrap();
    let backups = project.state().join("backups");
    let outside = temp.path().join("outside.md");
    fs::write(&outside, "Not a project backup.\n").unwrap();
    let link = backups.join("symlink-1234-link.md");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    assert!(
        project
            .backups_for(&doc.path)
            .unwrap()
            .iter()
            .all(|backup| backup.path != link)
    );
    assert!(project.restore_backup(&doc, &link).is_err());
}

#[test]
fn file_modified_outside_workbench_is_not_overwritten() {
    let (temp, p) = work();
    let doc = document(temp.path(), "stale.md", "Old.\n");
    let proposal = doc
        .select(0, None)
        .unwrap()
        .propose("A new sentence.")
        .unwrap();
    fs::write(&doc.path, "External update.\n").unwrap();
    assert!(
        p.apply(&proposal)
            .unwrap_err()
            .to_string()
            .contains("外部修改")
    );
    assert!(!p.state().join("backups").exists());
}

#[test]
fn no_hidden_context_in_isolated_revisions() {
    let (temp, project) = work();
    let d = document(
        temp.path(),
        "paper.md",
        "Nearby reference.\n\nTarget paragraph.\n",
    );
    project.save_memory("PRIVATE_PROJECT_MEMORY").unwrap();
    project
        .save_template("论文润色", "EXPLICIT_TEMPLATE")
        .unwrap();
    let skill = temp.path().join("SKILL.md");
    fs::write(&skill, "---\nname: editor\n---\nEXPLICIT_SKILL\n").unwrap();
    let name = project.import_skill(&skill).unwrap();
    fs::remove_file(&skill).unwrap();
    assert_eq!(project.skills(), vec![name.clone()]);
    let sel = d.select(1, Some(0..6)).unwrap();
    let isolated = messages(
        &sel,
        "清楚一点",
        &project,
        &RevisionContext {
            isolated: true,
            template: "论文润色".into(),
            skill: name,
        },
    )
    .unwrap();
    let sent = isolated[1]["content"].as_str().unwrap();
    assert!(
        !sent.contains("PRIVATE_PROJECT_MEMORY")
            && !sent.contains("Nearby reference")
            && !sent.contains("paragraph.")
    );
    assert!(sent.contains("EXPLICIT_TEMPLATE") && sent.contains("EXPLICIT_SKILL"));
    let project_ctx = messages(
        &sel,
        "",
        &project,
        &RevisionContext {
            isolated: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        project_ctx[1]["content"]
            .as_str()
            .unwrap()
            .contains("PRIVATE_PROJECT_MEMORY")
    );
}

#[test]
fn layout_is_saved_separately() {
    let (temp, project) = work();
    let doc = document(temp.path(), "layout.md", "# Title\n");
    let updated = project.save_source(&doc, "## Title\n").unwrap();
    assert_eq!(updated.blocks[0].kind, Kind::Heading(2));
    assert!(project.save_source(&doc, "### Title\n").is_err());
}

#[test]
fn presets_persist_and_system_resets() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store {
        dir: dir.path().to_owned(),
    };
    assert_eq!(store.chosen(), SYSTEM);
    store.choose("fjord").unwrap();
    let opened_again = Store {
        dir: store.dir.clone(),
    };
    assert!(opened_again.current().unwrap().dark);
    opened_again.choose(SYSTEM).unwrap();
    assert!(store.current().is_none());
    assert!(store.choose("does-not-exist").is_err());
}

#[test]
fn import_ptyxis_light_and_dark_variants() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store {
        dir: dir.path().join("config"),
    };
    let sample = dir.path().join("test.palette");
    fs::write(&sample, "[Palette]\nName=Test Studio\nColor1=#ee4455\nColor2=#01aa52\nColor4=#4455bb\n[Light]\nBackground=#ffffff\nForeground=#000000\n[Dark]\nBackground=#202020\nForeground=#eeeeee\n").unwrap();
    let imported = store.import(&sample).unwrap();
    assert_eq!(imported.len(), 2);
    assert_eq!(imported[0].canvas, Rgb(255, 255, 255));
    assert_eq!(imported[1].canvas, Rgb(32, 32, 32));
    assert!(!imported[0].dark && imported[1].dark);
    store.choose(&imported[1].id).unwrap();
    fs::remove_file(sample).unwrap();
    assert_eq!(store.current().unwrap().id, imported[1].id);
}

#[test]
fn imported_palette_rejects_unreadable_or_unsafe_color_strings() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store {
        dir: dir.path().join("config"),
    };
    let path = PathBuf::from(dir.path()).join("test.palette");
    fs::write(&path, "[Palette]\nName=Test\nBackground=#212121\nForeground=#212121\nColor1=#aabbcc\nColor2=#aabbcc\nColor4=#aabbcc\n").unwrap();
    assert!(store.import(&path).is_err());
    assert!(!store.dir.exists());
    fs::write(&path, "[Palette]\nName=Test\nBackground=#ffffff; background: url(\"x\")\nForeground=#000000\nColor1=#aabbcc\nColor2=#aabbcc\nColor4=#aabbcc\n").unwrap();
    assert!(store.import(&path).is_err());
}
