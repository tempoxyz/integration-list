#!/usr/bin/env bash
set -euo pipefail
# Only an executed protocol command can return the reserved failure code.
trap 'exit 1' ERR
check=$1 fork=$2 repo=$3 rev=$4
export GIT_ALLOW_PROTOCOL=https GIT_TERMINAL_PROMPT=0
git init -q protocol
cd protocol
if compgen -G '/results/source/*' >/dev/null; then
  # Archives cover disjoint paths, so their order does not matter.
  for archive in /results/source/*; do tar xf "$archive"; done
else
  git remote add origin "$repo"
  git fetch --depth=1 origin "$rev"
  git checkout -q --detach "$rev"
  test "$(git rev-parse HEAD)" = "$rev"
  git submodule update --init --recursive --depth 1 --jobs 4
fi

if [[ $check == install ]]; then
  tool=$5
  case $tool in
    npm) lock=package-lock.json ;;
    pnpm) lock=pnpm-lock.yaml ;;
    soldeer) lock=soldeer.lock ;;
    yarn) lock=yarn.lock ;;
  esac
  root=$PWD
  # Workspaces keep one lockfile in the repository root.
  if [[ -f $6/$lock ]]; then cd "./$6"; fi
  [[ -f $lock ]] || { echo "No $lock in $6 or the repository root" >&2; exit 1; }
  # Install exactly what the lockfile pins, without running package scripts.
  export COREPACK_ENABLE_DOWNLOAD_PROMPT=0
  case $tool in
    npm) npm ci --ignore-scripts --no-audit --no-fund ;;
    pnpm) corepack pnpm install --frozen-lockfile --ignore-scripts ;;
    soldeer) forge soldeer install ;;
    yarn)
      if [[ $(corepack yarn --version) == 1.* ]]; then
        corepack yarn install --frozen-lockfile --ignore-scripts --ignore-engines --non-interactive
      else
        corepack yarn install --immutable --mode=skip-build
      fi
      ;;
  esac
  # The Forge lane starts from this archive instead of a fresh checkout.
  rm -f /results/source/*
  tar cf /results/source/root.tar --exclude=.git -C "$root" .
elif [[ $check == forge ]]; then
  export RPC_TEMPO=https://rpc.tempo.xyz
  cd "./$8"
  args=(--network tempo --hardfork "tempo:$fork" --fuzz-seed 0x1)
  # New state costs far more gas on Tempo, so raise Forge's default limit of 2^30 gas per test.
  # Keep a limit that the suite sets itself.
  gas_limit() {
    if FOUNDRY_PROFILE="$1" forge config --json | grep '"gas_limit": 1073741824,' >/dev/null; then
      echo --gas-limit=10000000000
    fi
  }
  libraries=()
  if [[ -n $7 ]]; then libraries=(FOUNDRY_LIBRARIES="$7"); fi
  # The report lists failing tests. Forge writes none if it cannot run them. A verbose profile
  # would add every trace to it.
  env FOUNDRY_PROFILE="$5" FOUNDRY_VERBOSITY=0 "${libraries[@]}" \
    forge test "${args[@]}" $(gas_limit "$5") --json-file /results/tests.json ||
    [[ -s /results/tests.json ]] || exit 1
  if [[ -z $6 ]]; then exit 0; fi
  # Record fresh vm.snapshotGas groups instead of comparing them with committed ones.
  # Failing gas tests drop out of the snapshot, so the comparison shows them as removed.
  rm -rf snapshots
  FOUNDRY_PROFILE="$6" FORGE_SNAPSHOT_CHECK=false forge snapshot "${args[@]}" $(gas_limit "$6") \
    --allow-failure --snap /results/snapshot || exit
  if compgen -G 'snapshots/*.json' >/dev/null; then
    mkdir /results/snapshots
    cp snapshots/*.json /results/snapshots/
  fi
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
