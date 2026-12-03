#!/usr/bin/env python3
from importlib.metadata import version
from pathlib import Path

import tiktoken

path = Path(__file__).resolve().parents[1] / "skills/hypercoop/SKILL.md"
data = path.read_bytes().decode("utf-8")
frontmatter, body = data[4:].split("\n---\n", 1)
assert data.startswith("---\n") and "name: hypercoop\n" in frontmatter
release = path.parents[2].joinpath("VERSION").read_text().strip()
assert f"hypercoop-version: '{release}'" in frontmatter
assert "\r" not in data and body.endswith("\n")
assert version("tiktoken") == "0.12.0"
count = len(tiktoken.get_encoding("o200k_base").encode_ordinary(body))
assert count == 750, f"Expected 750 skill body tokens, got {count}"
print(f"Skill body: {count} tokens (o200k_base, tiktoken 0.12.0)")
