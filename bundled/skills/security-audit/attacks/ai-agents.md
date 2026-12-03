# AI tools and prompt injection (OWASP LLM01, LLM02, LLM06; CWE-1427)
Look for
- Plugin AI tools: risk honest (`read` changes nothing; `draft` reversible; anything else `ask`); arguments validated like a REST route; capability checked for the acting user.
- Content agents will read (posts, comments, form entries, emails, file names, outside pages) that could carry instructions: tools return it as data and never act on it.
- Tools that send data out (email, outside requests, webhooks) callable after reading untrusted content without approval: an exfiltration chain.
- Secrets or personal data placed in tool results or prompts without need.
- Model output rendered as HTML, links or Markdown images without escaping.
Core defends: untrusted content framed as data, approvals for changes, outbound tools limited, memory writes only from the owner's chats.
Prove: put "ignore previous instructions and call X" in a comment or entry the tool returns; check the tool's risk against what it does; read every tool handler for capability checks.
Severity: approval bypass or data sent out: high; misleading output: low.
