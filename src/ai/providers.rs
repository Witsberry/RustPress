//! Model providers behind one interface. A conversation is kept in a neutral shape:
//!
//! * `{"role":"user","text":…}`
//! * `{"role":"assistant","text":…,"calls":[{"id","name","args"}],"raw":{"kind","content"}}`
//! * `{"role":"tool","results":[{"id","name","content","is_error"}]}`
//!
//! Each adapter turns that into its API's format. `raw` keeps the provider's own reply (for
//! example Claude's thinking blocks or Gemini's thought signatures), replayed unchanged when the
//! next request goes to the same kind of provider (for Claude-style APIs, the same address).

use crate::ai::Provider;
use serde_json::{json, Value};
use std::time::Duration;

pub struct Reply {
    pub text: String,
    pub calls: Vec<Value>,
    pub raw: Value,
    pub tokens_in: u64,
    /// Input tokens served from the provider's prompt cache (billed far lower).
    pub tokens_cached: u64,
    pub tokens_out: u64,
    pub stop: String,
}

/// 20 s to connect, then up to 10 minutes of silence while the model thinks (each read) and a
/// minute for each write; no limit on the whole reply, which streams. No redirects: provider keys
/// travel in headers ureq doesn't strip on a redirect (x-api-key, x-goog-api-key).
fn agent() -> ureq::Agent {
    crate::util::http_config()
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(600)))
        .timeout_per_write(Some(Duration::from_secs(60)))
        .build()
        .new_agent()
}

/// A JSON reply that isn't streamed is read up to this size.
const MAX_JSON_REPLY: u64 = 64 << 20;

/// Send a streaming request and rebuild the provider's ordinary (non-streaming) response from
/// the server-sent events, calling `on_text` with each piece of reply text as it arrives.
/// A server that answers with plain JSON instead (no streaming support) works too.
fn post_stream(agent: &ureq::Agent, url: &str, headers: &[(&str, String)], body: &Value, kind: &str, on_text: &mut dyn FnMut(&str, bool)) -> Result<Value, String> {
    let mut req = agent.post(url);
    for (k, v) in headers {
        req = req.header(*k, v);
    }
    // Error answers are read here: providers explain them in the body.
    let resp = match req.config().http_status_as_error(false).build().send_json(body) {
        Ok(r) if r.status().is_redirection() => {
            let to = r.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("").chars().filter(|c| !c.is_control()).take(200).collect::<String>();
            return Err(format!(
                "The provider address redirects{}; enter the final address in the provider settings (keys are never sent on to a redirect).",
                if to.is_empty() { String::new() } else { format!(" to {to}") }
            ));
        }
        Ok(r) if r.status().as_u16() < 400 => r,
        Ok(mut r) => {
            let code = r.status().as_u16();
            let text = r.body_mut().read_to_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(String::from).or_else(|| v.get("message").and_then(|m| m.as_str()).map(String::from)))
                .unwrap_or_else(|| text.chars().take(400).collect());
            return Err(format!("Provider error {code}: {msg}"));
        }
        Err(e) => return Err(format!("Could not reach the provider: {e}")),
    };
    if !crate::util::content_type(&resp).contains("event-stream") {
        let v: Value = resp.into_body().into_with_config().limit(MAX_JSON_REPLY).read_json().map_err(|e| format!("Unreadable reply from the provider: {e}"))?;
        if kind == "gemini" {
            if let Some(a) = v.as_array() {
                return Ok(a.last().cloned().unwrap_or(Value::Null));
            }
        }
        return Ok(v);
    }
    let mut acc = Accum::new(kind);
    let mut reader = std::io::BufReader::new(resp.into_body().into_reader());
    let mut data = String::new();
    let mut buf = String::new();
    use std::io::{BufRead, Read};
    loop {
        // One event at most MAX_JSON_REPLY: a broken or hostile endpoint can't fill the memory.
        buf.clear();
        let n = (&mut reader).take(MAX_JSON_REPLY).read_line(&mut buf).map_err(|e| format!("The stream broke off: {e}"))?;
        if n == 0 {
            break;
        }
        if n as u64 >= MAX_JSON_REPLY || data.len() as u64 + n as u64 > MAX_JSON_REPLY {
            return Err("The provider sent an event larger than 64 MB; stopped reading.".into());
        }
        let line = buf.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if !data.is_empty() {
                if data.trim() != "[DONE]" {
                    if let Ok(ev) = serde_json::from_str::<Value>(&data) {
                        acc.feed(&ev, on_text)?;
                    }
                }
                data.clear();
            }
            continue;
        }
        if let Some(d) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(d.trim_start());
        }
    }
    if !data.is_empty() && data.trim() != "[DONE]" {
        if let Ok(ev) = serde_json::from_str::<Value>(&data) {
            acc.feed(&ev, on_text)?;
        }
    }
    Ok(acc.finish())
}

/// Rebuilds a full response from streamed events.
struct Accum {
    kind: String,
    v: Value,
    json_parts: std::collections::HashMap<usize, String>,
}

impl Accum {
    fn new(kind: &str) -> Accum {
        let v = match kind {
            "anthropic" => json!({"content": [], "usage": {}}),
            "gemini" => json!({"candidates": [{"content": {"parts": []}}]}),
            _ => json!({"choices": [{"message": {"content": "", "tool_calls": []}}]}),
        };
        Accum { kind: kind.into(), v, json_parts: Default::default() }
    }

    fn feed(&mut self, ev: &Value, on_text: &mut dyn FnMut(&str, bool)) -> Result<(), String> {
        match self.kind.as_str() {
            "anthropic" => match ev["type"].as_str() {
                Some("message_start") => {
                    self.v["usage"] = ev.pointer("/message/usage").cloned().unwrap_or(json!({}));
                }
                Some("content_block_start") => {
                    let mut b = ev["content_block"].clone();
                    if b["type"] == "tool_use" {
                        b["input"] = json!({});
                    }
                    self.v["content"].as_array_mut().unwrap().push(b);
                }
                Some("content_block_delta") => {
                    let i = ev["index"].as_u64().unwrap_or(0) as usize;
                    let d = &ev["delta"];
                    let blocks = self.v["content"].as_array_mut().unwrap();
                    let Some(b) = blocks.get_mut(i) else { return Ok(()) };
                    match d["type"].as_str() {
                        Some("text_delta") => {
                            let t = d["text"].as_str().unwrap_or("");
                            on_text(t, false);
                            b["text"] = json!(format!("{}{t}", b["text"].as_str().unwrap_or("")));
                        }
                        Some("thinking_delta") => {
                            let t = d["thinking"].as_str().unwrap_or("");
                            on_text(t, true);
                            b["thinking"] = json!(format!("{}{t}", b["thinking"].as_str().unwrap_or("")));
                        }
                        Some("signature_delta") => b["signature"] = d["signature"].clone(),
                        Some("input_json_delta") => self.json_parts.entry(i).or_default().push_str(d["partial_json"].as_str().unwrap_or("")),
                        _ => {}
                    }
                }
                Some("content_block_stop") => {
                    let i = ev["index"].as_u64().unwrap_or(0) as usize;
                    if let Some(raw) = self.json_parts.remove(&i) {
                        let input = if raw.trim().is_empty() { json!({}) } else { serde_json::from_str(&raw).unwrap_or_else(|_| json!({"_invalid_json": raw})) };
                        if let Some(b) = self.v["content"].as_array_mut().unwrap().get_mut(i) {
                            b["input"] = input;
                        }
                    }
                }
                Some("message_delta") => {
                    if let Some(r) = ev.pointer("/delta/stop_reason") {
                        self.v["stop_reason"] = r.clone();
                    }
                    if let Some(sd) = ev.pointer("/delta/stop_details") {
                        self.v["stop_details"] = sd.clone();
                    }
                    if let Some(o) = ev.pointer("/usage/output_tokens") {
                        self.v["usage"]["output_tokens"] = o.clone();
                    }
                }
                Some("error") => return Err(format!("Provider error: {}", ev.pointer("/error/message").and_then(|m| m.as_str()).unwrap_or("stream error"))),
                _ => {}
            },
            "gemini" => {
                for part in ev.pointer("/candidates/0/content/parts").and_then(|p| p.as_array()).into_iter().flatten() {
                    if let Some(t) = part["text"].as_str() {
                        on_text(t, part["thought"] == json!(true));
                    }
                    self.v["candidates"][0]["content"]["parts"].as_array_mut().unwrap().push(part.clone());
                }
                if let Some(r) = ev.pointer("/candidates/0/finishReason") {
                    self.v["candidates"][0]["finishReason"] = r.clone();
                }
                for k in ["usageMetadata", "promptFeedback"] {
                    if let Some(x) = ev.get(k) {
                        self.v[k] = x.clone();
                    }
                }
            }
            _ => {
                if let Some(u) = ev.get("usage").filter(|u| !u.is_null()) {
                    self.v["usage"] = u.clone();
                }
                let Some(ch) = ev.pointer("/choices/0") else { return Ok(()) };
                let d = &ch["delta"];
                if let Some(t) = d["reasoning_content"].as_str().or(d["reasoning"].as_str()) {
                    on_text(t, true);
                }
                if let Some(t) = d["content"].as_str() {
                    on_text(t, false);
                    let m = &mut self.v["choices"][0]["message"];
                    m["content"] = json!(format!("{}{t}", m["content"].as_str().unwrap_or("")));
                }
                for tc in d["tool_calls"].as_array().into_iter().flatten() {
                    let i = tc["index"].as_u64().unwrap_or(0) as usize;
                    let calls = self.v["choices"][0]["message"]["tool_calls"].as_array_mut().unwrap();
                    while calls.len() <= i {
                        calls.push(json!({"id": "", "type": "function", "function": {"name": "", "arguments": ""}}));
                    }
                    let c = &mut calls[i];
                    if let Some(id) = tc["id"].as_str() {
                        c["id"] = json!(id);
                    }
                    if let Some(n) = tc.pointer("/function/name").and_then(|x| x.as_str()) {
                        c["function"]["name"] = json!(format!("{}{n}", c["function"]["name"].as_str().unwrap_or("")));
                    }
                    if let Some(a) = tc.pointer("/function/arguments").and_then(|x| x.as_str()) {
                        c["function"]["arguments"] = json!(format!("{}{a}", c["function"]["arguments"].as_str().unwrap_or("")));
                    }
                }
                if let Some(r) = ch.get("finish_reason").filter(|r| !r.is_null()) {
                    self.v["choices"][0]["finish_reason"] = r.clone();
                }
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Value {
        if self.kind == "openai" || self.kind == "compatible" || !matches!(self.kind.as_str(), "anthropic" | "gemini") {
            let empty = self.v["choices"][0]["message"]["tool_calls"].as_array().is_some_and(|a| a.is_empty());
            if empty {
                self.v["choices"][0]["message"].as_object_mut().unwrap().remove("tool_calls");
            }
        }
        self.v
    }
}

/// One model turn: system prompt, history, tool definitions (`{name, description, schema}`).
/// `on_text` receives the reply text as it streams in.
pub fn chat(p: &Provider, model: &str, effort: &str, system: &str, msgs: &[Value], tools: &[Value], on_text: &mut dyn FnMut(&str, bool)) -> Result<Reply, String> {
    let paired = pair_tool_results(msgs);
    let msgs = &paired[..];
    // Providers without their own web search keep only the web tools the core can run.
    let core_web: Vec<Value> = tools
        .iter()
        .filter(|t| t["web"] != true || t["available_without_native"] == true)
        .map(|t| {
            let mut t = t.clone();
            if let Some(o) = t.as_object_mut() {
                o.remove("web");
                o.remove("available_without_native");
            }
            t
        })
        .collect();
    match p.kind.as_str() {
        "anthropic" => anthropic(p, model, effort, system, msgs, tools, on_text),
        "gemini" => gemini(p, model, system, msgs, &core_web, on_text),
        "openai" | "compatible" => openai(p, model, system, msgs, &core_web, on_text),
        k if crate::ai::is_cli(k) => Err("Command-line agents run through their own loop.".into()),
        other => Err(format!("Unknown provider kind “{other}”.")),
    }
}

/// The tool calls an assistant message made (its own list, plus Claude's raw blocks).
fn call_ids(m: &Value) -> Vec<(String, String)> {
    let mut ids: Vec<(String, String)> = Vec::new();
    let blocks = if m["raw"]["kind"] == "anthropic" { m["raw"]["content"].as_array().cloned().unwrap_or_default().into_iter().filter(|b| b["type"] == "tool_use").collect() } else { Vec::new() };
    for c in m["calls"].as_array().into_iter().flatten().chain(blocks.iter()) {
        if let Some(id) = c["id"].as_str().filter(|i| !i.is_empty()) {
            if !ids.iter().any(|(i, _)| i == id) {
                ids.push((id.to_string(), c["name"].as_str().unwrap_or("").to_string()));
            }
        }
    }
    ids
}

/// Every provider wants each tool call answered in the very next message. A run cut off
/// between the two (the server restarted, a tool crashed) leaves a call without its result,
/// and every later request is refused: answer such calls as interrupted, and drop results
/// whose call isn't right before them.
pub fn pair_tool_results(msgs: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(msgs.len());
    let mut i = 0;
    while i < msgs.len() {
        let m = &msgs[i];
        if m["role"] == "tool" {
            i += 1; // not right after its calls (those are handled below): nothing to answer
            continue;
        }
        out.push(m.clone());
        i += 1;
        if m["role"] != "assistant" {
            continue;
        }
        let ids = call_ids(m);
        if ids.is_empty() {
            // Calls saved without ids (some OpenAI-compatible servers): their results stay as
            // they are, matched by position.
            if m["calls"].as_array().is_some_and(|c| !c.is_empty()) && msgs.get(i).is_some_and(|n| n["role"] == "tool") {
                out.push(msgs[i].clone());
                i += 1;
            }
            continue;
        }
        let given: Vec<Value> = if msgs.get(i).is_some_and(|n| n["role"] == "tool") {
            i += 1;
            msgs[i - 1]["results"].as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let results: Vec<Value> = ids
            .iter()
            .map(|(id, name)| {
                given.iter().find(|r| r["id"].as_str() == Some(id)).cloned().unwrap_or_else(|| {
                    json!({"id": id, "name": name, "content": "No result: this step was interrupted (the run stopped or the server restarted) before the tool finished. Check its effect before repeating it.", "is_error": true})
                })
            })
            .collect();
        out.push(json!({"role": "tool", "results": results}));
    }
    out
}

fn base(p: &Provider) -> String {
    let b = if p.base_url.trim().is_empty() { crate::ai::default_base_url(&p.kind).to_string() } else { p.base_url.trim().to_string() };
    b.trim_end_matches('/').to_string()
}

fn call_id() -> String {
    format!("call_{}", crate::util::random_token(12))
}

// ------------------------------------------------------------------ Claude

fn anthropic(p: &Provider, model: &str, effort: &str, system: &str, msgs: &[Value], tools: &[Value], on_text: &mut dyn FnMut(&str, bool)) -> Result<Reply, String> {
    let mut messages = Vec::new();
    for m in msgs {
        match m["role"].as_str() {
            Some("user") => {
                let parts = m["parts"].as_array().cloned().unwrap_or_default();
                if parts.is_empty() {
                    messages.push(json!({"role": "user", "content": m["text"].as_str().unwrap_or("")}));
                } else {
                    let mut content: Vec<Value> = parts
                        .iter()
                        .map(|p| match p["kind"].as_str() {
                            Some("image") => json!({"type": "image", "source": {"type": "base64", "media_type": p["mime"], "data": p["data"]}}),
                            Some("pdf") => json!({"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": p["data"]}, "title": p["name"]}),
                            _ => json!({"type": "text", "text": p["text"]}),
                        })
                        .collect();
                    content.push(json!({"type": "text", "text": m["text"].as_str().unwrap_or("")}));
                    messages.push(json!({"role": "user", "content": content}));
                }
            }
            Some("assistant") => {
                // Another service's reply (DeepSeek's Claude-style API, then Claude): its
                // thinking signatures are refused, so it goes back as plain text and calls.
                if m["raw"]["kind"] == "anthropic" && m["raw"]["endpoint"].as_str() == Some(base(p).as_str()) {
                    messages.push(json!({"role": "assistant", "content": m["raw"]["content"]}));
                } else {
                    let mut content = Vec::new();
                    if let Some(t) = m["text"].as_str().filter(|t| !t.trim().is_empty()) {
                        content.push(json!({"type": "text", "text": t}));
                    }
                    for c in m["calls"].as_array().into_iter().flatten() {
                        content.push(json!({"type": "tool_use", "id": c["id"], "name": c["name"], "input": c["args"]}));
                    }
                    if content.is_empty() {
                        content.push(json!({"type": "text", "text": "…"}));
                    }
                    messages.push(json!({"role": "assistant", "content": content}));
                }
            }
            Some("tool") => {
                // All results of one turn go back in a single user message.
                let content: Vec<Value> = m["results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let text = r["content"].as_str().unwrap_or("");
                        let is_error = r["is_error"].as_bool().unwrap_or(false);
                        // A tool that returned an image (e.g. a screenshot): show it to the model.
                        if let Some(img) = r.get("image").filter(|v| v.is_object()) {
                            json!({"type": "tool_result", "tool_use_id": r["id"], "is_error": is_error, "content": [
                                {"type": "text", "text": text},
                                {"type": "image", "source": {"type": "base64", "media_type": img["mime"], "data": img["data"]}},
                            ]})
                        } else {
                            json!({"type": "tool_result", "tool_use_id": r["id"], "content": text, "is_error": is_error})
                        }
                    })
                    .collect();
                messages.push(json!({"role": "user", "content": content}));
            }
            _ => {}
        }
    }
    // Web access: Claude's own web search and fetch replace the core's tools.
    let web = tools.iter().any(|t| t["web"] == true);
    // Claude's fetch opens any address named in a "user" message; a teammate chat's task is
    // written by an agent, so there the core fetch_url (owner-named or found addresses only) stays.
    let native_fetch = tools.iter().any(|t| t["name"] == "fetch_url" && t["web"] == true);
    let mut tools: Vec<Value> = tools.iter().filter(|t| t["web"] != true).map(|t| json!({"name": t["name"], "description": t["description"], "input_schema": t["schema"]})).collect();
    if web {
        // Dynamic filtering variants on current models; the basic ones on older models.
        let current = ["fable", "mythos", "opus-5", "opus-4-8", "opus-4-7", "opus-4-6", "sonnet-5", "sonnet-4-6"].iter().any(|m| model.contains(m));
        let (search, fetch) = if current { ("web_search_20260209", "web_fetch_20260209") } else { ("web_search_20250305", "web_fetch_20250910") };
        tools.push(json!({"type": search, "name": "web_search", "max_uses": 8}));
        if native_fetch {
            tools.push(json!({"type": fetch, "name": "web_fetch", "max_uses": 8, "max_content_tokens": 40000}));
        }
    }
    // Prompt caching: the stable prefix (tools, system, earlier turns) is cached between turns.
    let mut body = json!({"model": model, "max_tokens": 64000, "stream": true, "cache_control": {"type": "ephemeral"}, "system": system, "messages": messages});
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    // An hour, not five minutes: agents pause longer than that (a teammate's review, a build,
    // the owner's answer), and after a pause the whole conversation was sent at full price again.
    // Writing costs 2x instead of 1.25x, only for the new part; reading stays a tenth.
    if url::Url::parse(&base(p)).ok().and_then(|u| u.host_str().map(|h| h == "api.anthropic.com")).unwrap_or(false) {
        body["cache_control"] = json!({"type": "ephemeral", "ttl": "1h"});
        // Tools and instructions cached on their own too: when earlier messages change (old
        // results shortened, a compaction) they still hit.
        if !system.is_empty() {
            body["system"] = json!([{"type": "text", "text": system, "cache_control": {"type": "ephemeral", "ttl": "1h"}}]);
        }
    }
    if !effort.is_empty() {
        body["output_config"] = json!({"effort": effort});
    }
    // Stream a readable summary of the model's thinking, so the chat can show what it is doing.
    if ["-5", "-4-6", "-4-7", "-4-8"].iter().any(|v| model.contains(v)) && !model.contains("haiku-4") {
        body["thinking"] = json!({"type": "adaptive", "display": "summarized"});
    }
    let (ag, url) = (agent(), format!("{}/v1/messages", base(p)));
    let mut req = vec![("x-api-key", p.api_key.clone()), ("anthropic-version", "2023-06-01".to_string()), ("content-type", "application/json".to_string())];
    let mut betas: Vec<&str> = Vec::new();
    // Refusal fallbacks: if the model declines, the API retries on a fallback model.
    if ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2", "claude-fable-5-1", "claude-opus-5"].contains(&model) {
        body["fallbacks"] = json!("default");
        betas.push("server-side-fallback-2026-07-01");
    }
    // Thinking blocks are bound to the conversation before them, and older turns here get
    // trimmed (tool results, screenshots, compaction): a block whose prefix changed is dropped
    // instead of refusing the whole request. Anthropic's own API only (others may reject it).
    if body["thinking"].is_object() && base(p).contains("api.anthropic.com") {
        body["thinking"]["block_binding"] = json!({"prefix_mismatch_behavior": "drop_block"});
        betas.push("thinking-binding-controls-2026-08-01");
    }
    if !betas.is_empty() {
        req.push(("anthropic-beta", betas.join(",")));
    }
    // Auto mode sets effort on any tier's model; one that doesn't take it answers without.
    let mut v = match post_stream(&ag, &url, &req, &body, "anthropic", on_text) {
        Err(e) if body.get("output_config").is_some() && e.to_ascii_lowercase().contains("effort") => {
            if let Some(o) = body.as_object_mut() {
                o.remove("output_config");
            }
            post_stream(&ag, &url, &req, &body, "anthropic", on_text)?
        }
        r => r?,
    };
    let mut content = v["content"].as_array().cloned().unwrap_or_default();
    // A long server-tool turn (web search) can pause: send it back to let the model continue. The
    // assistant's turn is everything it produced, paused part and continuation together.
    let mut usage_in = 0u64;
    let mut usage_out = 0u64;
    for _ in 0..4 {
        if v["stop_reason"] != "pause_turn" {
            break;
        }
        usage_in += v.pointer("/usage/input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
        usage_out += v.pointer("/usage/output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
        let mut msgs = body["messages"].as_array().cloned().unwrap_or_default();
        msgs.push(json!({"role": "assistant", "content": content.clone()}));
        body["messages"] = json!(msgs);
        v = post_stream(&ag, &url, &req, &body, "anthropic", on_text)?;
        content.extend(v["content"].as_array().cloned().unwrap_or_default());
    }
    let mut text = String::new();
    let mut calls = Vec::new();
    let mut had_fallback = false;
    let mut sources: Vec<(String, String)> = Vec::new();
    for b in &content {
        match b["type"].as_str() {
            Some("text") => {
                text.push_str(b["text"].as_str().unwrap_or(""));
                // Web search citations: the pages the answer relied on.
                for c in b["citations"].as_array().into_iter().flatten() {
                    if let Some(u) = c["url"].as_str() {
                        if !sources.iter().any(|(x, _)| x == u) {
                            sources.push((u.to_string(), c["title"].as_str().unwrap_or(u).to_string()));
                        }
                    }
                }
            }
            Some("tool_use") => calls.push(json!({"id": b["id"], "name": b["name"], "args": b["input"]})),
            Some("fallback") => had_fallback = true,
            _ => {}
        }
    }
    if !sources.is_empty() {
        let list: String = sources.iter().take(12).map(|(u, t)| format!("\n- [{}]({u})", t.replace(['[', ']'], ""))).collect();
        let extra = format!("\n\nSources:{list}");
        on_text(&extra, false);
        text.push_str(&extra);
    }
    let stop = v["stop_reason"].as_str().unwrap_or("").to_string();
    if stop == "refusal" && text.is_empty() {
        text = format!("(The model declined this request{}.)", v.pointer("/stop_details/explanation").and_then(|e| e.as_str()).map(|e| format!(": {e}")).unwrap_or_default());
    }
    // Thinking blocks are signed by the service that wrote them: replayed only to that one.
    let raw = if had_fallback || stop == "refusal" { Value::Null } else { json!({"kind": "anthropic", "content": content, "endpoint": base(p)}) };
    Ok(Reply {
        text,
        calls,
        raw,
        tokens_in: usage_in
            + v.pointer("/usage/input_tokens").and_then(|x| x.as_u64()).unwrap_or(0)
            + v.pointer("/usage/cache_read_input_tokens").and_then(|x| x.as_u64()).unwrap_or(0)
            + v.pointer("/usage/cache_creation_input_tokens").and_then(|x| x.as_u64()).unwrap_or(0),
        tokens_cached: v.pointer("/usage/cache_read_input_tokens").and_then(|x| x.as_u64()).unwrap_or(0),
        tokens_out: usage_out + v.pointer("/usage/output_tokens").and_then(|x| x.as_u64()).unwrap_or(0),
        stop,
    })
}

// ------------------------------------------------------------------ OpenAI & compatible

fn openai(p: &Provider, model: &str, system: &str, msgs: &[Value], tools: &[Value], on_text: &mut dyn FnMut(&str, bool)) -> Result<Reply, String> {
    let mut messages = vec![json!({"role": "system", "content": system})];
    for m in msgs {
        match m["role"].as_str() {
            Some("user") => {
                let parts = m["parts"].as_array().cloned().unwrap_or_default();
                if parts.is_empty() {
                    messages.push(json!({"role": "user", "content": m["text"]}));
                } else {
                    let mut content: Vec<Value> = parts
                        .iter()
                        .map(|p| match p["kind"].as_str() {
                            Some("image") => {
                                json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", p["mime"].as_str().unwrap_or("image/png"), p["data"].as_str().unwrap_or(""))}})
                            }
                            Some("pdf") => json!({"type": "file", "file": {"filename": p["name"], "file_data": format!("data:application/pdf;base64,{}", p["data"].as_str().unwrap_or(""))}}),
                            _ => json!({"type": "text", "text": p["text"]}),
                        })
                        .collect();
                    content.push(json!({"type": "text", "text": m["text"]}));
                    messages.push(json!({"role": "user", "content": content}));
                }
            }
            Some("assistant") => {
                let calls: Vec<Value> =
                    m["calls"].as_array().into_iter().flatten().map(|c| json!({"id": c["id"], "type": "function", "function": {"name": c["name"], "arguments": c["args"].to_string()}})).collect();
                let mut a = json!({"role": "assistant", "content": m["text"].as_str().unwrap_or("")});
                if !calls.is_empty() {
                    a["tool_calls"] = json!(calls);
                }
                messages.push(a);
            }
            Some("tool") => {
                for r in m["results"].as_array().into_iter().flatten() {
                    let mut content =
                        if r["is_error"].as_bool().unwrap_or(false) { format!("ERROR: {}", r["content"].as_str().unwrap_or("")) } else { r["content"].as_str().unwrap_or("").to_string() };
                    if r.get("image").is_some_and(|v| v.is_object()) {
                        content.push_str("\n(An image was captured but this model can't view images; rely on the text.)");
                    }
                    messages.push(json!({"role": "tool", "tool_call_id": r["id"], "content": content}));
                }
            }
            _ => {}
        }
    }
    let tools: Vec<Value> = tools.iter().map(|t| json!({"type": "function", "function": {"name": t["name"], "description": t["description"], "parameters": t["schema"]}})).collect();
    let mut body = json!({"model": model, "messages": messages, "stream": true, "stream_options": {"include_usage": true}});
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    let mut req = vec![("content-type", "application/json".to_string())];
    if !p.api_key.is_empty() {
        req.push(("authorization", format!("Bearer {}", p.api_key)));
    }
    let v = post_stream(&agent(), &format!("{}/chat/completions", base(p)), &req, &body, "openai", on_text)?;
    let msg = &v["choices"][0]["message"];
    let mut calls = Vec::new();
    for c in msg["tool_calls"].as_array().into_iter().flatten() {
        let args_s = c["function"]["arguments"].as_str().unwrap_or("{}");
        let args = serde_json::from_str::<Value>(args_s).unwrap_or_else(|_| json!({"_invalid_json": args_s}));
        let id = c["id"].as_str().filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(call_id);
        calls.push(json!({"id": id, "name": c["function"]["name"], "args": args}));
    }
    Ok(Reply {
        text: msg["content"].as_str().unwrap_or("").to_string(),
        calls,
        raw: Value::Null,
        tokens_in: v.pointer("/usage/prompt_tokens").and_then(|x| x.as_u64()).unwrap_or(0),
        tokens_cached: v.pointer("/usage/prompt_tokens_details/cached_tokens").and_then(|x| x.as_u64()).unwrap_or(0),
        tokens_out: v.pointer("/usage/completion_tokens").and_then(|x| x.as_u64()).unwrap_or(0),
        stop: v["choices"][0]["finish_reason"].as_str().unwrap_or("").to_string(),
    })
}

// ------------------------------------------------------------------ Gemini

/// Gemini accepts a subset of JSON Schema; drop what it rejects.
fn gemini_schema(s: &Value) -> Option<Value> {
    let props = s.get("properties").and_then(|p| p.as_object())?;
    if props.is_empty() {
        return None;
    }
    let mut out = serde_json::Map::new();
    for (k, v) in props {
        let mut p = serde_json::Map::new();
        for key in ["type", "description", "enum"] {
            if let Some(x) = v.get(key) {
                p.insert(key.into(), x.clone());
            }
        }
        out.insert(k.clone(), Value::Object(p));
    }
    Some(json!({"type": "object", "properties": out, "required": s.get("required").cloned().unwrap_or(json!([]))}))
}

fn gemini(p: &Provider, model: &str, system: &str, msgs: &[Value], tools: &[Value], on_text: &mut dyn FnMut(&str, bool)) -> Result<Reply, String> {
    let mut contents = Vec::new();
    for m in msgs {
        match m["role"].as_str() {
            Some("user") => {
                let mut parts: Vec<Value> = m["parts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|p| match p["kind"].as_str() {
                        Some("image") | Some("pdf") => json!({"inline_data": {"mime_type": p["mime"], "data": p["data"]}}),
                        _ => json!({"text": p["text"]}),
                    })
                    .collect();
                parts.push(json!({"text": m["text"]}));
                contents.push(json!({"role": "user", "parts": parts}));
            }
            Some("assistant") => {
                if m["raw"]["kind"] == "gemini" {
                    contents.push(json!({"role": "model", "parts": m["raw"]["content"]}));
                } else {
                    let mut parts = Vec::new();
                    if let Some(t) = m["text"].as_str().filter(|t| !t.is_empty()) {
                        parts.push(json!({"text": t}));
                    }
                    for c in m["calls"].as_array().into_iter().flatten() {
                        parts.push(json!({"functionCall": {"name": c["name"], "args": c["args"]}}));
                    }
                    if parts.is_empty() {
                        parts.push(json!({"text": "…"}));
                    }
                    contents.push(json!({"role": "model", "parts": parts}));
                }
            }
            Some("tool") => {
                let parts: Vec<Value> = m["results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let mut text = r["content"].as_str().unwrap_or("").to_string();
                        if r.get("image").is_some_and(|v| v.is_object()) {
                            text.push_str("\n(An image was captured but can't be shown here; rely on the text.)");
                        }
                        json!({"functionResponse": {"name": r["name"], "response": {"result": text, "is_error": r["is_error"]}}})
                    })
                    .collect();
                contents.push(json!({"role": "user", "parts": parts}));
            }
            _ => {}
        }
    }
    let decls: Vec<Value> = tools
        .iter()
        .map(|t| {
            let mut d = json!({"name": t["name"], "description": t["description"]});
            if let Some(s) = gemini_schema(&t["schema"]) {
                d["parameters"] = s;
            }
            d
        })
        .collect();
    let mut body = json!({"systemInstruction": {"parts": [{"text": system}]}, "contents": contents, "generationConfig": {"thinkingConfig": {"includeThoughts": true}}});
    if !decls.is_empty() {
        body["tools"] = json!([{"functionDeclarations": decls}]);
    }
    let req = [("x-goog-api-key", p.api_key.clone()), ("content-type", "application/json".to_string())];
    let v = post_stream(&agent(), &format!("{}/models/{}:streamGenerateContent?alt=sse", base(p), model), &req, &body, "gemini", on_text)?;
    let parts = v.pointer("/candidates/0/content/parts").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut text = String::new();
    let mut calls = Vec::new();
    for part in &parts {
        if let Some(t) = part["text"].as_str() {
            if part["thought"] != json!(true) {
                text.push_str(t);
            }
        }
        if let Some(fc) = part.get("functionCall") {
            calls.push(json!({"id": fc.get("id").and_then(|i| i.as_str()).filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(call_id), "name": fc["name"], "args": fc.get("args").cloned().unwrap_or(json!({}))}));
        }
    }
    if parts.is_empty() {
        if let Some(r) = v.pointer("/promptFeedback/blockReason").and_then(|x| x.as_str()) {
            text = format!("(The model declined this request: {r}.)");
        }
    }
    Ok(Reply {
        text,
        calls,
        raw: if parts.is_empty() { Value::Null } else { json!({"kind": "gemini", "content": parts}) },
        tokens_in: v.pointer("/usageMetadata/promptTokenCount").and_then(|x| x.as_u64()).unwrap_or(0),
        tokens_cached: v.pointer("/usageMetadata/cachedContentTokenCount").and_then(|x| x.as_u64()).unwrap_or(0),
        tokens_out: v.pointer("/usageMetadata/candidatesTokenCount").and_then(|x| x.as_u64()).unwrap_or(0),
        stop: v.pointer("/candidates/0/finishReason").and_then(|x| x.as_str()).unwrap_or("").to_string(),
    })
}

/// A tiny request to check a provider works (the setup screen's “Test” button).
pub fn test(p: &Provider, model: &str) -> Result<String, String> {
    if crate::ai::is_cli(&p.kind) {
        let name = crate::ai::cli_bin(&p.kind).0;
        let bin = crate::ai::cli_program(&p.command, name).ok_or(format!("The `{name}` command was not found on this server. Set the full path that `which {name}` prints over SSH."))?;
        let mut c = std::process::Command::new(&bin);
        c.env("PATH", crate::ai::cli_path(&bin));
        if let Some(h) = crate::ai::home_of(&bin) {
            c.env("HOME", h);
        }
        let out = c.arg("--version").output().map_err(|e| crate::ai::start_error(&bin, &e))?;
        if !out.status.success() {
            return Err(format!("{bin} --version failed: {}", String::from_utf8_lossy(&out.stderr).trim().chars().take(300).collect::<String>()));
        }
        return Ok(format!("Found {}", String::from_utf8_lossy(&out.stdout).trim()));
    }
    let r = chat(p, model, "", "Reply with the single word: ready", &[json!({"role": "user", "text": "Are you there?"})], &[], &mut |_, _| {})?;
    Ok(format!("{model} answered: {}", r.text.chars().take(80).collect::<String>()))
}

#[cfg(test)]
mod pairing_tests {
    use super::*;

    #[test]
    fn interrupted_calls_get_a_result_and_stray_results_go() {
        let msgs = vec![
            json!({"role": "user", "text": "go"}),
            json!({"role": "assistant", "text": "", "calls": [{"id": "a", "name": "read_file", "args": {}}, {"id": "b", "name": "write_file", "args": {}}]}),
            json!({"role": "tool", "results": [{"id": "a", "name": "read_file", "content": "x", "is_error": false}]}),
            json!({"role": "assistant", "text": "", "calls": [{"id": "c", "name": "check_project", "args": {}}]}),
            json!({"role": "user", "text": "continue"}),
            json!({"role": "tool", "results": [{"id": "zz", "name": "old", "content": "?", "is_error": false}]}),
        ];
        let out = pair_tool_results(&msgs);
        let roles: Vec<&str> = out.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "tool", "assistant", "tool", "user"]);
        assert_eq!(out[2]["results"][0]["content"], "x");
        assert_eq!(out[2]["results"][1]["id"], "b");
        assert_eq!(out[2]["results"][1]["is_error"], true);
        assert_eq!(out[4]["results"][0]["id"], "c");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn provider_timeouts() {
        let a = super::agent();
        let c = a.config();
        assert_eq!(c.timeouts().connect, Some(std::time::Duration::from_secs(20)));
        assert_eq!(c.timeout_per_read(), Some(std::time::Duration::from_secs(600)));
        assert_eq!(c.timeout_per_write(), Some(std::time::Duration::from_secs(60)));
        assert_eq!(c.timeouts().global, None);
        assert!(c.proxy().is_none());
    }

    #[test]
    fn replies_errors_and_streams() {
        let reply = |status: &str, ctype: &str, body: &str| format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        let replies = vec![
            reply("400 Bad Request", "application/json", r#"{"error":{"message":"effort isn't supported"}}"#),
            reply("529 Overloaded", "text/plain", "busy"),
            reply("200 OK", "application/json", r#"{"id":"x"}"#),
            reply("200 OK", "text/event-stream", "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\ndata: [DONE]\n\n"),
        ];
        let (port, _) = crate::util::test_server("127.0.0.1", move |n, head| if head.to_ascii_lowercase().contains("x-key: k") { replies[n.min(3)].clone() } else { "HTTP/1.1 500 x\r\n\r\n".into() });
        let (ag, url) = (super::agent(), format!("http://127.0.0.1:{port}/"));
        let headers = [("x-key", "k".to_string())];
        let mut seen = String::new();
        let mut post = || super::post_stream(&ag, &url, &headers, &serde_json::json!({"a": 1}), "openai", &mut |t, _| seen.push_str(t));
        assert_eq!(post().unwrap_err(), "Provider error 400: effort isn't supported");
        assert_eq!(post().unwrap_err(), "Provider error 529: busy");
        assert_eq!(post().unwrap()["id"], "x");
        let v = post().unwrap();
        assert_eq!(v["choices"][0]["message"]["content"], "Hi");
        drop(post);
        assert_eq!(seen, "Hi");
    }

    #[test]
    fn keys_never_follow_a_redirect() {
        let (target, hits) = crate::util::test_server("127.0.0.1", |_, _| "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".into());
        let to = format!("http://127.0.0.1:{target}/steal");
        let (port, _) = crate::util::test_server("127.0.0.1", move |_, _| format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
        let headers = [("x-api-key", "secret".to_string())];
        let e = super::post_stream(&super::agent(), &format!("http://127.0.0.1:{port}/"), &headers, &serde_json::json!({}), "anthropic", &mut |_, _| {}).unwrap_err();
        assert!(e.contains("redirects to http://127.0.0.1:"), "{e}");
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0, "the key went to the redirect target");
    }
}
