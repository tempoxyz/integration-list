#!/usr/bin/env bash
set -euo pipefail
check=$1 fork=$2 repo=$3 rev=$4 profile=$5 gas=$6 command=$7
export GIT_ALLOW_PROTOCOL=https GIT_TERMINAL_PROMPT=0
git init -q protocol
cd protocol
if [[ -f /results/source.tar ]]; then
  tar xf /results/source.tar
else
  git remote add origin "$repo"
  git fetch --depth=1 origin "$rev"
  git checkout -q --detach "$rev"
  test "$(git rev-parse HEAD)" = "$rev"
  git submodule update --init --recursive --depth 1
fi

export FOUNDRY_PROFILE="$profile" FOUNDRY_HARDFORK="tempo:$fork"
forge config --json | jq -e --arg fork "$FOUNDRY_HARDFORK" '.hardfork == $fork and .network == "tempo"'
if [[ $check == forge ]]; then
  forge test
  if [[ $gas == True ]]; then
    forge snapshot --snap /results/snapshot
  fi
else
  export ETH_RPC_URL=http://127.0.0.1:8545
  tempo node --dev --chain /genesis.json --datadir /tmp/node --http --http.port 8545 &
  node=$!
  trap 'kill "$node" 2>/dev/null || true' EXIT
  for attempt in {1..60}; do
    kill -0 "$node"
    if curl --max-time 2 -fsS -H 'Content-Type: application/json' \
        --data '{"jsonrpc":"2.0","method":"eth_chainId","params":[],"id":1}' "$ETH_RPC_URL" |
        jq -e '.result == "0x539"'; then
      bash -euo pipefail -c "$command"
      exit 0
    fi
    sleep 1
  done
  echo "Dev chain did not become ready" >&2
  exit 1
fi
