#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
image=$(sed -n 's/^image = "\(.*\)"$/\1/p' harness/forge.toml)
[[ $image =~ ^ghcr.io/foundry-rs/foundry@sha256:[0-9a-f]{64}$ ]]
docker run --rm -i --cap-drop=ALL --security-opt=no-new-privileges \
  -v "$PWD/tests/aave/Hub.t.sol:/Hub.t.sol:ro" --workdir /tmp --entrypoint bash "$image" <<'BASH'
set -euo pipefail
git init -q aave
cd aave
git fetch -q --depth=1 https://github.com/aave/aave-v4.git 0e4c59a9999b45b711eacbb73a71967195d23e2e
git checkout -q --detach FETCH_HEAD
git submodule update -q --init --recursive --depth 1 --jobs 4
cp /Hub.t.sol scripts/markets/
export RPC_TEMPO=https://rpc.tempo.xyz FOUNDRY_PROFILE=markets
FOUNDRY_LIBRARIES=$(sed -n 's/^TEMPO_LIBRARIES = //p' Makefile)
HUB_INITCODE=$(cast tx --rpc-url "$RPC_TEMPO" 0xda8dcd8a54c58f0265601a580b6aced1e64a009b1d65852dfe2efc42144225e3 input)
export FOUNDRY_LIBRARIES HUB_INITCODE

args=(test --network tempo --match-contract '^HistoricalHubTest$' --color never -vv)
forge "${args[@]}" --hardfork tempo:T0 | tee /tmp/t0.log
grep -q '^\[PASS\] test_originalHubFits()' /tmp/t0.log
status=0
forge "${args[@]}" --hardfork tempo:T1 2>&1 | tee /tmp/t1.log || status=$?
[[ $status == 1 ]]
grep -q '^\[FAIL: Hub batch exceeds gas budget:' /tmp/t1.log
echo 'Reproduced the Hub gas regression from T0 to T1.'
BASH
