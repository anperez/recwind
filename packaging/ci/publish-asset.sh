#!/usr/bin/env bash
# Upload a file to the release of $TAG (replacing an asset with the same name). Needs TOKEN, API, TAG.
#   publish-asset.sh <file>...
set -euo pipefail
: "${TOKEN:?}" "${API:?}" "${TAG:?}"
id="$(curl -fsS -H "Authorization: token ${TOKEN}" "${API}/releases/tags/${TAG}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
for f in "$@"; do
  name="$(basename "$f")"
  # an asset with the same name must be deleted first, or the upload is refused
  old="$(curl -fsS -H "Authorization: token ${TOKEN}" "${API}/releases/tags/${TAG}" \
    | NAME="$name" python3 -c 'import json,sys,os; n=os.environ["NAME"]; print(next((str(a["id"]) for a in json.load(sys.stdin).get("assets", []) if a["name"] == n), ""))')"
  if [ -n "$old" ]; then
    curl -fsS -X DELETE "${API}/releases/${id}/assets/${old}" -H "Authorization: token ${TOKEN}" > /dev/null
    echo "replaced the existing ${name}"
  fi
  qname="$(python3 -c 'import sys, urllib.parse; print(urllib.parse.quote(sys.argv[1]))' "$name")"
  curl -fsS -X POST "${API}/releases/${id}/assets?name=${qname}" -H "Authorization: token ${TOKEN}" -F "attachment=@${f}" > /dev/null
  echo "uploaded ${name}"
done
