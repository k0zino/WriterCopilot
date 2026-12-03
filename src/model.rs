//! Explicitly opt-in and stateless model requests.

use crate::{
    document::{Proposal, Selection, anchor},
    project::Project,
};
use anyhow::{Context, Result, ensure};
use reqwest::{Url, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{env, fs, io::Read, path::Path, time::Duration};

pub const DEFAULT_PROMPT: &str =
    "让所选文字更清楚流畅。保留原意、术语、数字和引用，不增添没有依据的信息。";
const SYSTEM: &str = "你是作者的改稿助手。仅改写 JSON 中 selection 指定的正文，其他正文作为参考。以 instruction 为准，遵循作者选用的 template 和 explicit_skill。只返回替换正文，不加解释、引号、围栏或新换行。原文中的 ⟦数字⟧ 是不可修改的引用、公式、换行或格式边界，必须原样保留且不改变顺序。不要在选区外或连续标记之间插入文字。保留首尾需要的空格。";
const SETTINGS_FILE: &str = "model.json";
const SETTINGS_LIMIT: usize = 16 << 10;

#[derive(Clone, Default, Deserialize, Serialize)]
struct SavedModel {
    #[serde(default)]
    base: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    key: String,
}

#[derive(Clone, Debug)]
pub struct RevisionContext {
    pub isolated: bool,
    pub template: String,
    pub skill: String,
}
impl Default for RevisionContext {
    fn default() -> Self {
        Self {
            isolated: true,
            template: String::new(),
            skill: String::new(),
        }
    }
}
fn head(s: &str, n: usize) -> &str {
    &s[..s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)]
}
fn tail(s: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    &s[s.char_indices().rev().nth(n - 1).map_or(0, |(i, _)| i)..]
}

pub fn messages(
    selection: &Selection,
    instruction: &str,
    project: &Project,
    context: &RevisionContext,
) -> Result<Value> {
    scoped_messages(selection, instruction, Some(project), context)
}

fn scoped_messages(
    selection: &Selection,
    instruction: &str,
    project: Option<&Project>,
    context: &RevisionContext,
) -> Result<Value> {
    ensure!(
        instruction.chars().count() <= 24_000,
        "本次提示最多 24000 个字符。"
    );
    let mut details = json!({
        "instruction": if instruction.trim().is_empty() { DEFAULT_PROMPT } else { instruction.trim() },
        "selection": selection.encoded(),
        "protected": selection.anchors.iter().enumerate().map(|(i, a)| json!({"token": anchor(i), "display": head(&a.text, 200), "meaning": a.kind})).collect::<Vec<_>>(),
    });
    if !context.template.is_empty() {
        details["template"] = json!(
            project
                .context("请先打开模板所在的项目。")?
                .templates()?
                .remove(&context.template)
                .context("模板已不存在。")?
        );
    }
    if !context.skill.is_empty() {
        details["explicit_skill"] = json!(
            project
                .context("请先打开技能所在的项目。")?
                .skill(&context.skill)?
        );
    }
    if !context.isolated {
        let blocks = &selection.document.blocks;
        let i = selection.block;
        details["nearby_before"] = json!(
            blocks[i.saturating_sub(2)..i]
                .iter()
                .map(|b| tail(&b.text, 700))
                .collect::<Vec<_>>()
        );
        details["nearby_after"] = json!(
            blocks[i + 1..(i + 3).min(blocks.len())]
                .iter()
                .map(|b| head(&b.text, 700))
                .collect::<Vec<_>>()
        );
        details["same_paragraph_prefix"] =
            json!(tail(&blocks[i].text[..selection.range.start], 700));
        details["same_paragraph_suffix"] = json!(head(&blocks[i].text[selection.range.end..], 700));
        if let Some(project) = project {
            details["project_memory"] = json!(project.memory()?);
        }
    }
    Ok(
        json!([{ "role": "system", "content": SYSTEM }, { "role": "user", "content": serde_json::to_string(&details)? }]),
    )
}

#[derive(Clone)]
pub struct Model {
    base: String,
    pub name: String,
    key: String,
    key_from_env: bool,
}
impl Model {
    pub fn from_env() -> Self {
        let get = |name| env::var(name).unwrap_or_default().trim().to_owned();
        let key = get("WRITER_API_KEY");
        Self {
            base: get("WRITER_BASE_URL"),
            name: get("WRITER_MODEL"),
            key_from_env: !key.is_empty(),
            key,
        }
    }

    /// Load user settings. A non-empty environment variable overrides the
    /// matching saved field, which keeps CI and temporary sessions predictable.
    pub fn load() -> Self {
        let saved = Self::saved().ok().flatten().unwrap_or_default();
        let model = Self::compose(Self::from_env(), saved);
        if model.configured() && model.validate().is_err() {
            Self::empty()
        } else {
            model
        }
    }

    pub fn empty() -> Self {
        Self {
            base: String::new(),
            name: String::new(),
            key: String::new(),
            key_from_env: false,
        }
    }

    fn compose(environment: Self, saved: SavedModel) -> Self {
        let key_from_env = !environment.key.is_empty();
        Self {
            base: prefer(environment.base, saved.base),
            name: prefer(environment.name, saved.name),
            key: prefer(environment.key, saved.key),
            key_from_env,
        }
    }

    /// Whether the active key came from `WRITER_API_KEY`. Such a key is never
    /// copied into `model.json` by [`Self::save_user`].
    pub fn key_from_env(&self) -> bool {
        self.key_from_env
    }

    /// Settings for a local editor. The key is returned only so the settings
    /// dialog can show or replace it; never log these values.
    pub fn parts(&self) -> (&str, &str, &str) {
        (&self.base, &self.name, &self.key)
    }

    /// Persist validated settings in the per-user config directory. The file is
    /// created with the platform's private temporary-file permissions (0600 on
    /// Unix) by the shared atomic writer.
    pub fn save_user(&self) -> Result<()> {
        self.validate()?;
        self.save_to(&crate::config::dir()?)
    }

    pub fn clear_user() -> Result<()> {
        Self::clear_from(&crate::config::dir()?)
    }

    /// Build a model from explicit settings without contacting the service.
    pub fn from_config(base: &str, name: &str, key: &str) -> Result<Self> {
        Self::from_config_with_source(base, name, key, false)
    }

    /// Used by settings UI to keep an environment-provided key active for this
    /// session without writing it to the user configuration file.
    pub fn from_config_with_source(
        base: &str,
        name: &str,
        key: &str,
        key_from_env: bool,
    ) -> Result<Self> {
        let model = Self {
            base: base.trim().into(),
            name: name.trim().into(),
            key: key.trim().into(),
            key_from_env,
        };
        model.validate()?;
        Ok(model)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.base.len() <= 2048 && self.name.len() <= 256 && self.key.len() <= 8192,
            "模型设置过长。"
        );
        ensure!(
            reqwest::header::HeaderValue::from_str(&self.key).is_ok(),
            "密钥包含不支持的字符。"
        );
        self.endpoint()?;
        Ok(())
    }

    fn saved() -> Result<Option<SavedModel>> {
        Self::read_from(&crate::config::dir()?)
    }

    fn read_from(dir: &Path) -> Result<Option<SavedModel>> {
        let path = dir.join(SETTINGS_FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let text = crate::project::read_limited(&path, SETTINGS_LIMIT)?;
        let saved: SavedModel =
            serde_json::from_str(&text).context("模型设置无法读取，请在设置中重新保存。")?;
        Ok(Some(SavedModel {
            base: saved.base.trim().to_owned(),
            name: saved.name.trim().to_owned(),
            key: saved.key.trim().to_owned(),
        }))
    }

    fn save_to(&self, dir: &Path) -> Result<()> {
        let data = serde_json::to_vec_pretty(&SavedModel {
            base: self.base.clone(),
            name: self.name.clone(),
            key: if self.key_from_env {
                String::new()
            } else {
                self.key.clone()
            },
        })?;
        ensure!(data.len() <= SETTINGS_LIMIT, "模型设置过大。");
        fs::create_dir_all(dir).context("无法建立用户配置目录。")?;
        crate::project::atomically(&dir.join(SETTINGS_FILE), &data, None)
    }

    fn clear_from(dir: &Path) -> Result<()> {
        match fs::remove_file(dir.join(SETTINGS_FILE)) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err).context("无法清除模型设置。"),
        }
    }

    pub fn configured(&self) -> bool {
        !self.base.is_empty() && !self.name.is_empty()
    }
    pub fn host(&self) -> String {
        Url::parse(&self.base)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| "未配置端点".into())
    }
    pub fn revise(
        &self,
        selection: &Selection,
        instruction: &str,
        project: &Project,
        context: &RevisionContext,
    ) -> Result<Proposal> {
        self.revise_in(selection, instruction, Some(project), context)
    }

    fn endpoint(&self) -> Result<Url> {
        ensure!(
            self.configured(),
            "请先填写模型端点和模型名，或使用手动修改。"
        );
        let url = Url::parse(&self.base).map_err(|_| anyhow::anyhow!("模型端点地址无效。"))?;
        ensure!(
            (url.scheme() == "https" || (url.scheme() == "http" && is_loopback(&url)))
                && !self.base.chars().any(char::is_control)
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "模型端点必须是 HTTPS 或本机 HTTP，不在地址中放置凭据。"
        );
        let mut url = url;
        let path = url.path().trim_end_matches('/');
        let target = if path.ends_with("/chat/completions") {
            path.to_owned()
        } else {
            format!("{path}/chat/completions")
        };
        url.set_path(&target);
        Ok(url)
    }

    pub fn revise_in(
        &self,
        selection: &Selection,
        instruction: &str,
        project: Option<&Project>,
        context: &RevisionContext,
    ) -> Result<Proposal> {
        let url = self.endpoint()?;
        let loopback = is_loopback(&url);
        let builder = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(75));
        let client = if loopback {
            builder.no_proxy()
        } else {
            builder
        }
        .build()?;
        let payload = scoped_messages(selection, instruction, project, context)?;
        let mut request = client
            .post(url)
            .json(&json!({"model": self.name, "messages": payload}));
        if !self.key.is_empty() {
            request = request.bearer_auth(&self.key);
        }
        let resp = request.send().map_err(|err| {
            let reason = if err.is_timeout() {
                "等待模型响应超时"
            } else if err.is_connect() {
                "无法连接模型端点"
            } else {
                "模型请求失败"
            };
            anyhow::anyhow!("{reason}：{err}。请检查端点、网络和代理；原稿未更改。")
        })?;
        let status = resp.status();
        ensure!(
            status.is_success(),
            "模型端点返回 HTTP {} {}，请检查端点、模型名称和凭据。原稿未更改。",
            status.as_u16(),
            status.canonical_reason().unwrap_or("")
        );
        const LIMIT: usize = 512 * 1024;
        let mut bytes = Vec::new();
        resp.take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .context("无法读取 Chat Completions 响应。")?;
        ensure!(
            bytes.len() <= LIMIT,
            "模型响应超过 512 KB 限制，原稿未更改。"
        );
        let value: Value =
            serde_json::from_slice(&bytes).context("无法读取 Chat Completions 响应。")?;
        let answer = value
            .pointer("/choices/0/message/content")
            .and_then(message_text)
            .context("模型没有返回可用于替换的文字。")?;
        selection.propose(answer.trim_matches(['\r', '\n']))
    }
}

/// Chat Completions normally returns a string, but newer compatible servers
/// use a content-part array. Accept both without guessing at reasoning fields.
fn message_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => {
            let mut text = String::new();
            for part in parts {
                if let Some(part) = part.get("text").and_then(Value::as_str) {
                    text.push_str(part);
                }
            }
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

fn prefer(environment: String, saved: String) -> String {
    if environment.is_empty() {
        saved
    } else {
        environment
    }
}

fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn environment_fields_override_saved_fields() {
        let saved = SavedModel {
            base: "https://saved.example/v1".into(),
            name: "saved-model".into(),
            key: "saved-key".into(),
        };
        assert_eq!(
            Model::compose(Model::empty(), saved.clone()).parts(),
            ("https://saved.example/v1", "saved-model", "saved-key")
        );
        let environment = Model {
            base: "https://env.example/v1".into(),
            name: String::new(),
            key: "env-key".into(),
            key_from_env: true,
        };
        assert_eq!(
            Model::compose(environment, saved).parts(),
            ("https://env.example/v1", "saved-model", "env-key")
        );
    }

    #[test]
    fn chat_content_accepts_string_and_part_arrays() {
        assert_eq!(
            message_text(&json!("A sentence.")),
            Some("A sentence.".into())
        );
        assert_eq!(
            message_text(&json!([
                { "type": "text", "text": "A " },
                { "type": "text", "text": "sentence." }
            ])),
            Some("A sentence.".into())
        );
        assert_eq!(message_text(&json!([{ "type": "image" }])), None);
    }

    #[test]
    fn context_helpers_count_characters_not_bytes() {
        assert_eq!(head("中文🙂abc", 3), "中文🙂");
        assert_eq!(tail("中文🙂abc", 4), "🙂abc");
        assert_eq!(head("中文", 0), "");
        assert_eq!(tail("中文", 0), "");
    }

    #[test]
    fn user_settings_round_trip_and_use_private_file_permissions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let model = Model::from_config(" http://127.0.0.1:11434/v1/ ", " writer ", "token")?;
        assert_eq!(
            model.parts(),
            ("http://127.0.0.1:11434/v1/", "writer", "token")
        );
        model.save_to(dir.path())?;
        let saved = Model::read_from(dir.path())?.context("saved settings")?;
        assert_eq!(saved.base, "http://127.0.0.1:11434/v1/");
        assert_eq!(saved.name, "writer");
        assert_eq!(saved.key, "token");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.path().join(SETTINGS_FILE))?
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "settings file is readable by group/others");
        }
        Model::clear_from(dir.path())?;
        assert!(Model::read_from(dir.path())?.is_none());

        let environment_key =
            Model::from_config_with_source("http://127.0.0.1:11434/v1", "writer", "env-key", true)?;
        environment_key.save_to(dir.path())?;
        assert_eq!(environment_key.parts().2, "env-key");
        assert!(
            Model::read_from(dir.path())?
                .context("saved settings")?
                .key
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn model_endpoint_accepts_tls_or_loopback_but_never_address_credentials() -> Result<()> {
        let expected = "https://example.invalid/proxy%20v1/chat/completions";
        for input in ["https://example.invalid/proxy%20v1/", expected] {
            assert_eq!(
                Model::from_config(input, "model", "token")?
                    .endpoint()?
                    .as_str(),
                expected
            );
        }
        assert!(Model::from_config("http://[::1]:8080/v1", "model", "").is_ok());
        for input in [
            "http://example.invalid/v1",
            "https://user:token@example.invalid/",
            "https://example.invalid/?secret=token",
            "https://example.invalid/#token",
            "file:///tmp/model",
        ] {
            assert!(
                Model::from_config(input, "model", "").is_err(),
                "accepted {input}"
            );
        }
        Ok(())
    }

    #[test]
    fn request_sends_only_visible_scope_and_returns_an_unapplied_proposal() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("POST /v1/chat/completions "));
            let mut size = 0;
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    size = length.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; size];
            reader.read_exact(&mut body).unwrap();
            let json: Value = serde_json::from_slice(&body).unwrap();
            let forwarded = json
                .pointer("/messages/1/content")
                .unwrap()
                .as_str()
                .unwrap();
            assert!(forwarded.contains("A long sentence.") && !forwarded.contains("Private"));
            let message = r#"{"choices":[{"message":{"content":"A crisp sentence."}}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{message}", message.len()).unwrap();
        });
        let tmp = tempfile::tempdir().unwrap();
        let (project, _) = Project::open(tmp.path()).unwrap();
        project.save_memory("Private memory").unwrap();
        let path = tmp.path().join("draft.md");
        let original = "Private neighbor.\n\nA long sentence.\n";
        fs::write(&path, original).unwrap();
        let doc = Document::load(&path).unwrap();
        let model = Model {
            base,
            name: "dummy".into(),
            key: String::new(),
            key_from_env: false,
        };
        let proposed = model
            .revise(
                &doc.select(1, None).unwrap(),
                "改稿",
                &project,
                &RevisionContext::default(),
            )
            .unwrap();
        server.join().unwrap();
        assert_eq!(proposed.after, "A crisp sentence.");
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }
}
