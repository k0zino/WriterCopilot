//! Explicitly opt-in and stateless model requests.

use crate::{
    document::{Proposal, Selection, anchor},
    project::Project,
};
use anyhow::{Context, Result, ensure};
use reqwest::{Url, blocking::Client, redirect::Policy};
use serde_json::{Value, json};
use std::{env, io::Read, time::Duration};

pub const DEFAULT_PROMPT: &str =
    "让所选文字更清楚流畅。保留原意、术语、数字和引用，不增添没有依据的信息。";
const SYSTEM: &str = "你是作者的改稿助手。仅改写 JSON 中 selection 指定的正文，其他正文作为参考。以 instruction 为准，遵循作者选用的 template 和 explicit_skill。只返回替换正文，不加解释、引号、围栏或新换行。原文中的 ⟦数字⟧ 是不可修改的引用、公式、换行或格式边界，必须原样保留且不改变顺序。不要在选区外或连续标记之间插入文字。保留首尾需要的空格。";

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
    &s[s.char_indices()
        .rev()
        .nth(n.saturating_sub(1))
        .map_or(0, |(i, _)| i)..]
}

pub fn messages(
    selection: &Selection,
    instruction: &str,
    project: &Project,
    context: &RevisionContext,
) -> Result<Value> {
    let mut details = json!({
        "instruction": if instruction.trim().is_empty() { DEFAULT_PROMPT } else { instruction.trim() },
        "selection": selection.encoded(),
        "protected": selection.anchors.iter().enumerate().map(|(i, a)| json!({"token": anchor(i), "display": head(&a.text, 200), "meaning": a.kind})).collect::<Vec<_>>(),
    });
    if !context.template.is_empty() {
        details["template"] = json!(
            project
                .templates()?
                .remove(&context.template)
                .context("模板已不存在。")?
        );
    }
    if !context.skill.is_empty() {
        details["explicit_skill"] = json!(project.skill(&context.skill)?);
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
        details["project_memory"] = json!(project.memory()?);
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
}
impl Model {
    pub fn from_env() -> Self {
        let get = |name| env::var(name).unwrap_or_default().trim().to_owned();
        Self {
            base: get("WRITER_BASE_URL"),
            name: get("WRITER_MODEL"),
            key: get("WRITER_API_KEY"),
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
        ensure!(
            self.configured(),
            "先设置 WRITER_BASE_URL 和 WRITER_MODEL。或使用手动修改。"
        );
        let url = Url::parse(&self.base).map_err(|_| anyhow::anyhow!("模型端点地址无效。"))?;
        let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        let http_local = url.scheme() == "http" && loopback;
        ensure!(
            (url.scheme() == "https" || http_local)
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "模型端点必须是 HTTPS 或本机 HTTP，不在地址中放置凭据。"
        );
        let builder = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(75));
        let client = if loopback {
            builder.no_proxy()
        } else {
            builder
        }
        .build()?;
        let payload = messages(selection, instruction, project, context)?;
        let mut request = client
            .post(format!(
                "{}/chat/completions",
                self.base.trim_end_matches('/')
            ))
            .json(&json!({"model": self.name, "messages": payload}));
        if !self.key.is_empty() {
            request = request.bearer_auth(&self.key);
        }
        let resp = request
            .send()
            .map_err(|_| anyhow::anyhow!("无法连接模型端点，或等待响应超时。原稿未更改。"))?;
        ensure!(
            resp.status().is_success(),
            "模型端点返回 HTTP {}，请检查端点、模型名称和凭据。",
            resp.status().as_u16()
        );
        let value: Value = serde_json::from_reader(resp.take(512 * 1024))
            .context("无法读取 Chat Completions 响应。")?;
        let answer = value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .context("模型没有返回可用于替换的文字。")?;
        selection.propose(answer.trim_matches(['\r', '\n']))
    }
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
