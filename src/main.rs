use std::path::PathBuf;
use std::process::ExitCode;

fn run() -> anyhow::Result<()> {
    let mut path = None;
    let mut tui = false;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!(
                    "Writer Copilot {} · 文稿改稿工作台\n\n用法：writercopilot [--tui] [项目目录或 .md/.tex/.docx 文稿]\n      writercopilot --version",
                    env!("CARGO_PKG_VERSION"),
                );
                return Ok(());
            }
            Some("-V" | "--version") => {
                println!("Writer Copilot {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--tui") => tui = true,
            Some(s) if s.starts_with('-') => anyhow::bail!("未知参数：{s}"),
            _ if path.is_none() => path = Some(PathBuf::from(arg)),
            _ => anyhow::bail!("只能指定一个项目目录或文稿。"),
        }
    }
    if tui {
        #[cfg(not(target_env = "ohos"))]
        return writercopilot::tui::run(path.unwrap_or(std::env::current_dir()?));
        #[cfg(target_env = "ohos")]
        anyhow::bail!("鸿蒙请使用 Writer Copilot ArkUI 应用。");
    }
    #[cfg(feature = "desktop")]
    return writercopilot::desktop::run(path);
    #[cfg(not(feature = "desktop"))]
    anyhow::bail!("此构建不含桌面版，请使用 --tui。");
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Writer Copilot: {err:#}");
            ExitCode::FAILURE
        }
    }
}
