#!/usr/bin/env bash
# Print the section of a version in CHANGELOG.md, joining the wrapped lines (Forgejo shows every line break of
# a release). Fails if there is none.
#   release-notes.sh <tag, e.g. v1.2.0 or v1.2.0-rc1>
set -euo pipefail
version="${1:?tag}"; version="${version#v}"; version="${version%%-*}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="$version" python3 - "$root/CHANGELOG.md" <<'EOF'
import os, re, sys

version = os.environ["VERSION"]
text = open(sys.argv[1], encoding="utf-8").read()
section = re.search(rf"^## {re.escape(version)}( [^\n]*)?\n(.*?)(?=^## |\Z)", text, re.M | re.S)
if not section or not section[2].strip():
    sys.exit(f"CHANGELOG.md has no notes for {version}")
# a line that does not start a paragraph, a heading or a list item goes on from the one before
print(re.sub(r"(?<=\S)\n[ ]*(?![ ]*(?:[-#]|\n))(?=\S)", " ", section[2].strip()))
EOF
