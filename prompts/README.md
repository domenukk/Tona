# Co-Producer Prompt Templates (`prompts/`)

`md-tmpl` prompt templates and strongly-typed frontmatter enums compiled at build time into [`tonalang`](../crates/tonalang/README.md) (`crates/tonalang/src/prompts.rs`).

## Templates

- `agent_system.tmpl.md` — System prompt and `AgentRole` definitions for autonomous Tona composition and arrangement agents.
- `coproducer_system.tmpl.md` — Interactive studio co-producer persona and mix/arrangement guidance rules.
- `inline_edit.tmpl.md` — Surgical AST span edit instructions with `md-tmpl` untrusted-input fencing.
- `tools.tmpl.md` — Tool category metadata and descriptions paired with `#[llm_tool]` schemas in `crates/tonalang/src/agent_tools/`.

## Conventions

- Keep all prompt prose inside `prompts/*.tmpl.md` (never inline inside `.rs` source files).
- Fence untrusted user/peer inputs with `md-tmpl` sanitization filters (`untrusted str`, `sanitize_tokens`, `quarantine`, `fence`, `xml`).
