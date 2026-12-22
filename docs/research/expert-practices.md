# Expert practices

Practices collected on 2026-12-21 for the interview, build and review guidance (AC-075 to AC-080). Each row gives its source and where Hypercoop applies it.

About the evidence:

- "Call" refers to the timestamps of a machine transcript of twitch.tv/videos/2957890644. The transcript has no speaker labels, so who said what is inferred and may be wrong.
- Sources without a link are cited by name only.
- Most of this is practitioner opinion. The measured parts are the two Anthropic studies listed below and arXiv 2512.14012 and 2602.00496.

## Applied

| Practice | Source | Where Hypercoop applies it |
|---|---|---|
| Interview until the request can be written down as a spec, then build from a clean context | Thariq Shihipar (x.com/trq212/status/2005315275026260309), Claude Code best practices, Harper Reed | Clarify First rule, discovery skill, task briefs |
| Find the part that has to be great, build it first and polish last | Call 4:43, 5:31, 5:43 | Discovery, "Core first" |
| Restate the request in the field's terms and have it confirmed | Call 4:58-5:12; pstack `reframe` and `sharpen` | Global rule, "Confirm Before Changes" |
| Settle by running something whatever can be settled that way | pstack `poteto-mode` | Clarify First; candidate runs in discovery |
| Several disposable prototypes, unlike each other and the defaults, behind one switcher | Call 5:38; pstack prototype playbook; Tan, "embrace the slop" | Discovery, "Throwaway versions" |
| Mock up the main flows before a complex build | Shihipar (x.com/trq212/status/2132202069406994826) | Discovery, "Throwaway versions" |
| Ask for references and which part of each matters | Call 4:23, 5:34; Steinberger | Discovery, "Core first" |
| State what is left out and what must stay as it is | xQc playbook (ctlst/xqc-vibe-coding) | Restated request |
| Boundaries in three levels: always, ask first, never | Osmani, on writing a good spec | Discovery, "Core first" |
| Say how ambitious the result should be | Claude Code best practices | Discovery, first-project questions |
| Explain according to how well the user knows the area, not their job title | Anthropic study of Claude Code expertise (400k sessions) | Global rule, "Explanations by Area" |
| Explain changes and terms | Osmani; Anthropic skill-formation trial (52 people) | Global rule, "Explanations by Area" |
| Set up the check before the change | Cherny; Hashimoto; Willison | Worker profile |
| Compare visual work with its reference, with a stopping rule | Call 4:29; ctlst playbook | Worker profile |
| Live controls for values tuned by feel | Call 5:33 | Discovery, development-only panel |
| Riskiest unknown early; small verified steps | pstack `figure-it-out` | Discovery task order; wave loop |
| Split only independent work | Call 5:04, 5:39 | Dispatch and claims |
| Structural changes in their own commits | Kent Beck | Worker profile |
| Watch for loops, unrequested features and disabled or deleted tests | Kent Beck | Worker and auditor profiles |
| After two failed fixes, test the assumption they share | pstack `attack-the-premise` | Worker profile |
| Prove the one fact that makes a change safe | pstack `blast-radius` | Worker profile |
| Review findings need a reproduced failure | pstack `interrogate` | Challenge rounds |
| Fix a repeated mistake by design, type, lint or test, and by a written rule last | pstack `correct`; Hashimoto; OpenAI harness post; Fowler site | Workflow rule, "Lessons" |
| Save corrections so they are not repeated | Call 5:41; Cherny | `docs/LESSONS.md` |
| Keep always-loaded instructions short | OpenAI harness post; Claude Code best practices | Word limits tested on the two rules |

## Left out

- Running 128 agents by default. Its own author warned about the usage cost.
- Shouting and threats in prompts. Studies disagree (arXiv 2510.04950, 2512.12812).
- Expert personas in prompts. Steinberger argues that documents and examples help and titles do not.
- "Think hard", capitals and "keep going". Claude Code's documentation says current models no longer need them.
- Several agents editing one folder. It conflicts with worktree isolation.
- Never stopping to ask the user (pstack). Only the user ends an interview.
- Committing a working version before every large change (stream chat; Copes; Willison). Tasks already commit on their own branches; no rule was added for other work.
- Scheduled clean-up of duplication and dead code (Steinberger; OpenAI harness post). A project can add it as an ordinary task.
