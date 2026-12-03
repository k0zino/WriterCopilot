//! Workbench palettes and Ptyxis-compatible palette imports. Overrides are
//! app-local, never written into the user's GTK or terminal configuration.

use crate::project::{atomically, read_limited};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fmt, fs,
    path::{Path, PathBuf},
};

pub const SYSTEM: &str = "system";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    fn parse(s: &str) -> Result<Self> {
        let hex = s.strip_prefix('#').context("颜色应为 #RRGGBB。")?;
        ensure!(
            hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
            "颜色应为 #RRGGBB。"
        );
        Ok(Self(
            u8::from_str_radix(&hex[..2], 16)?,
            u8::from_str_radix(&hex[2..4], 16)?,
            u8::from_str_radix(&hex[4..], 16)?,
        ))
    }
    fn luminance(self) -> f64 {
        let lin = |c| {
            let t = f64::from(c) / 255.0;
            if t <= 0.04045 {
                t / 12.92
            } else {
                ((t + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }
    fn contrast(self, with: Self) -> f64 {
        let (a, b) = (self.luminance(), with.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    pub fn blend(self, with: Self, amount: f64) -> Self {
        let channel = |a, b| ((1.0 - amount) * f64::from(a) + amount * f64::from(b)).round() as u8;
        Self(
            channel(self.0, with.0),
            channel(self.1, with.1),
            channel(self.2, with.2),
        )
    }
    pub fn components(self) -> (f64, f64, f64) {
        (
            f64::from(self.0) / 255.0,
            f64::from(self.1) / 255.0,
            f64::from(self.2) / 255.0,
        )
    }
}
impl fmt::Display for Rgb {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug)]
pub struct Palette {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub canvas: Rgb,
    pub panel: Rgb,
    pub ink: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    pub accent_ink: Rgb,
    pub before: Rgb,
    pub after: Rgb,
    pub border: Rgb,
}

impl Palette {
    fn new(id: &str, name: &str, colors: [Rgb; 5]) -> Self {
        let [canvas, ink, mut accent, red, green] = colors;
        let dark = canvas.luminance() < 0.20;
        for _ in 0..9 {
            if accent.contrast(canvas) >= 4.5 {
                break;
            }
            accent = accent.blend(ink, 0.20);
        }
        let black = Rgb(15, 15, 16);
        let white = Rgb(255, 255, 255);
        let accent_ink = if white.contrast(accent) > black.contrast(accent) {
            white
        } else {
            black
        };
        let tint = |color| {
            let mut amount = if dark { 0.33 } else { 0.19 };
            for _ in 0..8 {
                let paint = canvas.blend(color, amount);
                if paint.contrast(ink) >= 4.5 {
                    return paint;
                }
                amount *= 0.60;
            }
            canvas
        };
        Self {
            id: id.into(),
            name: name.into(),
            dark,
            canvas,
            ink,
            accent,
            accent_ink,
            muted: canvas.blend(ink, 0.66),
            panel: canvas.blend(ink, if dark { 0.065 } else { 0.045 }),
            border: canvas.blend(ink, 0.17),
            before: tint(red),
            after: tint(green),
        }
    }
}

fn preset(id: &str, label: &str, colors: [&str; 5]) -> Palette {
    Palette::new(id, label, colors.map(|x| Rgb::parse(x).unwrap()))
}
fn presets() -> Vec<Palette> {
    vec![
        preset(
            "paper",
            "纸本 · Paper",
            ["#fffcf4", "#312820", "#9a4317", "#c23a37", "#438559"],
        ),
        preset(
            "celadon",
            "青瓷 · Celadon",
            ["#f2f8f5", "#173331", "#11685d", "#ab4448", "#308857"],
        ),
        preset(
            "graphite",
            "石墨 · Graphite",
            ["#202126", "#efedf5", "#baa7ff", "#e65879", "#60ca91"],
        ),
        preset(
            "fjord",
            "峡湾 · Fjord",
            ["#14232e", "#e6f1f7", "#8accf5", "#ee7182", "#51bead"],
        ),
        preset(
            "umber",
            "暮色 · Umber",
            ["#251d1b", "#f7eae1", "#f2ac75", "#dc6379", "#9db36b"],
        ),
    ]
}

pub fn system_sample(dark: bool) -> Palette {
    if dark {
        preset(
            SYSTEM,
            "跟随系统",
            ["#1e1e20", "#f5f5f5", "#9d8cff", "#e55472", "#54c385"],
        )
    } else {
        preset(
            SYSTEM,
            "跟随系统",
            ["#fafafa", "#242424", "#315ccb", "#cd3448", "#358855"],
        )
    }
}

fn parse_ptyxis(source: &str, id: &str) -> Result<Vec<Palette>> {
    let mut sections: BTreeMap<String, HashMap<String, String>> = BTreeMap::new();
    let mut section = "Palette".to_owned();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(label) = line.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            section = label.into();
        } else if let Some((key, value)) = line.split_once('=') {
            sections
                .entry(section.clone())
                .or_default()
                .insert(key.trim().into(), value.trim().into());
        }
    }
    let common = sections
        .get("Palette")
        .context("配色缺少 [Palette] 区段。")?;
    let name = common
        .get("Name")
        .filter(|n| !n.is_empty())
        .context("配色缺少 Name。")?;
    ensure!(
        name.chars().count() <= 70 && !name.chars().any(char::is_control),
        "调色板名称太长或包含控制字符。"
    );
    let make = |colors: &HashMap<String, String>, id: &str, label: &str| -> Result<Palette> {
        let rgb = |key| -> Result<Rgb> {
            Rgb::parse(
                colors
                    .get(key)
                    .or_else(|| common.get(key))
                    .with_context(|| format!("配色缺少 {key}。"))?,
            )
        };
        let (background, foreground) = (rgb("Background")?, rgb("Foreground")?);
        ensure!(
            background.contrast(foreground) >= 4.5,
            "调色板的正文和背景对比度不足（要求至少 4.5:1）。"
        );
        Ok(Palette::new(
            id,
            label,
            [
                background,
                foreground,
                rgb("Color4")?,
                rgb("Color1")?,
                rgb("Color2")?,
            ],
        ))
    };
    let mut palettes = Vec::new();
    for (section, suffix) in [("Light", "浅色"), ("Dark", "深色")] {
        if let Some(colors) = sections.get(section) {
            palettes.push(make(
                colors,
                &format!("{id}:{section}"),
                &format!("{name} · {suffix}"),
            )?);
        }
    }
    if palettes.is_empty() {
        palettes.push(make(common, id, name)?);
    }
    Ok(palettes)
}

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    #[serde(default)]
    palette: String,
}

#[derive(Clone, Debug)]
pub struct Store {
    pub dir: PathBuf,
}
impl Store {
    pub fn user() -> Result<Self> {
        Ok(Self {
            dir: crate::config::dir()?,
        })
    }
    pub fn chosen(&self) -> String {
        read_limited(&self.dir.join("appearance.json"), 16 << 10)
            .ok()
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .map(|s| s.palette)
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| SYSTEM.to_owned())
    }
    pub fn catalog(&self) -> Vec<Palette> {
        let mut palettes = presets();
        if let Ok(entries) = fs::read_dir(self.dir.join("palettes")) {
            let mut entries: Vec<_> = entries.filter_map(Result::ok).map(|x| x.path()).collect();
            entries.sort_unstable();
            for path in entries
                .iter()
                .filter(|p| p.extension().is_some_and(|x| x == "palette"))
                .take(64)
            {
                if let Some(id) = path.file_stem().and_then(|s| s.to_str())
                    && let Ok(text) = read_limited(path, 32 << 10)
                    && let Ok(found) = parse_ptyxis(&text, &format!("custom:{id}"))
                {
                    palettes.extend(found);
                }
            }
        }
        palettes
    }
    pub fn current(&self) -> Option<Palette> {
        let id = self.chosen();
        if id == SYSTEM {
            None
        } else {
            self.catalog().into_iter().find(|p| p.id == id)
        }
    }
    pub fn choose(&self, id: &str) -> Result<()> {
        ensure!(
            id == SYSTEM || self.catalog().iter().any(|p| p.id == id),
            "选择的调色板不存在。"
        );
        fs::create_dir_all(&self.dir)?;
        atomically(
            &self.dir.join("appearance.json"),
            &serde_json::to_vec_pretty(&Settings { palette: id.into() })?,
            None,
        )
    }
    pub fn import(&self, path: &Path) -> Result<Vec<Palette>> {
        let text = read_limited(path, 32 << 10)?;
        self.import_text(path, &text)
    }
    /// Import a picker-selected snapshot without requiring its real filesystem path.
    pub fn import_text(&self, name: &Path, text: &str) -> Result<Vec<Palette>> {
        ensure!(
            name.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("palette")),
            "请选择 Ptyxis 的 .palette 文件。"
        );
        ensure!(
            text.len() <= 32 << 10 && !text.contains('\0'),
            "配色文件过大或含 NUL。"
        );
        let text = text.trim_start_matches('\u{feff}');
        let prefix: String = name
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("palette")
            .chars()
            .take(32)
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' {
                    ch.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let dir = self.dir.join("palettes");
        let count = fs::read_dir(&dir).map_or(0, |d| {
            d.filter_map(Result::ok)
                .filter(|p| p.path().extension().is_some_and(|x| x == "palette"))
                .count()
        });
        if count >= 64 {
            bail!("最多导入 64 个调色板文件。");
        }
        for suffix in 0..=64 {
            let name = if suffix == 0 {
                prefix.clone()
            } else {
                format!("{prefix}-{suffix}")
            };
            let dest = dir.join(format!("{name}.palette"));
            if dest.is_file() && read_limited(&dest, 32 << 10).is_ok_and(|old| old == text) {
                return parse_ptyxis(text, &format!("custom:{name}"));
            }
            if dest.exists() {
                continue;
            }
            let palettes = parse_ptyxis(text, &format!("custom:{name}"))?;
            fs::create_dir_all(&dir)?;
            atomically(&dest, text.as_bytes(), None)?;
            return Ok(palettes);
        }
        bail!("没有可用的调色板文件名。")
    }
}
