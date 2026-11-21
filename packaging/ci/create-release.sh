#!/usr/bin/env bash
# Create the Forgejo release for $TAG if it does not exist yet. Needs TOKEN, API and TAG.
set -euo pipefail
: "${TOKEN:?}" "${API:?}" "${TAG:?}"
code="$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: token ${TOKEN}" "${API}/releases/tags/${TAG}")"
if [ "$code" = "200" ]; then echo "release ${TAG} already exists"; exit 0; fi
body="$(python3 -c 'import json,os; print(json.dumps({"tag_name": os.environ["TAG"], "name": os.environ["TAG"], "prerelease": "-" in os.environ["TAG"]}))')"
curl -fsS -X POST "${API}/releases" -H "Authorization: token ${TOKEN}" -H "Content-Type: application/json" -d "$body" > /dev/null
echo "created release ${TAG}"
