//! Experimental, explicit pdfLaTeX preview. Staging and limits are not a
//! sandbox: TeX can still read files available to its process.

use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, openat, statat};
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    os::{
        fd::OwnedFd,
        unix::{ffi::OsStrExt, process::CommandExt},
    },
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const MAX_SOURCE: usize = 4 << 20;
const MAX_RESOURCES: u64 = 96 << 20;
const MAX_PDF: u64 = 32 << 20;
const MAX_LOG: u64 = 1 << 20;
const WALL: Duration = Duration::from_secs(30);
const JOB: &str = "writer-preview";
const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const FILE_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

pub struct Runtime {
    engine: PathBuf,
    texmf: PathBuf,
}

impl Runtime {
    #[cfg(target_env = "ohos")]
    pub fn installed(resources: &Path) -> Result<Self> {
        // An installed HAP with extractNativeLibs puts the approved executable
        // beside the running bridge. Never search PATH or an app-writable directory.
        use std::ffi::CStr;
        let mut info = std::mem::MaybeUninit::<libc::Dl_info>::zeroed();
        // SAFETY: info is caller storage for dladdr. The code pointer belongs to the running DSO.
        let found =
            unsafe { libc::dladdr(Self::installed as *const () as *const _, info.as_mut_ptr()) };
        ensure!(found != 0, "无法定位安装的原生模块。");
        // SAFETY: dladdr populated info on success; dli_fname lives with the loaded DSO.
        let file = unsafe { info.assume_init().dli_fname };
        ensure!(!file.is_null(), "无法定位安装的原生模块。");
        let bridge = Path::new(OsStr::from_bytes(
            unsafe { CStr::from_ptr(file) }.to_bytes(),
        ));
        ensure!(
            bridge.is_absolute() && bridge.is_file(),
            "试验版需要解包安装的原生库。"
        );
        let engine = bridge.with_file_name("writer-pdftex.bin");
        let texmf = resources.join("writer-texmf");
        ensure!(
            engine.is_file()
                && texmf.join("web2c/pdflatex.fmt").is_file()
                && texmf.join("web2c/texmf.cnf").is_file(),
            "没有安装 pdfLaTeX 试验引擎及其数据。"
        );
        checked_path(&texmf)?;
        Ok(Self { engine, texmf })
    }

    pub fn compile(
        &self,
        source: &str,
        document: &Path,
        root: Option<&Path>,
        cache: &Path,
    ) -> Result<Artifact> {
        ensure!(
            source.len() <= MAX_SOURCE && !source.contains('\0'),
            "LaTeX 草稿过大或含有 NUL。"
        );
        checked_path(cache)?;
        let relative = if let Some(root) = root {
            document
                .strip_prefix(root)
                .context("主文稿不在项目目录中。")?
        } else {
            Path::new(document.file_name().context("缺少源文件名。")?)
        };
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
            "主文稿路径无效。"
        );
        let workspace = tempfile::Builder::new()
            .prefix("writer-tex-")
            .tempdir_in(cache)?;
        let stage = workspace.path().join("input");
        let output = workspace.path().join("output");
        fs::create_dir(&stage)?;
        fs::create_dir(&output)?;
        if let Some(root) = root {
            copy_project(root, relative, &stage)?;
        }
        let file = stage.join(relative);
        let cwd = file.parent().context("缺少草稿目录。")?;
        fs::create_dir_all(cwd)?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .and_then(|mut out| std::io::Write::write_all(&mut out, source.as_bytes()))?;
        let job = Path::new(".").join(file.file_name().context("缺少源文件名。")?);
        let started = Instant::now();
        for _ in 0..2 {
            let mut command = Command::new(&self.engine);
            command
                .current_dir(cwd)
                .env_clear()
                .env("LC_ALL", "C")
                .env("PATH", "/nonexistent")
                .env("WRITER_TEXMF", &self.texmf)
                .env("TEXMFCNF", self.texmf.join("web2c"))
                .env(
                    "TEXINPUTS",
                    format!(".;{};{}/tex//", stage.display(), self.texmf.display()),
                )
                .args([
                    "-progname=pdflatex",
                    "-fmt=pdflatex",
                    "-no-shell-escape",
                    "-interaction=nonstopmode",
                    "-halt-on-error",
                    "-file-line-error",
                    "-jobname=writer-preview",
                    "-output-directory",
                ])
                .arg(&output)
                .arg(&job);
            run(&mut command, workspace.path(), &output, started)?;
        }
        let pdf = output.join(format!("{JOB}.pdf"));
        let file =
            File::from(openat(CWD, &pdf, FILE_FLAGS, Mode::empty()).context("未生成 PDF。")?);
        let meta = file.metadata()?;
        let mut magic = [0; 5];
        ensure!(
            meta.is_file()
                && meta.len() <= MAX_PDF
                && (&file).read_exact(&mut magic).is_ok()
                && &magic == b"%PDF-",
            "编译产物不是有效的 PDF，或超过 32 MiB。"
        );
        Ok(Artifact {
            path: pdf,
            _workspace: workspace,
        })
    }
}

pub struct Artifact {
    pub path: PathBuf,
    _workspace: TempDir,
}

fn checked_path(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute()
            && path
                .to_str()
                .is_some_and(|s| !s.contains([':', ';', '\r', '\n'])),
        "TeX 运行目录不是有效的本机路径。"
    );
    Ok(())
}

fn open_root(path: &Path) -> Result<OwnedFd> {
    ensure!(path.is_absolute(), "项目不是本机目录。");
    // Traversal of the ancestors requires search permission, not permission
    // to enumerate folders that were not picked by the user.
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = openat(CWD, "/", flags, Mode::empty())?;
    for part in path.components().skip(1) {
        let Component::Normal(name) = part else {
            bail!("项目路径无效。")
        };
        fd = openat(&fd, name, flags, Mode::empty())?;
    }
    Ok(openat(&fd, ".", DIR_FLAGS, Mode::empty())?)
}

fn copy_project(root: &Path, main: &Path, stage: &Path) -> Result<()> {
    let mut entries = 0;
    let mut remaining = MAX_RESOURCES;
    let root = open_root(root).context("寻找项目资源时目录已移动或授权已失效。")?;
    stage_tree(
        &root,
        Path::new(""),
        stage,
        main,
        &mut entries,
        &mut remaining,
        0,
    )
}

fn stage_tree(
    fd: &OwnedFd,
    prefix: &Path,
    stage: &Path,
    main: &Path,
    entries: &mut usize,
    remaining: &mut u64,
    depth: usize,
) -> Result<()> {
    ensure!(
        depth < 32,
        "项目目录层数过多，无法临时编译。可打开现成 PDF。"
    );
    for entry in Dir::read_from(fd)? {
        let entry = entry?;
        *entries += 1;
        ensure!(
            *entries <= 10_000,
            "项目文件数量超过临时编译限制。可打开现成 PDF。"
        );
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        if name.as_encoded_bytes().starts_with(b".")
            || matches!(
                name.to_str(),
                Some("target" | "build" | "_build" | "node_modules")
            )
        {
            continue;
        }
        let relative = prefix.join(name);
        if relative == main {
            continue;
        }
        let kind = match entry.file_type() {
            FileType::Unknown => {
                FileType::from_raw_mode(statat(fd, name, AtFlags::SYMLINK_NOFOLLOW)?.st_mode)
            }
            kind => kind,
        };
        if kind == FileType::Directory {
            let dir = openat(fd, name, DIR_FLAGS, Mode::empty())?;
            stage_tree(&dir, &relative, stage, main, entries, remaining, depth + 1)?;
        } else if kind == FileType::RegularFile
            && relative
                .extension()
                .and_then(OsStr::to_str)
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
            let input = File::from(openat(fd, name, FILE_FLAGS, Mode::empty())?);
            let meta = input.metadata()?;
            if !meta.is_file() {
                continue;
            }
            ensure!(
                meta.len() <= *remaining,
                "项目的 TeX 资源超过 96 MiB。可打开现成 PDF。"
            );
            let dest = stage.join(&relative);
            fs::create_dir_all(dest.parent().context("项目路径无效。")?)?;
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)?;
            let copied = io::copy(&mut input.take(*remaining + 1), &mut output)?;
            ensure!(copied <= *remaining, "项目的 TeX 资源超过 96 MiB。");
            *remaining -= copied;
        }
    }
    Ok(())
}

fn run(command: &mut Command, workspace: &Path, output: &Path, started: Instant) -> Result<()> {
    ensure!(started.elapsed() < WALL, "pdfLaTeX 编译超时。");
    let stdout = tempfile::tempfile_in(workspace)?;
    let stderr = tempfile::tempfile_in(workspace)?;
    command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?);
    // SAFETY: the callback only sets limits using async-signal-safe system calls.
    unsafe {
        command.pre_exec(|| {
            let file = libc::rlimit {
                rlim_cur: MAX_PDF as libc::rlim_t,
                rlim_max: MAX_PDF as libc::rlim_t,
            };
            let cpu = libc::rlimit {
                rlim_cur: 20,
                rlim_max: 20,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &file) != 0
                || libc::setrlimit(libc::RLIMIT_CPU, &cpu) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })
    };
    let mut child = command
        .spawn()
        .context("无法启动安装的 pdfLaTeX。请确认系统允许当前 HAP 的 .bin，并检查设备与 ABI。")?;
    let exit = loop {
        if started.elapsed() >= WALL
            || [&stdout, &stderr]
                .iter()
                .any(|f| f.metadata().is_ok_and(|m| m.len() > MAX_LOG))
            || fs::metadata(output.join(format!("{JOB}.log"))).is_ok_and(|m| m.len() > MAX_LOG)
        {
            let _ = child.kill();
            let _ = child.wait();
            bail!("pdfLaTeX 编译超时，或日志过大。预览已停止。");
        }
        match child.try_wait() {
            Ok(Some(exit)) => break exit,
            Ok(None) => thread::sleep(Duration::from_millis(30)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error).context("不能读取 pdfLaTeX 的退出状态。");
            }
        }
    };
    if !exit.success() {
        let tail = |mut file: File| -> Result<String> {
            let len = file.metadata()?.len();
            file.seek(SeekFrom::Start(len.saturating_sub(8192)))?;
            let mut bytes = Vec::new();
            file.take(8192).read_to_end(&mut bytes)?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        };
        let details = tail(stderr)?;
        let details = if details.trim().is_empty() {
            tail(stdout)?
        } else {
            details
        };
        let details = details
            .lines()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        bail!("pdfLaTeX 编译失败（{exit}）。\n{details}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn project_snapshot_keeps_structure_but_does_not_follow_links() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("project");
        let stage = dir.path().join("stage");
        fs::create_dir_all(root.join("sections"))?;
        fs::create_dir(&stage)?;
        fs::write(root.join("draft.tex"), "old draft")?;
        fs::write(root.join("sections/a.tex"), "include")?;
        fs::write(root.join("sections/ignored.html"), "ignored")?;
        fs::write(dir.path().join("secret.tex"), "secret")?;
        symlink(
            dir.path().join("secret.tex"),
            root.join("sections/link.tex"),
        )?;
        symlink(dir.path(), root.join("outer"))?;
        copy_project(&root, Path::new("draft.tex"), &stage)?;
        assert!(!stage.join("draft.tex").exists());
        assert!(!stage.join("outer").exists());
        assert!(!stage.join("sections/link.tex").exists());
        assert!(!stage.join("sections/ignored.html").exists());
        assert_eq!(fs::read_to_string(stage.join("sections/a.tex"))?, "include");
        Ok(())
    }

    #[test]
    #[ignore = "needs the pinned host pdfTeX engine and tree produced by harmony/tex/writer-build-pdftex.sh"]
    fn host_engine_uses_unsaved_nested_source_and_drops_the_artifact() -> Result<()> {
        let work = PathBuf::from(
            std::env::var_os("WRITER_PDFLATEX_TEST_WORK")
                .context("set WRITER_PDFLATEX_TEST_WORK")?,
        );
        let runtime = Runtime {
            engine: work.join("only-host/texk/web2c/pdftex"),
            texmf: work.join("bundle/texmf"),
        };
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("project");
        let cache = dir.path().join("cache");
        fs::create_dir_all(root.join("chapters"))?;
        fs::create_dir(&cache)?;
        let document = root.join("chapters/main draft.tex");
        fs::write(&document, "Never compile the on-disk draft.")?;
        fs::write(root.join("section.tex"), "This is a project include.")?;
        let source = r"\documentclass{article}\begin{document}Unsaved draft.\input{section}\newpage Second.\end{document}";
        let artifact = runtime.compile(source, &document, Some(&root), &cache)?;
        let path = artifact.path.clone();
        let info = Command::new("pdfinfo")
            .env("LC_ALL", "C")
            .arg(&path)
            .output()?;
        assert!(info.status.success());
        assert!(
            String::from_utf8_lossy(&info.stdout)
                .lines()
                .any(|line| line.strip_prefix("Pages:").is_some_and(|n| n.trim() == "2"))
        );
        assert_eq!(
            fs::read_to_string(&document)?,
            "Never compile the on-disk draft."
        );
        assert!(!root.join("chapters/writer-preview.log").exists());
        drop(artifact);
        assert!(!path.exists());
        assert!(
            runtime
                .compile(
                    r"\documentclass{article}\begin{document}\notacommand\end{document}",
                    &document,
                    Some(&root),
                    &cache
                )
                .is_err()
        );
        assert_eq!(fs::read_dir(cache)?.count(), 0);
        Ok(())
    }
}
