---
paths:
  - "crates/ob-sandbox/**"
  - "crates/ob-hook/src/sandbox.rs"
  - "crates/ob/src/sections.rs"
---

- Keep the `sandbox` section root-only. Never read it from a repo file, so a branch cannot loosen the policy.
- Never block, prompt or change a call from observe mode. A missing `config.yml`, an invalid section or `mode: off` records nothing and lets the call through. A config without the section observes with the defaults.
- Parse the root `config.yml` in the hook only when its text mentions `sandbox` or `webhooks`.
- Store targets only: a host (no path, query or userinfo), a normalised path, a program name or a tool name. Never an argument, a command line or prompt text.
- Record only what a call runs or reaches. Drop data heredocs, ignore a Bash word that holds whitespace (message text), judge the words after `overbridge check ... --`, and record nothing for REPL code (its calls are hooked one by one).
- Allow an MCP server through `sandbox.allow-mcp`, never through a key of its own.
- Keep `ob-sandbox` pure over its inputs: the hook and `ob` do the file I/O.
- Name a workspace's Claude project folders exactly (`ob_fs::claude_project_folder`), never by prefix, and leave out a name another workspace shares.
- Judge a command another program runs from its words (`find -exec`, `fd -x`) as its own invocation. Never put a program that runs code overbridge cannot read (`awk`) in the default `allow-exec`.
- Add a target kind with a case in `access.rs`, `judge.rs` and `event.rs`. A verdict name is a wire name: `allow`, `would-prompt`, `would-block`.
- Do not add `enforce` to `mode` until the prompt flow through the request store exists.
- Record events under `<meta>/sandbox/<ws>.jsonl`; `overbridge sandbox` reads every file there. It is a user command, refused from the next major release: agents do not call it, so it has no native or MCP tool row.
