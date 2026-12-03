# Architecture

Hypercoop ships as an agent skill and a shell installer.

## Skill

[SKILL.md](skills/hypercoop/SKILL.md) defines the shared workflow for clarifying goals, evaluating options, planning, and verifying results. [Client profiles](skills/hypercoop/references/clients.md) translate that workflow into native capabilities and permissions for each client.

## Installer

- [Local CLI](install.sh) validates arguments, resolves client paths, connects the use case to the filesystem adapter, and reports errors.
- [Application](internal/application/install.sh) decides when to install, update, remove, or reject an existing skill. It uses four filesystem operations to inspect, compare, write, and remove a skill.
- [Filesystem adapter](internal/adapters/skill-files.sh) implements those operations and owns the managed marker, symlink checks, and staged writes.
- [Release bootstrap](scripts/install-release.sh) handles terminal input, HTTPS downloads and checksum verification, then invokes the packaged local CLI.

The application uses the filesystem operations supplied by the entry point. Its policy can be tested with shell functions that return controlled results. The installer has a single use case module because its rules concern the skill installation lifecycle.
