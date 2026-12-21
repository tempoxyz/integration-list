#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

check() (
  fork=$1
  shift
  dir=$(mktemp -d)
  node=
  trap '
    if [[ -n $node ]]; then
      kill "$node" 2>/dev/null || true
      wait "$node" || true
    fi
    rm -rf "$dir"
  ' EXIT
  tempo-xtask generate-genesis --no-dkg-in-genesis --accounts 10 --hardfork "$fork" --output "$dir/genesis" >/dev/null
  tempo node --dev --chain "$dir/genesis/genesis.json" --datadir "$dir/data" --color never \
    --http --with-unused-ports --ipcdisable --disable-discovery "$@" >"$dir/node.log" 2>&1 &
  node=$!
  port=
  for _ in {1..60}; do
    kill -0 "$node" || break
    port=$(sed -n 's/.*RPC HTTP server started url=127.0.0.1:\([0-9][0-9]*\)$/\1/p' "$dir/node.log")
    [[ -n $port ]] && break
    sleep 0.5
  done
  if [[ -z $port ]]; then
    tail "$dir/node.log" >&2
    exit 1
  fi
  export ETH_RPC_URL="http://127.0.0.1:$port"
  curl -fsS --max-time 5 "$ETH_RPC_URL" -H 'Content-Type: application/json' \
    --data '{"jsonrpc":"2.0","id":1,"method":"tempo_forkSchedule","params":[]}' |
    jq -e --arg fork "$fork" '.result.active == $fork' >/dev/null
  status=0
  output=$(./risk-steward.sh 2>&1) || status=$?
  echo "$fork ${*:-default}: $output"
  if [[ $fork == T17 && $# == 0 ]]; then
    [[ $status == 1 && $output == 'eth_estimateGas: out of gas: gas required exceeds: 50000000' ]] || exit 1
  else
    exit "$status"
  fi
)

check T16
check T17
check T17 --rpc.gascap 100000000
