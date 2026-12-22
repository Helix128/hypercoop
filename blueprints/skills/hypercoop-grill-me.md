---
schema_version: 1
kind: skill
id: hypercoop-grill-me
description: Interview me one decision at a time before planning a change. Use when I ask Hypercoop to grill me or challenge a design.
context: main
writes: [specs]
---
# Grill Me

Example request — “Use hypercoop-grill-me to pressure-test our API rate limit.”

Use Grill mode in the sibling `../hypercoop-discovery/SKILL.md` in the main conversation. Read relevant code, tests and existing project contracts first. Resolve factual questions there. Ask about decisions only the user can make.

1. Choose the unresolved decision with the greatest impact on the rest of the design. Ask exactly one question, recommend one answer with a reason and explain its main trade-off. Offer a free answer and wait for the reply.
2. Test that answer against a concrete failure case. Follow dependent decisions before changing topics. Revise your recommendation when evidence changes. Skip settled questions.
3. Stop when no topic in discovery's coverage map is open or partial, or when the user ends the interview. There is no question limit. Summarize decisions, assumptions, open risks and a short acceptance example for each important outcome.

For example, “Should the limit apply per account or per IP? I recommend per account because offices share IP addresses. Anonymous requests would need a separate limit.”

Append each decision to `.hypercoop/interview/<slug>.md` with question, options, recommendation, choice and evidence. Omit secrets. Respect chat-only requests by keeping the log and any assumptions in chat instead. Only when asked to save the plan, confirm the restated request and then use hypercoop-discovery to update the three project contracts and run `hypercoop validate`. Report unresolved blockers. Never approve, claim tasks or start implementation during the interview.
