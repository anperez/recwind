#!/usr/bin/env bash
# Fail if a binary needs a newer glibc than the one given, so it would not start on older systems.
#   check-glibc.sh <binary> <max glibc version, e.g. 2.35>
set -euo pipefail
bin="${1:?binary}"; max="${2:?maximum glibc version}"
# the versions of the symbols the binary imports (static inspection, the binary is not run)
needed="$(objdump -T "$bin" | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -1)"
echo "$bin needs glibc $needed at most (limit: $max)"
if [ "$(printf '%s\n%s\n' "$needed" "$max" | sort -V | tail -1)" != "$max" ]; then
  echo "ERROR: it needs glibc $needed, newer than $max: it would not start on older systems" >&2
  objdump -T "$bin" | grep "GLIBC_$needed" | head -5 >&2
  exit 1
fi
