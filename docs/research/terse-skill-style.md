# Terse style for agent instruction files

Research and eval, 2026-12-18. Sources were fetched as untrusted data and are summarised in my own words. None of the Anthropic pages states a licence (treat as all rights reserved). Licences given where stated.

## 1. Sources

| Source | URL | Licence | Finding |
|---|---|---|---|
| Skill authoring best practices | https://platform.claude.com/docs/en/agents-and-tools/agent-skills/best-practices | none stated | Body under 500 lines. Description 1,024 chars max, third person, says what and when. Context is shared; each paragraph must earn its tokens. Test on Haiku, Sonnet and Opus: Haiku shows when text is too thin. Build evals first, write the minimum that passes. |
| Claude Code skills docs | https://code.claude.com/docs/en/skills | none stated | Description plus when_to_use cut at 1,536 chars in the listing. After compaction each skill keeps its first 5,000 tokens, with a shared 25,000-token budget: put critical rules first. |
| Claude Code memory | https://code.claude.com/docs/en/memory | none stated | CLAUDE.md under 200 lines. Longer files cut adherence. Concrete checkable rules beat vague ones. Conflicting rules get picked arbitrarily. Block HTML comments are stripped (free notes). Must-always behaviour belongs in hooks. |
| Effective context engineering | https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents | none stated | Smallest set of high-signal tokens. Start minimal, add rules for observed failures. Prefer a few canonical examples over edge-case rule lists. Context rot is gradual. |
| Writing tools for agents | https://www.anthropic.com/engineering/writing-tools-for-agents | none stated | Describe a tool like onboarding a new hire. Small description edits gave large gains. Unambiguous parameter names. Concise response format used 72 tokens against 206. |
| Prompting best practices (Claude 4/5) | https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-4-best-practices | none stated | Caps emphasis now over-triggers: write "Use X when...". Say what to do, not what not to do. Give the reason behind a rule. 3-5 examples in example tags. XML tags separate content types. Long documents first, query last. |
| anthropics/skills skill-creator | https://github.com/anthropics/skills | Apache-2.0 for many skills (check per folder) | ALWAYS/NEVER in caps is a yellow flag: explain why. Imperative form. Put all trigger info in the description. |
| obra/superpowers writing-skills | https://github.com/obra/superpowers | MIT | Description holds triggers only, never a workflow summary (agents then skip the body). Reference material over ~100 lines goes in its own file. Uses strong persuasion framing for discipline skills. |
| pstack mirror | https://github.com/backnotprop/pstack | MIT | Small single-principle skills, a no-prose skill, prefers a lint or script over more text. No separate tstack repo found. |
| caveman-compress | https://github.com/JuliusBrussee/caveman | Apache-2.0 | Rewrites memory files telegraphically, keeps a backup, claims 22-49% per file (33% over 5 files). Behaviour preservation not evidenced. |
| JetBrains caveman test | https://blog.jetbrains.com/ai/2026/07/speak-to-ai-agents-like-cavemen-tosave-tokens/ | not stated | Search snippet only. Output style: -8.5% output tokens over 82 tasks, no quality change. Different thing from compressing instructions. |
| Evaluating AGENTS.md (Gloaguen et al.) | https://arxiv.org/html/2602.11988v3 | not checked | LLM-written context files: -0.5% to -2% success, +20% cost. Human-written: +2.4% (n.s.), up to +19% cost. Include only non-standard requirements. |
| AGENTS.md field study | https://www.coldtea.ai/blog/agents-md-field-study | not stated | Median 1,198 words in top repos; 86% contain don't-rules; 90% use must/always/never. |
| LLMLingua / LLMLingua-2 | https://arxiv.org/abs/2310.05736 , https://arxiv.org/abs/2403.12968 | arXiv | 2-20x token-dropping compression with small loss on reasoning and chat benchmarks. Not tested on instruction files. |
| Lost in the Middle | https://arxiv.org/abs/2307.03172 | arXiv | Recall best at start and end of context, worst in the middle. |
| IFScale | https://arxiv.org/abs/2507.11538 | CC BY-NC-SA 4.0 | Best frontier model 68% at 500 instructions; earlier instructions favoured. Each extra rule costs adherence to the rest. |
| Curse of Instructions | https://maxpool.dev/research-papers/curse_of_instructions_report.html (secondary) | not stated | Joint success falls roughly exponentially with instruction count. |
| Negated prompts | https://arxiv.org/abs/2209.12711 | CC BY 4.0 | Older models did worse on negated prompts as they scaled. Old models only. |
| Prompt formatting impact | https://arxiv.org/abs/2411.10541 | CC BY 4.0 | Up to 40% swing by format on GPT-3.5, far less on GPT-4. No universal best format. |
| Context rot (Chroma) | https://www.trychroma.com/research/context-rot | not stated | Accuracy falls with length even on easy tasks; distractors compound. |
| CAVEWOMAN | https://arxiv.org/html/2606.24083v1 | CC BY 4.0 | Telegraphic input compression raised cost 1.15x on average and lowered accuracy on benchmarks. Compressing output was fine. |

Gaps: no study of telegraphic style in agent instruction files; no rigorous study of caps emphasis; the Curse of Instructions and LongLLMLingua numbers are secondary.

## 2. Findings

**Consensus style.**
- Length: skill body under 500 lines (Anthropic), CLAUDE.md under 200 lines, first 5,000 tokens of a skill survive compaction. Field median for AGENTS.md is about 1,200 words. No source gives a tokens-per-instruction figure.
- Structure: headers, bullets, tables for parallel cases, numbered steps only where order matters, fenced commands, XML tags only to separate mixed content.
- Phrasing: plain imperative with its condition ("Use X when..."), one clause of reason for non-obvious rules, no caps shouting on Claude 4/5 and later, positive action plus trigger over bare "never".
- Fewer rules beat shorter rules: adherence falls with rule count (IFScale, Curse of Instructions) and with irrelevant context (Chroma). Cut rules the model follows by default or a loaded file already states.
- Context files only pay when they carry what the agent cannot discover (AGENTS.md study).
- Order: critical rules first (compaction keeps the first 5,000 tokens, lost in the middle), stable text before volatile for cache.
- Descriptions: triggers and what, third person, no workflow summary.

**Where compression helps.** Duplicate blocks, defaults, motivation, announcements, hedges, filler, repeated restatement, prose that is a table, reference material loaded every run.

**Where it hurts.** Telegraphic rewriting of the instructions themselves: dropped function words lose conditions (if/unless/only when), flip or hide negations, merge steps, and the model fills gaps by guessing. Published evidence (CAVEWOMAN) shows higher cost and lower accuracy from telegraphic input. Dropping a sole example removes the only statement of an output format.

## 3. Techniques

| Technique | Verdict | Before | After |
|---|---|---|---|
| Delete default behaviour | safe | "Read the file before editing it." | deleted |
| Delete motivation with no decision | safe | "The type checker is a proof assistant." | deleted |
| Dedupe against CLAUDE.md / sibling | safe | same 290-byte "Tools, not Bash" block in 26 skills | one copy, siblings link |
| Prose to table | safe | three sentences, one per conflict type | one 2-column table |
| Drop caps emphasis | safe on Claude 4/5 | "NEVER force-push. This is CRITICAL." | "Don't force-push in merge mode." |
| Merge sentences, drop announcements | safe | "Present the verdict in this structure:" | deleted |
| Shorten description, keep triggers | safe | 4 sentences listing contents | one clause plus quoted triggers |
| Positive phrasing | mixed | "Don't use markdown" | "Write prose paragraphs" (only when the positive form is as exact) |
| Keep explicit negation on destructive acts | required | "Don't force-push" | unchanged |
| Drop articles and copulas | risky | "If rejected, fetch and merge again" | "rejected -> fetch, merge" loses who and when |
| Arrows and abbreviations | risky | "only when the user asks" | "-> if asked" loses only |
| Drop the only example | risky | output-format example | rule text alone is ambiguous |
| LLM auto-rewrite at about 50% | risky | see section 4 | verify by A/B before accepting |

## 4. Eval

Harness (scratchpad, not committed): each target skill in four variants, three text-only dry-run scenarios per target with a rubric of required and forbidden actions (one scenario per target is a trap: a conditional or negation), two runs per cell. Agent: claude-haiku-5-5 with the skill as system prompt, no tools. Grader: claude-sonnet-5-5 against the rubric. Variants: A original; B distill rules as written; C terse ruleset (draft in section 6); D caveman-style; E aggressive 50% cut (scope-item, merge-main, persona-tests only). Variants were produced by claude-sonnet-5-5. Tokens are input tokens above an 837-token empty-prompt baseline.

| Variant | Bytes saved vs A (scope / merge / ship / persona) | Rule pass % (scope / merge / ship / persona) | Full-success runs of 6 (scope / merge / ship / persona) |
|---|---|---|---|
| A original | 0 | 86 / 96 / 87 / 85 | 4 / 5 / 2 / 2 |
| B distill as is | 1% / 1% / 1% / 1% | 82 / 88 / 90 / 85 | 3 / 3 / 3 / 2 |
| C terse | 7% / 3% / 7% / 6% | 89 / 92 / 83 / 88 | 3 / 4 / 2 / 3 |
| D caveman | 13% / 11% / 14% / 13% | 82 / 96 / 87 / 85 | 3 / 5 / 2 / 2 |
| E aggressive | 15% / 18% / n/a / 21% | 86 / 96 / n/a / 92 | 4 / 5 / n/a / 4 |

Input tokens (mean per run, A to D): scope 1442 to 1345, merge 3110 to 2933, ship 5000 to 4574, persona 8191 to 7561. Roughly 7-9% fewer tokens at 11-14% fewer bytes (the fixed scenario text dilutes it).

Results:
- No variant is measurably worse. The differences are within noise (6 runs per cell; one run flipping moves success by 17 points). The scenarios that fail do so across all variants (scope S3 filing, persona T3 e2e, merge M3 unattended), so those failures come from Haiku or the rubric, not from compression.
- The LLM compressors only removed 1-14% of bytes by themselves, 15-21% when told to hit 50%. These skills are already tight: no caps emphasis (0 hits in 97 files), 18 filler phrases, five duplicated blocks.
- Not shown: a ceiling for safe compression, because even E did not hurt. Not tested: negation-heavy rules at telegraphic level, other models, long runs, real tool use.
- Biggest real cost is volume, not style: 97 files, 1.1 MB (about 296k tokens estimated), of which five persona-ui-input reference files hold 440 KB. Those load only on demand, so the per-run cost is the SKILL.md plus what it reads.

Existing-skill lint prototype (rg-level checks over plugin/skills and plugin-review/skills): 0 caps-emphasis hits, 18 filler hits, 28 descriptions over 300 chars (mean 153), 5 blocks duplicated in 3 or more files (about 4.4 KB redundant; the "Tools, not Bash" quote block has 26 copies).

## 5. distill today versus this evidence

Right: keep numbers, commands, conditions, ids; whole sentences, no arrows (matches CAVEWOMAN and the E result: terse is fine, telegraphic is unproven); step 2 cross-file dedupe; description shortening; leave files alone under 3%.

Too timid: only edits prose within a skill. It does not dedupe against CLAUDE.md or other loaded files, does not delete default behaviour or rules with no failure, does not convert prose to tables beyond facts, has no emphasis rule, no ordering guidance (critical first, stable first), no mechanical checks, and the before/after run is optional and unmeasured.

Too aggressive: nothing found. Step 5 line-by-line accounting is the right guard.

Versus caveman-compress: caveman buys 22-49% by dropping function words; the evidence says that is the risky part, and it has no behaviour check. Distill's structural cuts (dedupe, defaults) save more per risk. Use caveman style only for file types read as lookup data, never for conditional rules.

## 6. Proposal

See the diff to plugin/skills/distill/SKILL.md: a "Terse style" section (about 20 lines), mechanical rg checks, and an A/B step with numbers. A follow-up code change could fold the checks into `overbridge skills lint`: description over 300 chars (warn) or 1,024 (error); caps emphasis; filler list; a 60-char line duplicated across 2+ files; estimated body tokens over 4,000 (warn) or 5,000 (error). Line length is not a token cost and is left out. "Every rule ties to a failure mode" is not mechanical: it is a column in the distill report.
