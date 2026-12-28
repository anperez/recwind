#!/usr/bin/env bash
# Create the Forgejo release for $TAG if it does not exist yet, with its section of CHANGELOG.md as the notes.
# Needs TOKEN, API and TAG.
set -euo pipefail
: "${TOKEN:?}" "${API:?}" "${TAG:?}"
code="$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: token ${TOKEN}" "${API}/releases/tags/${TAG}")"
if [ "$code" = "200" ]; then echo "release ${TAG} already exists"; exit 0; fi
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
notes="$("$root/packaging/ci/release-notes.sh" "$TAG")"
body="$(NOTES="$notes" python3 -c 'import json,os; print(json.dumps({"tag_name": os.environ["TAG"], "name": os.environ["TAG"], "body": os.environ["NOTES"], "prerelease": "-" in os.environ["TAG"]}))')"
curl -fsS -X POST "${API}/releases" -H "Authorization: token ${TOKEN}" -H "Content-Type: application/json" -d "$body" > /dev/null
echo "created release ${TAG}"
