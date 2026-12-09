# Contributing

Hypercoop is implemented in Rust (2024 edition) with an embedded `blueprints/` catalog and minimal offline dependencies (`Cargo.lock`). Read [ARCHITECTURE.md](ARCHITECTURE.md) and [AGENTS.md](AGENTS.md) before making changes.

---

## Build & Verify (Non-Headless)

Run all checks from the repository root (`hypercoop/`):

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo build --locked
./scripts/verify.sh
```

All automated tests run strictly offline using temporary directories, `$HYPERCOOP_HOME`, and local `PATH` stubs/shims. Never execute real AI clients (`claude`, `codex`, `agy`) headlessly inside automated tests or verification scripts.

---

## Project Structure

- `src/` — Library modules (`ab_eval`, `blueprints`, `config`, `contracts`, `dispatch`, `specs`, `state`, `usage`, `worktree`) and CLI/MCP binary (`main`, `mcp`, `init`, `setup`, `doctor`, `emitters/`, `approval`, `status`, `optimize`).
- `blueprints/` — Embedded templates for rules (`global.md`, `workflow.md`), `discovery` skill, agent profiles (`architect`, `worker`, `qa-auditor`), and starter contracts (`PRD.md`, `ARCHITECTURE.md`, `TASKS.md`).
- `tests/` — Integration suites (`cli.rs`, `ab_eval_and_dispatch.rs`, `worktree_gate.rs`).
- `scripts/` — End-to-end smoke verification (`verify.sh`, `verify.ps1`) and install helpers (`install.sh`, `install.ps1`).

---

## Pull Request Checklist

- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, and `./scripts/verify.sh` pass.
- [ ] All user-facing identifiers (CLI, MCP, docs, blueprints) use `hypercoop` / `.hypercoop/` / `hc/`.
- [ ] New or modified `blueprints/` or emitters preserve user content in `AGENTS.md` / `CLAUDE.md` and coexist with `hypercompact` (`hypercomp`).
- [ ] No AI clients (`claude`, `codex`, `agy`) are executed headlessly in tests or scripts.
- [ ] New dependencies or assets remain compatible with [GPL-3.0](LICENSE).
