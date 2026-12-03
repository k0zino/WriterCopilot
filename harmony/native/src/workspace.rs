use crate::{
    ark::Draft,
    draft,
    jobs::{Job, background, duplicate, into_js, local_path, read_text},
};
use anyhow::{Context, ensure};
use napi_derive_ohos::napi;
use napi_ohos::{Result, bindgen_prelude::AsyncTask};
use std::path::Path;
use writercopilot::{document::Document, project::Project};

#[napi]
pub struct Workspace {
    project: Project,
}

#[napi(object)]
pub struct Banks {
    pub templates: Vec<String>,
    pub skills: Vec<String>,
}

#[napi(ts_return_type = "Promise<Workspace>")]
pub fn open_workspace(uri: String) -> AsyncTask<Job<Workspace>> {
    background(move || {
        let (project, selected) = Project::open(&local_path(&uri)?)?;
        ensure!(selected.is_none(), "请选择一个项目目录。");
        std::fs::read_dir(&project.root).context("没有读取项目目录的授权；请重新选取本机目录。")?;
        Ok(Workspace { project })
    })
}

#[napi]
impl Workspace {
    #[napi(getter)]
    pub fn name(&self) -> String {
        self.project
            .root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "项目目录".into())
    }

    #[napi(ts_return_type = "Promise<string[]>")]
    pub fn documents(&self) -> AsyncTask<Job<Vec<String>>> {
        let project = self.project.clone();
        background(move || {
            std::fs::read_dir(&project.root).context("项目目录授权已失效，请重新打开项目。")?;
            Ok(project
                .documents()
                .iter()
                .filter_map(|p| {
                    p.strip_prefix(&project.root)
                        .ok()?
                        .to_str()
                        .map(str::to_owned)
                })
                .collect())
        })
    }

    #[napi(ts_return_type = "Promise<Draft>")]
    pub fn load(&self, relative: String) -> AsyncTask<Job<Draft>> {
        let project = self.project.clone();
        background(move || {
            let path = draft::project_file(&project.root, Path::new(&relative))?;
            Ok(Draft {
                doc: Document::load(&path)?,
                project: Some(project),
            })
        })
    }

    #[napi(ts_return_type = "Promise<Banks>")]
    pub fn banks(&self) -> AsyncTask<Job<Banks>> {
        let project = self.project.clone();
        background(move || {
            Ok(Banks {
                templates: project.templates()?.into_keys().collect(),
                skills: project.skills(),
            })
        })
    }

    #[napi(ts_return_type = "Promise<string>")]
    pub fn memory(&self) -> AsyncTask<Job<String>> {
        let project = self.project.clone();
        background(move || project.memory())
    }

    #[napi(ts_return_type = "Promise<void>")]
    pub fn save_memory(&self, value: String) -> AsyncTask<Job<()>> {
        let project = self.project.clone();
        background(move || project.save_memory(&value))
    }

    #[napi(ts_return_type = "Promise<void>")]
    pub fn save_template(&self, label: String, prompt: String) -> AsyncTask<Job<()>> {
        let project = self.project.clone();
        background(move || project.save_template(&label, &prompt))
    }

    #[napi(ts_return_type = "Promise<string>")]
    pub fn import_skill(
        &self,
        name: String,
        parent_name: String,
        fd: i32,
    ) -> Result<AsyncTask<Job<String>>> {
        let file = into_js(duplicate(fd))?;
        let project = self.project.clone();
        Ok(background(move || {
            ensure!(name == "SKILL.md", "请选择名为 SKILL.md 的文件。");
            let text = read_text(file, 24_000 * 4)?;
            project.import_skill_text(
                &text,
                (!parent_name.is_empty()).then_some(parent_name.as_str()),
            )
        }))
    }
}
