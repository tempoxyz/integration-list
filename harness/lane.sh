#!/usr/bin/env bash
set -euo pipefail
# Only an executed protocol command can return the reserved failure code.
trap 'exit 1' ERR
check=$1 fork=$2 repo=$3 rev=$4
export GIT_ALLOW_PROTOCOL=https GIT_TERMINAL_PROMPT=0
git init -q protocol
cd protocol
if [[ -d /results/source ]]; then
  # Archives cover disjoint paths, so their order does not matter.
  for archive in /results/source/*; do tar xf "$archive"; done
else
  git remote add origin "$repo"
  git fetch --depth=1 origin "$rev"
  git checkout -q --detach "$rev"
  test "$(git rev-parse HEAD)" = "$rev"
  git submodule update --init --recursive --depth 1 --jobs 4
fi

if [[ $check == forge ]]; then
  export FOUNDRY_PROFILE="$5" RPC_TEMPO=https://rpc.tempo.xyz
  if [[ -n $7 ]]; then export FOUNDRY_LIBRARIES="$7"; fi
  args=("$6" --network tempo --hardfork "tempo:$fork" --fuzz-seed 0x1 --json-file /results/tests.json)
  if [[ $6 == snapshot ]]; then args+=(--snap /results/snapshot); fi
  exec forge "${args[@]}"
else
  command=$5
  export ETH_RPC_URL=http://127.0.0.1:8545
  tempo-xtask generate-genesis --no-dkg-in-genesis --accounts 10 --hardfork "$fork" --output /tmp/genesis
  tempo node --dev --chain /tmp/genesis/genesis.json --datadir /tmp/node --http --http.port 8545 &
  node=$!
  trap 'kill "$node" 2>/dev/null || true' EXIT
  for _ in {1..60}; do
    kill -0 "$node"
    if curl --max-time 2 -fsS -H 'Content-Type: application/json' \
        --data '{"jsonrpc":"2.0","method":"eth_chainId","params":[],"id":1}' "$ETH_RPC_URL" |
        jq -e '.result == "0x539"'; then
      status=0
      bash -euo pipefail -c "$command" || status=$?
      kill -0 "$node" || exit 10
      if ((status >= 126)); then exit 1; fi
      if ((status)); then exit 10; fi
      exit 0
    fi
    sleep 1
  done
  echo "Dev chain did not become ready" >&2
  exit 1
fi
