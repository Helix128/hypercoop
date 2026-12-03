# Validation status

| Area | Status |
| --- | --- |
| Skill | The body passes the 750-token check with tiktoken 0.12.0 and o200k_base. |
| CLI and Git | Automated checks cover task claims, cancellation, requirement changes, evidence freshness, compliance review, isolated worktrees, and integration conflicts. |
| Installation | User and project installations are tested. Release packaging tests cover the TUI, noninteractive installation, checksum and archive validation, cancellation, and recovery from an interrupted update. |
| Hypercompact integration | Automated tests cover standalone operation and recovery of optional evidence references. The paired comparison of token use, latency, and review accuracy is pending. |
| Paired statistics | `python3 tests/paired-stats.py` checks the Wilcoxon, McNemar, Holm, bootstrap, pass^k, cost-of-pass and sample-size routines against hand-computed values. No pilot has been run: the corpus now requires at least five repetitions per case and policy with S, S+V and Mk arms. |
| Native clients | End-to-end qualification of skill discovery, delegation, permissions, and recovery remains open. |

Run the automated checks in [Contributing](../../CONTRIBUTING.md). Use the [benchmark corpus](corpus.md) and [run template](run-template.md) for controlled comparisons.
