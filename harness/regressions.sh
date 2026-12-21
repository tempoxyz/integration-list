rpc() {
  curl -fsS --max-time 30 "$1" -H 'Content-Type: application/json' \
    --data-binary "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":$3}"
}

# Pin the RPC hex string, including the 0x prefix.
verify_code() {
  local sum
  sum=$(printf %s "$1" | sha256sum)
  [[ ${sum%% *} == "$2" ]] || { echo "Unexpected $3 bytecode" >&2; return 1; }
}

deployment_input() {
  local input
  input=$(rpc https://rpc.tempo.xyz eth_getTransactionByHash "[\"$1\"]" | jq -er .result.input) || exit 126
  verify_code "$input" "$2" creation || exit 126
  printf %s "$input"
}

with_forge() {
  local image
  image=$(sed -n 's/^image = "\(.*\)"$/\1/p' harness/forge.toml)
  [[ $image =~ ^ghcr\.io/foundry-rs/foundry@sha256:[0-9a-f]{64}$ ]] || { echo "Invalid Forge image pin" >&2; return 1; }
  docker run --rm -i --cap-drop=ALL --security-opt=no-new-privileges --workdir /tmp \
    "$@" --entrypoint bash "$image" -euo pipefail
}

use_tempo() {
  [[ $1 =~ ^[0-9a-f]{40}$ ]] || { echo "Expected a full Tempo commit SHA" >&2; return 1; }
  local bin="$PWD/target/tempo/$1"
  if [[ ! -x $bin/tempo || ! -x $bin/tempo-xtask ]]; then
    mkdir -p "$bin"
    (
      build=$(mktemp -d "$bin/build.XXXXXXXX")
      trap 'rm -rf "$build"' EXIT
      cd "$build"
      git init -q
      git fetch -q --depth=1 https://github.com/tempoxyz/tempo.git "$1"
      git checkout -q --detach "$1"
      CARGO_PROFILE_DEV_DEBUG=0 cargo +1.100.0 build --locked --target-dir target \
        -p tempo --bin tempo -p tempo-xtask --bin tempo-xtask
      mv target/debug/tempo target/debug/tempo-xtask "$bin"
    )
  fi
  export PATH="$bin:$PATH"
}

# Run a check against an isolated dev node with the requested fork active.
with_node() (
  fork=$1
  check=$2
  shift 2
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  tempo-xtask generate-genesis --no-dkg-in-genesis --accounts 10 --hardfork "$fork" --output "$dir/genesis" >/dev/null
  tempo node --dev --chain "$dir/genesis/genesis.json" --datadir "$dir/data" --http --with-unused-ports \
    --ipcdisable --disable-discovery --color never "$@" >"$dir/log" 2>&1 &
  node=$!
  trap 'kill "$node" 2>/dev/null || true; wait "$node" || true; rm -rf "$dir"' EXIT

  local url=
  for _ in {1..60}; do
    kill -0 "$node" || break
    url=$(sed -nE 's|.*RPC HTTP server started url=(127\.0\.0\.1:[0-9]+)$|http://\1|p' "$dir/log")
    [[ -n $url ]] && break
    sleep 0.5
  done
  [[ -n $url ]] || { tail "$dir/log" >&2; exit 1; }
  rpc "$url" tempo_forkSchedule '[]' | jq -e --arg fork "$fork" '.result.active == $fork' >/dev/null
  printf '%s %s: ' "$fork" "${*:-default}"
  (ETH_RPC_URL="$url" "$check")
)
