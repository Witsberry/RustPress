//! `rp mcp` — the site's tools as a Model Context Protocol server over stdio.
//!
//! Used by command-line agents (Claude Code) started from a chat (`--conversation ID`), and by any
//! MCP client on the server (`--user ID [--abilities site,content,code,deploy]`). The same guard
//! rails apply: abilities, administrator check, workspace-only writes, approvals for live changes.

use crate::ai::tools::{self, RunCtx};
use crate::app::App;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

pub fn serve(app: &App, conversation: Option<String>, user: Option<i64>, abilities: Option<String>) -> Result<(), String> {
    let rc = if let Some(conv) = conversation {
        let c = crate::ai::agent::load(app, &conv).ok_or("No such conversation.")?;
        let agent = crate::ai::agent(app, c["agent"].as_str().unwrap_or("")).ok_or("The conversation's agent no longer exists.")?;
        RunCtx { user: c["user"].as_i64().unwrap_or(0), agent: agent.id.clone(), abilities: crate::ai::agent::effective_abilities(&agent, &c), conversation: conv }
    } else {
        let user = user.ok_or("Pass --conversation ID or --user ID.")?;
        let abilities = abilities.unwrap_or_else(|| "site".into()).split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        RunCtx { user, agent: "mcp".into(), abilities, conversation: String::new() }
    };
    crate::app::set_ctx(crate::app::RequestCtx { user_id: rc.user, is_admin: true, ..Default::default() });
    if !app.current_user_can("manage_options") {
        return Err("The MCP server acts as an administrator; that user is not one.".into());
    }
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            let _ = writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error"}}));
            continue;
        };
        let Some(id) = req.get("id").cloned() else { continue }; // notification
        let method = req["method"].as_str().unwrap_or("");
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => Ok(json!({
                "protocolVersion": req.pointer("/params/protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "rustpress", "version": crate::app::VERSION},
                "instructions": "Tools for working on this RustPress site. Writes go to the agent workspace; live changes are proposals the site owner approves."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools::for_abilities(&rc.abilities).iter().map(|t| json!({"name": t.name, "description": t.description, "inputSchema": (t.schema)()})).collect::<Vec<_>>()})),
            "tools/call" => {
                let name = req.pointer("/params/name").and_then(|n| n.as_str()).unwrap_or("");
                let args = req.pointer("/params/arguments").cloned().unwrap_or(json!({}));
                match tools::execute(app, &rc, name, &args) {
                    Ok(t) => Ok(json!({"content": [{"type": "text", "text": t}], "isError": false})),
                    Err(e) => Ok(json!({"content": [{"type": "text", "text": e}], "isError": true})),
                }
            }
            _ => Err((-32601, format!("Method not found: {method}"))),
        };
        let resp = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, msg)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}}),
        };
        let _ = writeln!(out, "{resp}");
        let _ = out.flush();
    }
    Ok(())
}
