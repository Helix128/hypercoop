#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
BIN="$TARGET_DIR/debug/hypercoop"

cd "$REPO_ROOT"

cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo build --locked

if [[ ! -x "$BIN" ]]; then
  echo "Expected built binary at $BIN" >&2
  exit 1
fi

SMOKE="$(mktemp -d "${TMPDIR:-/tmp}/hypercoop-smoke.XXXXXX")"
cleanup() {
  rm -rf "$SMOKE"
}
trap cleanup EXIT

export PATH="$TARGET_DIR/debug:$PATH"

pushd "$SMOKE" >/dev/null

git init
git config user.name "Smoke Test"
git config user.email "smoke@example.com"

"$BIN" init --target all
"$BIN" status

"$BIN" setup --target codex --dry-run
if [[ -e .codex/config.toml ]]; then
  echo "setup --dry-run unexpectedly wrote .codex/config.toml" >&2
  exit 1
fi

set +e
HYPERCOOP_HOME="$SMOKE/home" "$BIN" doctor
doctor_rc=$?
set -e
if [[ "$doctor_rc" -ne 1 ]]; then
  echo "Expected doctor to return 1 in unconfigured smoke dir, got $doctor_rc" >&2
  exit 1
fi

cat > docs/PRD.md <<'EOF'
## Objective
Smoke test Hypercoop v0.2 parallel workflow.
## Scope
Two independent file tasks.
## Out of Scope
Network operations.
## User Stories
As a user, I want two tasks to run in parallel worktrees.
## Edge Cases
Not applicable: deterministic smoke test.
## Acceptance Criteria
- AC-001: File a.txt exists.
- AC-002: File b.txt exists.
EOF

cat > docs/ARCHITECTURE.md <<'EOF'
## Stack
Plain text artifacts in Git.
## Directory Structure
src/
## Data Model
Not applicable: no structured state beyond files.
## API/CLI Contracts
Not applicable: smoke test.
EOF

cat > docs/TASKS.md <<'EOF'
## Tasks
- [ ] T001: Create a.txt | depends: - | accepts: AC-001 | files: src/a.txt
- [ ] T002: Create b.txt | depends: - | accepts: AC-002 | files: src/b.txt
EOF

git add .
git commit -m "initial contracts"

"$BIN" validate

set +e
"$BIN" validate --strict
strict_rc=$?
set -e
if [[ "$strict_rc" -ne 1 ]]; then
  echo "Expected validate --strict to return 1 without approval, got $strict_rc" >&2
  exit 1
fi

"$BIN" ready --json
"$BIN" claim T001 --owner smoke-worker --json

mkdir -p .hypercoop/worktrees/T001/src
printf 'hello a\n' > .hypercoop/worktrees/T001/src/a.txt
git -C .hypercoop/worktrees/T001 add src/a.txt
git -C .hypercoop/worktrees/T001 commit -m "T001: add a.txt"

"$BIN" record-qa T001 --result pass --summary "AC-001 verified" --tests "test -f src/a.txt"
"$BIN" complete T001

if [[ ! -f src/a.txt ]]; then
  echo "Expected src/a.txt on main branch after complete T001" >&2
  exit 1
fi

report="$("$BIN" init --target all)"
printf '%s\n' "$report"
if ! printf '%s\n' "$report" | grep -Eq 'created: 0 \| unchanged: [1-9][0-9]* \| updated: 0 \| preserved: 4$'; then
  echo "Second init --target all was not idempotent: $report" >&2
  exit 1
fi

popd >/dev/null
echo "verify.sh passed."
