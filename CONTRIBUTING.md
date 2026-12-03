# Contributing

Hypercoop has two main paths: the agent skill and the shell installer. Run the checks for the path you changed and describe the user-visible behavior in your pull request. [Architecture](ARCHITECTURE.md)

If you work with a coding agent, see the repository instructions in [AGENTS.md](AGENTS.md).

---

## Build and verify

From the repository root:

```sh
sh tests/install-policy.sh
sh tests/install.sh
```

The filesystem checks use temporary directories. For skill changes, use the [benchmark corpus](docs/benchmarks/corpus.md) and record the client, context, and results in the [run template](docs/benchmarks/run-template.md).

---

## Releases

Build both release assets from the repository root into a temporary directory:

```sh
release_dir=$(mktemp -d)
tar -czf "$release_dir/hypercoop.tar.gz" LICENSE install.sh internal skills
(cd "$release_dir" && shasum -a 256 hypercoop.tar.gz > checksums.txt)
```

Publish both assets together to the release referenced by the bootstrap. Test the packaged installer and the README command in a temporary project before announcing the release.

---

## Pull request checklist

- [ ] Describe the behavior change and how you verified it.
- [ ] Update the relevant skill, client profile, or installer documentation.
- [ ] Leave out credentials, private session state, and generated benchmark output.
- [ ] Confirm that new bundled dependencies and assets are compatible with GPL-3.0.

---

See [Architecture](ARCHITECTURE.md) for the boundaries and [GPL 3.0](LICENSE) for the license.
