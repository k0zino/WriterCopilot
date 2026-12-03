use crate::{
    draft,
    jobs::{Job, background, duplicate, into_js, local_path},
    markdown_preview, tex,
};
use anyhow::{Context, ensure};
use napi_derive_ohos::napi;
use napi_ohos::{Result, bindgen_prelude::AsyncTask};
use std::{path::Path, sync::Arc};
use writercopilot::{
    document::{Document, Face, Format, Kind, Proposal, Selection},
    model::{Model, RevisionContext},
    project::Project,
    review::changed,
};

const PAGE_SIZE: usize = 80;
const READING_LIMIT: usize = 32_000;
const SPAN_LIMIT: usize = 256;

#[napi]
#[derive(Clone)]
pub struct Draft {
    pub(crate) doc: Arc<Document>,
    pub(crate) project: Option<Project>,
}

#[napi(object)]
pub struct BlockRow {
    pub index: u32,
    pub label: String,
    pub preview: String,
}

#[napi(object)]
pub struct BlockText {
    pub text: String,
    pub marker: String,
    pub heading: u32,
    pub opaque: bool,
    pub clipped: bool,
    pub spans: Vec<BlockSpan>,
}

#[napi(object)]
pub struct BlockSpan {
    pub text: String,
    pub face: String,
    pub fixed: bool,
}

#[napi(object)]
pub struct PreviewStyle {
    pub canvas: String,
    pub ink: String,
    pub dark: bool,
}

#[napi]
impl Draft {
    #[napi(getter)]
    pub fn format(&self) -> String {
        self.doc.format.label().into()
    }

    #[napi(getter)]
    pub fn name(&self) -> String {
        self.doc
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    #[napi(getter)]
    pub fn source(&self) -> Option<String> {
        self.doc.source().map(str::to_owned)
    }

    #[napi(getter)]
    pub fn disk_path(&self) -> Option<String> {
        self.project.as_ref()?;
        self.doc.path.to_str().map(str::to_owned)
    }

    #[napi(getter)]
    pub fn companion_pdf(&self) -> String {
        let Some(project) = &self.project else {
            return String::new();
        };
        let path = self.doc.path.with_extension("pdf");
        if path.is_file()
            && path
                .canonicalize()
                .is_ok_and(|p| p == path && p.starts_with(&project.root))
        {
            path.to_string_lossy().into_owned()
        } else {
            String::new()
        }
    }

    #[napi(getter)]
    pub fn block_count(&self) -> u32 {
        self.doc.blocks.len() as u32
    }

    #[napi]
    pub fn rows(&self, start: u32) -> Vec<BlockRow> {
        self.doc
            .blocks
            .iter()
            .enumerate()
            .skip(start as usize)
            .take(PAGE_SIZE)
            .map(|(index, block)| BlockRow {
                index: index as u32,
                label: match block.kind {
                    Kind::Heading(_) => "标题",
                    Kind::List => "列表",
                    Kind::Quote => "引文",
                    Kind::Opaque => "结构",
                    Kind::Paragraph => "正文",
                }
                .into(),
                preview: block.text.chars().take(100).collect(),
            })
            .collect()
    }

    #[napi]
    pub fn block_text(&self, index: u32) -> Result<BlockText> {
        let block = into_js(self.doc.blocks.get(index as usize).context("段落不存在。"))?;
        let end = writercopilot::document::char_offset(&block.text, READING_LIMIT);
        let mut spans = Vec::new();
        let mut offset = 0;
        for (text, face, fixed) in block.spans() {
            if offset == end {
                break;
            }
            if text.is_empty() {
                continue;
            }
            if spans.len() == SPAN_LIMIT {
                // A document with extreme formatting is still readable/selectable as plain text.
                spans.clear();
                break;
            }
            let text = &text[..text.len().min(end - offset)];
            offset += text.len();
            spans.push(BlockSpan {
                text: text.into(),
                face: match face {
                    Face::Bold => "bold",
                    Face::Italic => "italic",
                    Face::Mono => "mono",
                    Face::Normal => "",
                }
                .into(),
                fixed,
            });
        }
        Ok(BlockText {
            text: block.text[..end].to_owned(),
            marker: block.marker.clone(),
            heading: match block.kind {
                Kind::Heading(level) => u32::from(level),
                _ => 0,
            },
            opaque: block.kind == Kind::Opaque,
            clipped: end < block.text.len(),
            spans,
        })
    }

    #[napi]
    pub fn select(&self, index: u32, start: Option<u32>, end: Option<u32>) -> Result<Passage> {
        let selection = into_js(draft::select(&self.doc, index as usize, start, end))?;
        Ok(Passage {
            selection,
            project: self.project.clone(),
        })
    }

    #[napi(ts_return_type = "Promise<string>")]
    pub fn markdown_preview(
        &self,
        source: String,
        style: Option<PreviewStyle>,
    ) -> AsyncTask<Job<String>> {
        let path = self.doc.path.clone();
        let root = self.project.as_ref().map(|project| project.root.clone());
        background(move || {
            let style = style.as_ref().map(|s| markdown_preview::Style {
                canvas: &s.canvas,
                ink: &s.ink,
                dark: s.dark,
            });
            markdown_preview::render(&source, &path, root.as_deref(), style)
        })
    }

    #[napi(ts_return_type = "Promise<LatexPdf>")]
    pub fn compile_pdf_latex(
        &self,
        source: String,
        resource_dir: String,
        cache_dir: String,
    ) -> AsyncTask<Job<LatexPdf>> {
        let draft = self.clone();
        background(move || {
            ensure!(draft.doc.format == Format::Latex, "只编译 LaTeX 源文件。");
            let root = draft.project.as_ref().map(|project| project.root.as_path());
            let artifact = tex::Runtime::installed(Path::new(&resource_dir))?.compile(
                &source,
                &draft.doc.path,
                root,
                Path::new(&cache_dir),
            )?;
            let path = artifact
                .path
                .to_str()
                .context("PDF 缓存路径不是 UTF-8。")?
                .to_owned();
            Ok(LatexPdf {
                path,
                artifact: Some(artifact),
            })
        })
    }

    #[napi(ts_return_type = "Promise<Draft>")]
    pub fn save_source(&self, value: String) -> AsyncTask<Job<Draft>> {
        let mut draft = self.clone();
        background(move || {
            draft.doc = if let Some(project) = &draft.project {
                project.save_source(&draft.doc, &value)?
            } else {
                draft.doc.with_source(&value)?
            };
            Ok(draft)
        })
    }

    #[napi(ts_return_type = "Promise<void>")]
    pub fn export_copy(&self, uri: String) -> AsyncTask<Job<()>> {
        let doc = Arc::clone(&self.doc);
        background(move || draft::save_new_file(&doc, &local_path(&uri)?))
    }
}

#[napi]
pub fn pdf_latex_available(resource_dir: String) -> bool {
    tex::Runtime::installed(Path::new(&resource_dir)).is_ok()
}

#[napi]
pub struct LatexPdf {
    #[napi(readonly)]
    pub path: String,
    artifact: Option<tex::Artifact>,
}

#[napi]
impl LatexPdf {
    #[napi(ts_return_type = "Promise<void>")]
    pub fn release(&mut self) -> AsyncTask<Job<()>> {
        let artifact = self.artifact.take();
        background(move || {
            drop(artifact);
            Ok(())
        })
    }
}

#[napi]
pub struct Passage {
    selection: Selection,
    project: Option<Project>,
}

#[napi(object)]
pub struct ModelInput {
    pub endpoint: String,
    pub model: String,
    pub key: String,
}

#[napi(object)]
pub struct RequestScope {
    pub prompt: String,
    pub isolated: bool,
    pub template: String,
    pub skill: String,
}

#[napi]
pub fn validate_model(settings: ModelInput) -> Result<()> {
    into_js(Model::from_config(&settings.endpoint, &settings.model, &settings.key).map(drop))
}

#[napi]
impl Passage {
    #[napi(getter)]
    pub fn encoded(&self) -> String {
        self.selection.encoded()
    }

    #[napi(ts_return_type = "Promise<Review>")]
    pub fn review(&self, replacement: String) -> AsyncTask<Job<Review>> {
        let selection = self.selection.clone();
        let project = self.project.clone();
        background(move || Review::prepare(selection.propose(&replacement)?, project))
    }

    #[napi(ts_return_type = "Promise<Review>")]
    pub fn suggest(&self, settings: ModelInput, scope: RequestScope) -> AsyncTask<Job<Review>> {
        let selection = self.selection.clone();
        let project = self.project.clone();
        background(move || {
            let model = Model::from_config(&settings.endpoint, &settings.model, &settings.key)?;
            let context = RevisionContext {
                isolated: scope.isolated,
                template: scope.template,
                skill: scope.skill,
            };
            let proposal =
                model.revise_in(&selection, &scope.prompt, project.as_ref(), &context)?;
            Review::prepare(proposal, project)
        })
    }
}

#[napi(object)]
#[derive(Clone)]
pub struct DiffSegment {
    pub text: String,
    pub changed: bool,
}

#[napi]
pub struct Review {
    #[napi(readonly)]
    pub replacement: String,
    proposal: Arc<Proposal>,
    revised: Draft,
    before: Vec<DiffSegment>,
    after: Vec<DiffSegment>,
}

impl Review {
    fn prepare(proposal: Proposal, project: Option<Project>) -> anyhow::Result<Self> {
        let doc = proposal.revised_document()?;
        let (old, new) = changed(proposal.before(), &proposal.after);
        let into_segments = |values: Vec<(String, bool)>| {
            values
                .into_iter()
                .map(|(text, changed)| DiffSegment { text, changed })
                .collect()
        };
        Ok(Self {
            replacement: proposal.encoded.clone(),
            proposal: Arc::new(proposal),
            revised: Draft { doc, project },
            before: into_segments(old),
            after: into_segments(new),
        })
    }
}

#[napi]
impl Review {
    #[napi(getter)]
    pub fn before(&self) -> Vec<DiffSegment> {
        self.before.clone()
    }

    #[napi(getter)]
    pub fn after(&self) -> Vec<DiffSegment> {
        self.after.clone()
    }

    #[napi(ts_return_type = "Promise<Draft>")]
    pub fn accept(&self) -> AsyncTask<Job<Draft>> {
        let proposal = Arc::clone(&self.proposal);
        let mut draft = self.revised.clone();
        background(move || {
            if let Some(project) = &draft.project {
                // The review snapshot is never written over a fresher disk file.
                draft.doc = project.apply(&proposal)?;
            }
            Ok(draft)
        })
    }
}

#[napi(ts_return_type = "Promise<Draft>")]
pub fn load_draft(name: String, fd: i32) -> Result<AsyncTask<Job<Draft>>> {
    let file = into_js(duplicate(fd))?;
    Ok(background(move || {
        ensure!(file.metadata()?.is_file(), "请选择常规文件。");
        Ok(Draft {
            doc: Document::read_from(&name, file)?,
            project: None,
        })
    }))
}

#[napi]
pub fn load_sample() -> Result<Draft> {
    let bytes = include_bytes!("../../../examples/改稿示例.md");
    let doc = into_js(Document::read_from("改稿示例.md", bytes.as_slice()))?;
    Ok(Draft { doc, project: None })
}
