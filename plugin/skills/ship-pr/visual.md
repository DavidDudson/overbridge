# 7. Visual evidence (best-effort)

`ext: screenshots` (how to run the UI and capture it).

A change with a visual surface owes a screenshot. Never block the PR on it.

- **Skip, and say why**, when the diff touches no markup, style, story, icon or asset: pure test, type, config, docs and CI changes have nothing to show.
- Find how the repo runs its UI: the `apps` block in `overbridge.yml`, else its `CLAUDE.md`, README or `package.json` scripts. Prefer a component catalogue (Storybook and the like) when a story covers the changed component: no login, faster boot, a stable URL. Fall back to the app for a route, page layout or flow no story renders.
- Never invent a port; use the repo's configured ports. If someone else's server holds them, say so and skip.
- Start the server in the background and poll until it answers, instead of sleeping. If it exits or never answers, use its output as the reason in the summary.
- Capture with the browser tooling you have (the `claude-in-chrome` skill, or `playwright-cli` if installed). **One image per distinct visual change**, framed on the changed element. Before/after when existing UI changed: render the "before" from a throwaway `git worktree add <tmp> origin/<base> --detach` (the stack base for a stacked PR, never a layer below you), never by stashing or switching branches. Drive the UI into the state the change affects (error, empty, hover, disabled), and capture both themes when colours or tokens changed.
- **Login.** Never drive an SSO or MFA flow yourself and never read credentials out of `.env` files. If the app needs a session, ask the user to sign in once, in their own browser tab or the headed window you opened, and wait; if they are away, skip and say so. A saved storage state holds a live session cookie: keep it outside any repo and never paste it anywhere.
- **Attach.** There is no stable public upload API for PR images. Leave the `<!-- screenshots -->` marker in the body, create the PR, then name the PNGs' paths in the final summary so the user can drag them in, and remove the marker from the body yourself. Do not wait for them. If the repo's conventions give an upload snippet, use it verbatim and read the body back to confirm no URL is `null`.
- Stop the server, close the browser session (only tabs you opened) and delete the PNGs after upload. **Never `git add` a screenshot**; remove a stray `.png` from `git status` before any later commit.
