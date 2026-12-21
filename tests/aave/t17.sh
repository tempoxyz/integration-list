#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/risk-steward.sh"

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
for fork in T16 T17; do
  tempo-xtask generate-genesis --no-dkg-in-genesis --accounts 10 --hardfork "$fork" --output "$dir/$fork" >/dev/null
done

run() (
  fork=$1
  expected=$2
  shift 2
  data=$(mktemp -d "$dir/node.XXXXXXXX")
  tempo node --dev --chain "$dir/$fork/genesis.json" --datadir "$data" --http --with-unused-ports \
    --ipcdisable --disable-discovery --color never "$@" >"$data/log" 2>&1 &
  node=$!
  trap 'kill "$node" 2>/dev/null || true; wait "$node" || true' EXIT

  local url=
  for _ in {1..60}; do
    kill -0 "$node" || break
    url=$(sed -nE 's|.*RPC HTTP server started url=(127\.0\.0\.1:[0-9]+)$|http://\1|p' "$data/log")
    [[ -n $url ]] && break
    sleep 0.5
  done
  [[ -n $url ]] || { tail "$data/log" >&2; exit 1; }
  rpc "$url" tempo_forkSchedule '[]' | jq -e --arg fork "$fork" '.result.active == $fork' >/dev/null
  printf '%s %s: ' "$fork" "${*:-default}"
  check_deployment "$url" "$expected"
)

run T16 success
run T17 expect-cap
run T17 success --rpc.gascap 100000000
