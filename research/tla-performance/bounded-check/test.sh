#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0
# T10's local test: each case on the new tlc.py and on BASE's.
set -u
S=/tmp/claude-0/-home-claude/2f651456-48d8-55bd-9132-cde6a4fba1ca/scratchpad/t10
export TLA_TOOLS=/tmp/claude-0/-home-claude/2f651456-48d8-55bd-9132-cde6a4fba1ca/scratchpad/tla2tools-pinned.jar
killer() { # SIGKILL, after $1 seconds, the java whose working directory is $2's models, as the OOM killer would
  sleep "$1"
  for pid in $(pgrep -f tlc2.TLC); do
    [[ "$(readlink /proc/$pid/cwd)" == "$2/docs/tla/models" ]] && kill -KILL "$pid" && echo "killed $pid"
  done
}
for v in new base; do
  cd $S/$v
  echo "== $v: A, reaches its 1-min bound"; python3 .github/scripts/tlc.py MCCutChain --workers 1; echo "exit $?"
  echo "== $v: B, finishes inside its bound"; python3 .github/scripts/tlc.py MCCutChild --workers 1; echo "exit $?"
  echo "== $v: C, SIGKILL after 20 s"; killer 20 $S/$v & python3 .github/scripts/tlc.py MCCutChain --workers 1; echo "exit $?"; wait
  echo "== $v: D, heap of 48 MB"; JAVA_TOOL_OPTIONS=-Xmx48m python3 .github/scripts/tlc.py MCCutChain --workers 1; echo "exit $?"
done
