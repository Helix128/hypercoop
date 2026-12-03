# Contributing

Hypercoop includes the agent skill, the CLI and the release installer. Run the checks for the path you changed and describe the user-visible behavior in your pull request. [Architecture](ARCHITECTURE.md)

If you work with a coding agent, see the repository instructions in [AGENTS.md](AGENTS.md).

---

## Build and verify

From the repository root:

```sh
python3 tests/cli.py
python3 tests/worktree.py
python3 tests/paired-stats.py
python3 tests/corpus-eval.py
sh tests/install-policy.sh
sh tests/install.sh
python3 tests/install-release.py
```

The skill token check uses a development-only dependency:

```sh
python3 -m venv /tmp/hypercoop-dev
/tmp/hypercoop-dev/bin/python -m pip install 'tiktoken==0.12.0'
/tmp/hypercoop-dev/bin/python tests/skill-tokens.py
```

The filesystem checks use temporary directories. For skill changes, use the [benchmark corpus](docs/benchmarks/corpus.md) and record the client, context, and results in the [run template](docs/benchmarks/run-template.md).

---

## Releases

Build both release assets from the repository root into a temporary directory:

```sh
release_dir=$(mktemp -d)
sh scripts/package-release.sh "$release_dir"
```

Publish both assets together under the tag `v$(cat VERSION)` on the official GitHub repository. The bootstrap pins that tag and the package script checks that the version agrees. Test the packaged installer and the README command in a temporary project before announcing the release.

The bootstrap downloads the archive and checksum from the official GitHub repository over HTTPS. The SHA-256 manifest detects corrupt or inconsistent downloads. Release authenticity relies on the repository's release permissions and the HTTPS connection. The installer does not use independent signature verification.

---

## Pull request checklist

- [ ] Describe the behavior change and how you verified it.
- [ ] Update the relevant skill, client profile, or installer documentation.
- [ ] Leave out credentials, private session state, and generated benchmark output.
- [ ] Confirm that new bundled dependencies and assets are compatible with GPL-3.0.

---

See [Architecture](ARCHITECTURE.md) for the boundaries and [GPL 3.0](LICENSE) for the license.
