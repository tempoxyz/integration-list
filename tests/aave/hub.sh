#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source harness/regressions.sh

input=$(deployment_input 0xda8dcd8a54c58f0265601a580b6aced1e64a009b1d65852dfe2efc42144225e3 \
  b5e99f98b9994a7fc8c9398e2e333780caf957822419bbbc41aef76258efe120)
with_forge -e HUB_INITCODE="$input" -v "$PWD/tests/aave/Hub.t.sol:/Hub.t.sol:ro" <<'BASH'
git init -q aave
cd aave
git fetch -q --depth=1 https://github.com/aave/aave-v4.git 0e4c59a9999b45b711eacbb73a71967195d23e2e
git checkout -q --detach FETCH_HEAD
git submodule update -q --init --recursive --depth 1 --jobs 4
cp /Hub.t.sol scripts/markets/
export RPC_TEMPO=https://rpc.tempo.xyz FOUNDRY_PROFILE=markets
FOUNDRY_LIBRARIES=$(sed -n 's/^TEMPO_LIBRARIES = //p' Makefile)
export FOUNDRY_LIBRARIES

args=(test --network tempo --match-contract '^HistoricalHubTest$' --color never -vv)
forge "${args[@]}" --hardfork tempo:T0 | tee /tmp/t0.log
grep -q '^\[PASS\] test_originalHubFits()' /tmp/t0.log
status=0
forge "${args[@]}" --hardfork tempo:T1 2>&1 | tee /tmp/t1.log || status=$?
[[ $status == 1 ]]
grep -q '^\[FAIL: Hub batch exceeds gas budget:' /tmp/t1.log
echo 'Reproduced the Hub gas regression from T0 to T1.'
BASH
