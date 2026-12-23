# Contributing

Hypercoop is written in Rust (2024 edition). It embeds a `blueprints/` catalog and keeps its dependencies few and buildable offline (`Cargo.lock`). Read [ARCHITECTURE.md](ARCHITECTURE.md) and [AGENTS.md](AGENTS.md) before making changes.

---

## Build and verify

Run these from the repository root (`hypercoop/`):

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo build --locked
./scripts/verify.sh
```

The automated tests run offline. They use temporary directories, `$HYPERCOOP_HOME`, and local `PATH` stubs. They must never run a real AI client (`claude`, `codex`, `agy`, `opencode`) headlessly, and neither may the verification scripts.

---

## Project structure

- `src/`: library modules (`blueprints`, `config`, `contracts`, `dispatch`, `machine`, `specs`, `state`, `usage`, `worktree`) and the CLI/MCP binary (`main`, `mcp`, `init`, `setup`, `doctor`, `emitters/`, `approval`, `status`, `optimize`).
- `blueprints/`: embedded templates for rules (`global.md`, `workflow.md`), `hypercoop-discovery` skill, agent profiles (`architect`, `worker`, `qa-auditor`), and starter contracts (`PRD.md`, `ARCHITECTURE.md`, `TASKS.md`).
- `tests/`: integration suites (`cli.rs`, `dispatch.rs`, `machine.rs`, `worktree_gate.rs`).
- `scripts/`: end-to-end smoke verification (`verify.sh`, `verify.ps1`) and the install helper (`install.sh`).

---

## Pull request checklist

- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, and `./scripts/verify.sh` pass.
- [ ] User-facing identifiers (CLI, MCP, docs, blueprints) use `hypercoop`, `.hypercoop/`, and `hc/`.
- [ ] New or changed `blueprints/` or emitters keep user content in `AGENTS.md` and `CLAUDE.md` intact and still coexist with `hypercompact` (`hypercomp`).
- [ ] No AI client (`claude`, `codex`, `agy`, `opencode`) is run headlessly in tests or scripts.
- [ ] New dependencies and assets are compatible with [GPL-3.0](LICENSE).
