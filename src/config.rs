//! Per-user configuration location shared by appearance, model and UI settings.

use anyhow::{Context, Result};
use directories::ProjectDirs;
use std::{env, path::PathBuf};

/// The configuration directory, honoring `WRITERCOPILOT_CONFIG_DIR` for
/// portable installs and tests.
pub fn dir() -> Result<PathBuf> {
    let dir = env::var_os("WRITERCOPILOT_CONFIG_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            ProjectDirs::from("io", "WriterCopilot", "Writer Copilot")
                .map(|dirs| dirs.config_dir().to_owned())
        })
        .context("找不到用户配置目录。")?;
    Ok(dir)
}
