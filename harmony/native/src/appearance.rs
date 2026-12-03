use crate::jobs::{Job, background, duplicate, into_js, read_text};
use napi_derive_ohos::napi;
use napi_ohos::{Result, bindgen_prelude::AsyncTask};
use std::path::{Path, PathBuf};
use writercopilot::palette::{Palette, SYSTEM, Store, system_sample};

#[napi(object)]
pub struct Swatch {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub canvas: String,
    pub panel: String,
    pub ink: String,
    pub muted: String,
    pub accent: String,
    pub accent_ink: String,
    pub border: String,
    pub before: String,
    pub after: String,
}

impl From<Palette> for Swatch {
    fn from(value: Palette) -> Self {
        Self {
            id: value.id,
            name: value.name,
            dark: value.dark,
            canvas: value.canvas.to_string(),
            panel: value.panel.to_string(),
            ink: value.ink.to_string(),
            muted: value.muted.to_string(),
            accent: value.accent.to_string(),
            accent_ink: value.accent_ink.to_string(),
            border: value.border.to_string(),
            before: value.before.to_string(),
            after: value.after.to_string(),
        }
    }
}

#[napi(object)]
pub struct Appearance {
    pub chosen: String,
    pub swatches: Vec<Swatch>,
}

fn catalog(store: &Store) -> Appearance {
    let mut swatches = vec![system_sample(false).into()];
    swatches.extend(store.catalog().into_iter().map(Swatch::from));
    let chosen = store.chosen();
    let chosen = if swatches.iter().any(|p| p.id == chosen) {
        chosen
    } else {
        SYSTEM.into()
    };
    Appearance { chosen, swatches }
}

#[napi(ts_return_type = "Promise<Appearance>")]
pub fn load_appearance(dir: String) -> AsyncTask<Job<Appearance>> {
    background(move || {
        Ok(catalog(&Store {
            dir: PathBuf::from(dir),
        }))
    })
}

#[napi(ts_return_type = "Promise<Appearance>")]
pub fn choose_palette(dir: String, id: String) -> AsyncTask<Job<Appearance>> {
    background(move || {
        let store = Store {
            dir: PathBuf::from(dir),
        };
        store.choose(&id)?;
        Ok(catalog(&store))
    })
}

#[napi(ts_return_type = "Promise<Appearance>")]
pub fn import_palette(dir: String, name: String, fd: i32) -> Result<AsyncTask<Job<Appearance>>> {
    let file = into_js(duplicate(fd))?;
    Ok(background(move || {
        let store = Store {
            dir: PathBuf::from(dir),
        };
        let text = read_text(file, 32 << 10)?;
        let imported = store.import_text(Path::new(&name), &text)?;
        if let Some(palette) = imported.first() {
            store.choose(&palette.id)?;
        }
        Ok(catalog(&store))
    }))
}
