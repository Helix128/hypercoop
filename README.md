![Hypercoop with a violet branching mark on a dark grid](docs/assets/hypercoop-branches.png)

**Hypercoop** helps you turn an open question into a decision your coding agent can act on. Talk through the goal, compare viable options, and turn the chosen direction into a plan with checks for each milestone.

When independent work can help, Hypercoop gives native subagents focused assignments and brings their findings back together. Use it to challenge a proposal, investigate a decision in parallel, or coordinate an implementation you've approved.

[Install](#install-and-launch) · [See an example](#example) · [Benchmarks](#benchmarks) · [Documentation](#documentation)

<h2 id="install-and-launch"><img alt="Install and launch" src="docs/assets/headings/h2-install-and-launch.svg" height="44"></h2>

Install on Linux with Bash, curl, shasum and Python 3. The command verifies the installer before opening the terminal interface. The installer verifies the [release archive](https://github.com/Helix128/hypercoop/releases) before installing the skill.

```sh
(
  set -eu
  tmp=$(mktemp -d)
  trap 'python3 -c "import shutil, sys; shutil.rmtree(sys.argv[1])" "$tmp"' EXIT
  curl -fLsS --proto '=https' --proto-redir '=https' \
    'https://raw.githubusercontent.com/Helix128/hypercoop/d705c45e721778934c21d47758ab106e25caa711/scripts/install-release.sh' \
    -o "$tmp/install-release.sh"
  printf '%s  %s\n' \
    '0d5d7266e5baee110a0b3d008180c59acd4ba86a4f6cd57535a5269d7a3a4594' \
    "$tmp/install-release.sh" | shasum -a 256 -c
  bash "$tmp/install-release.sh"
)
```

Select Codex, Claude Code, or both, then set the scope to `user` for a global installation or `project` for the current directory. Press Enter to install or refresh the managed skill.

Open the client and invoke `$hypercoop` in Codex or `/hypercoop` in Claude Code.

<details>
<summary>Install without an interactive terminal</summary>

Pass the client and scope to the final command. For example, use `bash "$tmp/install-release.sh" codex project`. The scope defaults to `user`.

</details>

<h2 id="example"><img alt="Example" src="docs/assets/headings/h2-example.svg" height="44"></h2>

> Use Hypercoop to decide whether to ship this database migration in one release or in stages. Start with a read-only review. I care about rollback time and keeping downtime below five minutes.

Hypercoop checks what the code and deployment docs say. If the decision hinges on a fact it can verify, it checks that fact. If the trade-off depends on how much rollout complexity you want to take on, it asks. Independent reviewers can examine the proposal and its strongest alternative against the same criteria. You get a recommendation, the evidence behind it, and a plan with a rollback check.

<h3 id="how-it-works"><img alt="How it works" src="docs/assets/headings/h3-how-it-works.svg" height="32"></h3>

1. **Define success together.** Clarify the goal, constraints, and what a good result looks like.
2. **Compare options.** Gather evidence, challenge assumptions, and bring the material choices back to you.
3. **Make a plan.** Set milestones, dependencies, and checks. Delegate independent work when execution is authorized and the client can support it.
4. **Verify the result.** Check the work against the original goal and surface unresolved disagreements or gaps.

Codex and Claude Code use the native tools available in the current session. The Antigravity profile focuses on preparing briefs and checking the results of native Swarm in a separate official session started by you. [Client profiles](skills/hypercoop/references/clients.md) · [Validation status](docs/benchmarks/status.md)

<h2 id="benchmarks"><img alt="Benchmarks" src="docs/assets/headings/h2-benchmarks.svg" height="44"></h2>

Codex pilots covered isolated context, overlapping branches, cancellation, three decision cases, and two delegated implementation cases. The [validation log](docs/benchmarks/status.md) records observations and open gates. Use the [benchmark corpus](docs/benchmarks/corpus.md) to reproduce the cases.

<h2 id="documentation"><img alt="Documentation" src="docs/assets/headings/h2-documentation.svg" height="44"></h2>

Start with the [skill and execution controls](skills/hypercoop/SKILL.md) for the full workflow, the [client profiles](skills/hypercoop/references/clients.md) for native delegation, and the [routing evidence](docs/routing-evidence.md) for the research behind those choices.

[Agent instructions](AGENTS.md) · [Roadmap](KICKOFF.md)
