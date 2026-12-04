//! Which model answers a message. A chat uses the agent's model, a model the owner picked for
//! the chat, or "auto": the provider's light, standard or heavy model, chosen once per message by
//! rules (no extra model call).
//!
//! Prompt caches are per model, so the choice holds for the whole message (every step reuses the
//! cache). It only moves up, when the work needs it: a light model about to change something,
//! repeated tool errors, or a refusal. Teammate chats choose for their own role.

use crate::ai::{Agent, Provider};
use serde_json::Value;

pub const AUTO: &str = "auto";
pub const TIERS: [&str; 3] = ["light", "standard", "heavy"];

/// The model for one message.
#[derive(Clone, Debug, Default)]
pub struct Pick {
    pub model: String,
    pub effort: String,
    /// Set in auto mode.
    pub tier: Option<&'static str>,
    pub why: String,
}

fn rank(t: &str) -> usize {
    TIERS.iter().position(|x| *x == t).unwrap_or(2)
}

pub fn up(t: &str) -> Option<&'static str> {
    TIERS.get(rank(t) + 1).copied()
}

/// The provider's light, standard and heavy models: the owner's choice (AI › Agents › provider),
/// else guessed from the model names.
pub fn tiers(p: &Provider) -> [String; 3] {
    let guess = infer(&p.models);
    let mut out = guess.clone();
    for (i, t) in TIERS.iter().enumerate() {
        if let Some(m) = p.tiers.get(*t).and_then(|v| v.as_str()).map(str::trim).filter(|m| !m.is_empty()) {
            out[i] = m.to_string();
        }
    }
    out
}

/// Guess tiers from names: haiku/mini/nano/flash/-low light, sonnet/-medium standard, opus/pro heavy.
pub fn infer(models: &[String]) -> [String; 3] {
    let find = |keys: &[&str], not: &[&str]| {
        models
            .iter()
            .find(|m| {
                let l = m.to_ascii_lowercase();
                keys.iter().any(|k| l.contains(k)) && !not.iter().any(|k| l.contains(k))
            })
            .cloned()
    };
    let first = models.first().cloned().unwrap_or_default();
    let heavy = find(&["opus", "-pro", "pro-", "fable"], &[]).or_else(|| find(&[""], &["-mini", "-nano", "flash", "haiku", "lite"])).unwrap_or(first);
    let standard = find(&["sonnet", "-medium"], &[]).unwrap_or_else(|| heavy.clone());
    let light = find(&["haiku", "-nano", "-mini", "flash", "-low"], &[]).unwrap_or_else(|| standard.clone());
    [light, standard, heavy]
}

fn effort_rank(e: &str) -> usize {
    match e {
        "low" => 1,
        "medium" => 2,
        "" | "high" => 3,
        "xhigh" => 4,
        _ => 5,
    }
}

/// Effort for a tier (Claude), never above the agent's own setting: light thinks little, standard
/// moderately, heavy at the agent's setting.
pub fn effort_for(tier: &str, agent_effort: &str) -> String {
    let want = match tier {
        "light" => "low",
        "standard" => "medium",
        _ => return agent_effort.to_string(),
    };
    if effort_rank(want) <= effort_rank(agent_effort) {
        want.to_string()
    } else {
        agent_effort.to_string()
    }
}

/// The tier an agent's role needs for real work.
pub fn base_tier(agent: &Agent) -> &'static str {
    let has = |a: &str| agent.abilities.iter().any(|x| x == a);
    let security = agent.skills.iter().any(|s| s == "secure-plugins") && has("review") || agent.name.to_ascii_lowercase().contains("secur");
    if has("code") || security {
        "heavy"
    } else {
        "standard"
    }
}

/// Word starts that mean changing or building something (a request, not a question about it).
const WORK_STEMS: &[&str] = &[
    "build",
    "creat",
    "design",
    "redesign",
    "writ",
    "fix",
    "chang",
    "updat",
    "edit",
    "implement",
    "migrat",
    "convert",
    "import",
    "refactor",
    "review",
    "audit",
    "debug",
    "error",
    "bug",
    "broke",
    "install",
    "deploy",
    "improv",
    "optimi",
    "translat",
    "publish",
    "renam",
    "delet",
    "remov",
    "replac",
    "integrat",
    "setup",
];
const WORK_WORDS: &[&str] = &["add", "make", "set"];
const QUESTION_STARTS: &[&str] = &["what", "how", "why", "where", "which", "who", "when", "is ", "are ", "does", "do ", "can ", "could", "list", "show", "tell me", "explain", "summar"];

/// The tier for one owner message, with a short reason shown in the chat.
/// `prev`: this chat's last tier; `answering`: the message answers the agent's question.
pub fn classify(agent: &Agent, text: &str, attachments: bool, prev: Option<&str>, teammate: bool, answering: bool) -> (&'static str, &'static str) {
    let base = base_tier(agent);
    if teammate {
        return (base, "teammate task for this role");
    }
    let keep = prev.and_then(|p| TIERS.iter().find(|t| **t == p).copied());
    if answering {
        return (keep.unwrap_or(base), "answer to the agent's question");
    }
    let l = text.trim().to_lowercase();
    let n = l.chars().count();
    if n > 1500 {
        return (base, "long brief");
    }
    let work = l.split(|c: char| !c.is_alphanumeric()).any(|w| WORK_WORDS.contains(&w) || WORK_STEMS.iter().any(|s| w.starts_with(s)));
    if work {
        return (base, "build or change request");
    }
    let question = l.ends_with('?') || QUESTION_STARTS.iter().any(|q| l.starts_with(q));
    if question && n < 300 && !attachments {
        return ("light", "short question");
    }
    if n < 40 {
        if let Some(k) = keep {
            return (k, "follow-up");
        }
    }
    let _ = attachments;
    (base, "task for this role")
}

/// Tools that change something: a light or standard model about to call one moves up to the
/// role's tier first.
pub fn is_work_tool(name: &str, risk: Option<&str>) -> bool {
    !matches!(name, "remember" | "forget" | "ask_agent" | "recall" | "use_attachment") && matches!(risk, Some("draft") | Some("ask"))
}

/// The model the chat runs with this message. `choice`: the chat's pick ("" = the agent's).
pub fn pick(p: &Provider, agent: &Agent, choice: &str, tier: impl FnOnce() -> (&'static str, &'static str)) -> Pick {
    let want = if choice.trim().is_empty() { agent.model.trim() } else { choice.trim() };
    if want != AUTO {
        return Pick { model: want.to_string(), effort: agent.effort.clone(), tier: None, why: String::new() };
    }
    let (t, why) = tier();
    at_tier(p, agent, t, why)
}

pub fn at_tier(p: &Provider, agent: &Agent, t: &'static str, why: &str) -> Pick {
    let models = tiers(p);
    Pick { model: models[rank(t)].clone(), effort: effort_for(t, &agent.effort), tier: Some(t), why: why.to_string() }
}

/// Whether the previous message of the chat was the agent asking the owner (ask_owner).
pub fn answering(msgs: &[Value], question_mark: &str) -> bool {
    let n = msgs.len();
    n >= 2 && msgs[n - 2]["role"] == "tool" && msgs[n - 2]["results"].as_array().into_iter().flatten().any(|r| r["content"].as_str().is_some_and(|t| t.starts_with(question_mark)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(abilities: &[&str]) -> Agent {
        Agent { name: "A".into(), abilities: abilities.iter().map(|s| s.to_string()).collect(), effort: "".into(), ..Default::default() }
    }

    #[test]
    fn tiers_from_names() {
        let m = |v: &[&str]| infer(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(m(&["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"]), ["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"].map(String::from));
        assert_eq!(m(&["gpt-5", "gpt-5-mini"]), ["gpt-5-mini", "gpt-5", "gpt-5"].map(String::from));
        assert_eq!(m(&["gemini-2.5-pro", "gemini-2.5-flash"]), ["gemini-2.5-flash", "gemini-2.5-pro", "gemini-2.5-pro"].map(String::from));
        assert_eq!(m(&["opus", "sonnet", "haiku"]), ["haiku", "sonnet", "opus"].map(String::from));
        assert_eq!(m(&["llama3"]), ["llama3", "llama3", "llama3"].map(String::from));
    }

    #[test]
    fn messages_routed() {
        let b = agent(&["site", "content", "code"]);
        let w = agent(&["site", "content"]);
        assert_eq!(classify(&b, "Build a reading-progress plugin", false, None, false, false).0, "heavy");
        assert_eq!(classify(&b, "How many posts are there?", false, None, false, false).0, "light");
        assert_eq!(classify(&b, "yes go ahead", false, Some("heavy"), false, false).0, "heavy");
        assert_eq!(classify(&b, "Blue", false, Some("heavy"), false, true).0, "heavy");
        assert_eq!(classify(&w, "Write an About page", false, None, false, false).0, "standard");
        assert_eq!(classify(&b, "What's the site address?", false, None, false, false).0, "light");
        assert_eq!(classify(&b, "Can you add a contact form?", false, None, false, false).0, "heavy");
        assert_eq!(classify(&b, "Why is there an error on checkout?", false, None, false, false).0, "heavy");
        assert_eq!(classify(&w, "anything", false, None, true, false).0, "standard");
        assert_eq!(classify(&b, "anything", false, None, true, false).0, "heavy");
    }

    #[test]
    fn effort_capped_by_agent() {
        assert_eq!(effort_for("light", ""), "low");
        assert_eq!(effort_for("standard", "low"), "low");
        assert_eq!(effort_for("standard", "max"), "medium");
        assert_eq!(effort_for("heavy", "xhigh"), "xhigh");
    }

    #[test]
    fn auto_only_when_chosen() {
        let p = Provider { models: vec!["claude-opus-5-5".into(), "claude-haiku-5-5".into()], ..Default::default() };
        let a = Agent { model: "claude-opus-5-5".into(), ..Default::default() };
        assert_eq!(pick(&p, &a, "", || ("light", "x")).model, "claude-opus-5-5");
        let p2 = pick(&p, &a, AUTO, || ("light", "short question"));
        assert_eq!((p2.model.as_str(), p2.tier), ("claude-haiku-5-5", Some("light")));
        assert!(is_work_tool("write_file", Some("draft")) && !is_work_tool("read_file", Some("read")) && !is_work_tool("remember", Some("draft")));
    }
}
