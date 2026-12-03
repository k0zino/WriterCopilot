//! Local, opt-in TeX/PDF preview. The editor never runs TeX on file-open or
//! writes build artefacts into the user's project.

use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const MAX_INPUT: u64 = 4 << 20;
const MAX_RESOURCES: u64 = 96 << 20;
const MAX_PDF: u64 = 80 << 20;
const MAX_PNG: u64 = 12 << 20;
const BUILD: &str = "writer-preview";

#[derive(Clone, Copy)]
pub(super) enum Engine {
    PdfLaTex,
    XeLaTex,
    LuaLaTex,
}

impl Engine {
    fn program(self) -> &'static str {
        match self {
            Self::PdfLaTex => "pdflatex",
            Self::XeLaTex => "xelatex",
            Self::LuaLaTex => "lualatex",
        }
    }
}

pub(super) struct Pdf {
    path: PathBuf,
    pub pages: u32,
    pub title: String,
    _workspace: TempDir,
}

impl Pdf {
    pub fn open(path: &Path) -> Result<Self> {
        // Snapshot the PDF so an external rebuild cannot change subsequent pages.
        check_pdf_size(path)?;
        let workspace = tempfile::tempdir()?;
        let snapshot = workspace.path().join("preview.pdf");
        let mut source = File::open(path)?.take(MAX_PDF + 1);
        let mut dest = File::create(&snapshot)?;
        ensure!(
            std::io::copy(&mut source, &mut dest)? <= MAX_PDF,
            "PDF 超过预览大小限制（80 MB）。"
        );
        drop(dest);
        Self::inspect(snapshot, "已有 PDF", workspace)
    }

    fn inspect(path: PathBuf, title: &str, workspace: TempDir) -> Result<Self> {
        check_pdf_size(&path)?;
        let mut command = Command::new("pdfinfo");
        command.arg(&path).env("LC_ALL", "C");
        let report = run(
            &mut command,
            "pdfinfo",
            Duration::from_secs(8),
            "请安装 Poppler（pdfinfo、pdftoppm），并让桌面程序能从 PATH 找到它。",
        )?;
        let pages = report
            .lines()
            .find_map(|line| line.strip_prefix("Pages:")?.trim().parse::<u32>().ok())
            .filter(|&count| count > 0)
            .context("无法获知 PDF 页数。")?;
        Ok(Self {
            path,
            pages,
            title: title.into(),
            _workspace: workspace,
        })
    }

    pub fn png(&self, page: u32) -> Result<Vec<u8>> {
        ensure!((1..=self.pages).contains(&page), "PDF 页码超出范围。");
        let dir = tempfile::tempdir()?;
        let basename = dir.path().join("page");
        let page = page.to_string();
        let mut command = Command::new("pdftoppm");
        command
            .args([
                "-png",
                "-scale-to",
                "1500",
                "-singlefile",
                "-f",
                &page,
                "-l",
                &page,
            ])
            .arg(&self.path)
            .arg(&basename);
        run(
            &mut command,
            "pdftoppm",
            Duration::from_secs(12),
            "请安装 Poppler（pdfinfo、pdftoppm）。",
        )?;
        let mut bytes = Vec::new();
        File::open(basename.with_extension("png"))?
            .take(MAX_PNG + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() as u64 <= MAX_PNG,
            "PDF 页面未生成有效的预览图片。"
        );
        Ok(bytes)
    }
}

fn check_pdf_size(path: &Path) -> Result<()> {
    let metadata = fs::metadata(path).context("找不到要预览的 PDF。")?;
    ensure!(metadata.is_file(), "请选择 PDF 文件。");
    ensure!(metadata.len() <= MAX_PDF, "PDF 超过预览大小限制（80 MB）。");
    Ok(())
}

pub(super) fn compile(project: &Path, path: &Path, text: &str, engine: Engine) -> Result<Pdf> {
    ensure!(
        text.len() as u64 <= MAX_INPUT && !text.contains('\0'),
        "TeX 草稿太大或包含 NUL。"
    );
    let relative = path
        .strip_prefix(project)
        .context("主文稿不在当前项目目录中。")?;
    let dir = tempfile::tempdir().context("无法建立临时编译目录。")?;
    collect_files(project, relative, dir.path())?;
    let staged = dir.path().join(relative);
    let cwd = staged.parent().context("找不到 TeX 草稿目录。")?;
    let filename = staged.file_name().context("找不到 TeX 草稿文件名。")?;
    fs::create_dir_all(cwd)?;
    fs::write(&staged, text)?;

    // These reduce access; they are not a sandbox. Only run on explicit click
    // and only for source the user trusts. All project writes are staged.
    let program = engine.program();
    let mut command = Command::new(program);
    command
        .current_dir(cwd)
        .env("openin_any", "p")
        .env("openout_any", "p")
        .env("TEXMFOUTPUT", cwd)
        .env_remove("TEXMF_OUTPUT_DIRECTORY")
        .env_remove("WRITER_API_KEY")
        .env(
            "TEXINPUTS",
            env::join_paths([Path::new("."), dir.path(), Path::new("")])?,
        )
        .args([
            "-no-shell-escape",
            "-halt-on-error",
            "-interaction=nonstopmode",
            "-file-line-error",
            &format!("-jobname={BUILD}"),
        ]);
    if matches!(engine, Engine::LuaLaTex) {
        command.args(["--safer", "--nosocket"]);
    }
    command.arg(Path::new(".").join(filename));
    let missing = if Path::new("/.flatpak-info").is_file() || std::env::var_os("SNAP").is_some() {
        "此安装包内没有可用的所选 TeX 引擎。请在应用外编译，再载入生成的 PDF。"
    } else {
        "所选的 TeX 引擎不可执行。请安装 TeX 发行版、选择已安装的引擎，或载入已有 PDF。"
    };
    let timeout = Duration::from_secs(30);
    let started = Instant::now();
    let log = run(&mut command, program, timeout, missing)?;
    if log.contains("Rerun to get") || log.contains("Please rerun LaTeX") {
        // Give normal labels/citations a second pass, not a full build system.
        run(
            &mut command,
            program,
            timeout.saturating_sub(started.elapsed()),
            missing,
        )?;
    }
    let path = cwd.join(format!("{BUILD}.pdf"));
    Pdf::inspect(path, "草稿编译的 PDF", dir)
}

fn collect_files(project: &Path, main: &Path, stage: &Path) -> Result<()> {
    let mut dirs = vec![project.to_owned()];
    let mut visited = 0;
    let mut total = 0u64;
    while let Some(dir) = dirs.pop() {
        for entry in
            fs::read_dir(&dir).with_context(|| format!("无法读取项目子目录 {}。", dir.display()))?
        {
            let entry = entry?;
            visited += 1;
            ensure!(
                visited <= 10_000,
                "项目文件数量超出临时编译限制；可以载入已有 PDF。"
            );
            let kind = entry.file_type()?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.')
                || matches!(
                    name.as_ref(),
                    "node_modules" | "target" | "build" | "_build"
                )
            {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                dirs.push(path);
                continue;
            }
            if !kind.is_file()
                || !path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "tex"
                                | "sty"
                                | "cls"
                                | "bst"
                                | "bib"
                                | "def"
                                | "cfg"
                                | "bbl"
                                | "clo"
                                | "pdf"
                                | "png"
                                | "jpg"
                                | "jpeg"
                                | "eps"
                        )
                    })
            {
                continue;
            }
            let relative = path.strip_prefix(project)?;
            if relative == main {
                continue;
            }
            total = total.saturating_add(entry.metadata()?.len());
            ensure!(
                total <= MAX_RESOURCES,
                "项目的 TeX 资源超过 96 MB；可以载入已有 PDF。"
            );
            let dest = stage.join(relative);
            fs::create_dir_all(dest.parent().context("临时资源没有父目录。")?)?;
            fs::copy(&path, &dest)?;
        }
    }
    Ok(())
}

fn run(command: &mut Command, name: &str, timeout: Duration, missing: &str) -> Result<String> {
    let mut output = tempfile::tempfile()?;
    let mut error = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(error.try_clone()?)
        .spawn()
        .context(missing.to_owned())?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let timed_out = started.elapsed() >= timeout;
        let log_too_long = [&output, &error]
            .iter()
            .any(|file| file.metadata().is_ok_and(|meta| meta.len() > 4 << 20));
        if timed_out || log_too_long {
            let _ = child.kill();
            let _ = child.wait();
            if timed_out {
                bail!("{name} 运行超时。");
            }
            bail!("{name} 输出的日志太大，预览已停止。");
        }
        thread::sleep(Duration::from_millis(25));
    };
    let read = |log: &mut File| -> Result<String> {
        let length = log.metadata()?.len();
        log.seek(SeekFrom::Start(length.saturating_sub(96 << 10)))?;
        let mut bytes = Vec::new();
        log.take(96 << 10).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let report = read(&mut output)?;
    if !status.success() {
        let error = read(&mut error)?;
        let detail = if error.trim().is_empty() {
            &report
        } else {
            &error
        };
        let summary = detail
            .lines()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .take(11)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        bail!("{name} 预览失败（{status}）。\n{summary}");
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a local TeX install and Poppler"]
    fn compile_unsaved_tex_to_preview_without_modifying_project() {
        let project = tempfile::tempdir().unwrap();
        let original = project.path().join("main draft.tex");
        fs::create_dir(project.path().join("sections")).unwrap();
        fs::write(
            project.path().join("sections/result.tex"),
            "A short result.\n",
        )
        .unwrap();
        fs::write(&original, "on disk\n").unwrap();
        let source = r"\documentclass{article}\begin{document}Draft.\input{sections/result}\newpage Second page.\end{document}";
        let pdf = compile(project.path(), &original, source, Engine::PdfLaTex).unwrap();
        assert_eq!(pdf.pages, 2);
        assert!(pdf.png(2).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
        let reopened = Pdf::open(&pdf.path).unwrap();
        assert_eq!(reopened.pages, 2);
        drop(pdf);
        assert!(reopened.png(1).is_ok());
        assert_eq!(fs::read_to_string(&original).unwrap(), "on disk\n");
        assert!(!project.path().join("writer-preview.pdf").exists());
        assert!(!project.path().join("writer-preview.aux").exists());
    }
}
