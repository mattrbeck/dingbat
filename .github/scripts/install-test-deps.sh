#!/usr/bin/env bash
# The nimble packages the Test Suite job needs, each installed from outside
# the checkout (inside it nimble resolves the whole project graph, the GUI
# packages with it) and each proven by importing it, with retries:
#   zippy   the harness and runner (zipped ROMs)
#   yaml    common/config.nim
# nimble has died partway on the Windows runner with a zero exit, so an
# attempt counts only once the import compiles.
set -uo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
scratch=${RUNNER_TEMP:-${TMPDIR:-/tmp}}

if [ "${1:-}" = --one ]; then
  # --one <package> <module>: one attempt, for retry.sh
  cd "$scratch" || exit 1
  nimble install -y "$2" || exit 1
  printf 'import %s\n' "$3" > "depcheck_$2.nim"
  nim check --hints:off "depcheck_$2.nim" || exit 1
  rm -f "depcheck_$2.nim"
  exit 0
fi

export RETRY_DELAY=${RETRY_DELAY:-10}
"$here/retry.sh" 3 bash "$0" --one zippy zippy/ziparchives || exit 1
"$here/retry.sh" 3 bash "$0" --one yaml yaml/tojson || exit 1
