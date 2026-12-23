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

# Foundry v1.11.0 by index digest, so regressions reproduce without credentials or upstream releases.
FORGE_IMAGE=ghcr.io/foundry-rs/foundry@sha256:73cea6c040a2389ba81024b192450226be495638e390d3aa1a943c69b4d94610

with_forge() {
  docker run --rm -i --cap-drop=ALL --security-opt=no-new-privileges --workdir /tmp \
    "$@" --entrypoint bash "$FORGE_IMAGE" -euo pipefail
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

# Print the arguments of a successful Ethereum mainnet call to $2 with signature $3, one per line.
mainnet_args() {
  local eth=${ETH_MAINNET_RPC:-https://ethereum-rpc.publicnode.com} tx receipt
  tx=$(rpc "$eth" eth_getTransactionByHash "[\"$1\"]" | jq -ec .result) || exit 126
  receipt=$(rpc "$eth" eth_getTransactionReceipt "[\"$1\"]" | jq -ec .result) || exit 126
  jq -e --arg to "$2" --arg selector "$(cast sig "$3")" --argjson receipt "$receipt" \
    '.to == ($to | ascii_downcase) and .input[:10] == $selector and $receipt.status == "0x1"' <<<"$tx" >/dev/null ||
    { echo "Unexpected source transaction $1" >&2; return 1; }
  printf 'Ethereum %s: %d gas\n' "$1" "$(jq -r .gasUsed <<<"$receipt")" >&2
  cast calldata-decode --json "$3" "$(jq -r .input <<<"$tx")" | jq -er '(.data? // .)[]'
}

# Encode one call of a synthetic flow: from, to, signature, arguments.
synthetic_call() {
  jq -nc --arg from "$1" --arg to "$2" --arg input "$(cast calldata "${@:3}")" '{$from,$to,$input}'
}

# Replay synthetic_call outputs on Tempo mainnet at block $1, then on local nodes seeded with the
# state the flow reads. $2 is a jq condition on the mainnet outcomes. Every call must succeed and
# every fork must reproduce the mainnet outcomes. The fork active on mainnet at that block must also
# reproduce its gas, otherwise state is missing. FORKS lists the other forks, T16 and T17 by default.
replay_flow() (
  tempo=https://rpc.tempo.xyz
  block=$(printf '0x%x' "$1")
  condition=$2
  calls=$(printf '%s\n' "${@:3}" | jq -sc .)
  # Simulate one second after the pinned block so reruns use the same time and fork rules.
  time=$(rpc $tempo eth_getBlockByNumber "[\"$block\",false]" | jq -er .result.timestamp) || exit 126
  time=$(printf '0x%x' $((time + 1)))
  state=$(mktemp)
  trap 'rm -f "$state"' EXIT
  echo {} >"$state"

  # Overrides carry contract code, so the request goes through stdin.
  simulate() {
    jq -c --arg time "$time" --arg block "$2" --argjson calls "$calls" \
      '{jsonrpc: "2.0", id: 1, method: "eth_simulateV1", params: [{blockStateCalls: [{blockOverrides: {$time}, stateOverrides: ., $calls}]}, $block]}' "$state" |
      curl -fsS --max-time 30 "$1" -H 'Content-Type: application/json' --data-binary @- |
      jq -ec --argjson n "$(jq length <<<"$calls")" '.result[0].calls | select(length == $n)'
  }
  outcomes() { jq -c 'map({status, returnData, logs: [.logs[] | {address, topics, data}]})' <<<"$1"; }
  gas() { printf '%d gas\n' $(jq -r '.[].gasUsed' <<<"$1") | paste -sd, - | sed 's/,/, /g'; }

  reference=$(simulate $tempo "$block") || exit 126
  expected=$(outcomes "$reference")
  jq -e "all(.[]; .status == \"0x1\") and ($condition)" <<<"$expected" >/dev/null ||
    { echo "Unexpected mainnet outcome: $expected" >&2; exit 1; }
  active=$(rpc $tempo tempo_forkSchedule '[]' |
    jq -er --argjson time $((time)) '[.result.schedule[] | select(.activationTime <= $time)] | last.name') || exit 126
  printf 'mainnet %s: ' "$active"
  gas "$reference"

  # Accounts and slots the flow reads at the pinned block. The earliest read wins.
  rpc $tempo debug_traceCallMany "[[{\"transactions\":$calls,\"blockOverride\":{\"time\":\"$time\"}}],{\"blockNumber\":\"$block\"},{\"tracer\":\"prestateTracer\"}]" |
    jq -ec 'def hex: [recurse(if . >= 16 then ./16 | floor else empty end) | . % 16] | reverse
        | map("0123456789abcdef"[.:.+1]) | "0x" + join("");
      reduce .result[0][] as $tx ({}; reduce ($tx | to_entries[]) as {key: $a, value: $v} (.;
        .[$a] |= if . then .stateDiff = ($v.storage // {}) + .stateDiff
          else {balance: $v.balance, nonce: ($v.nonce // 0 | hex), code: ($v.code // "0x"), stateDiff: ($v.storage // {})} end))' >"$state" ||
    exit 126

  replay() {
    local result
    result=$(simulate "$ETH_RPC_URL" latest)
    [[ $(outcomes "$result") == "$expected" ]] || { echo 'Outcome differs from mainnet' >&2; return 1; }
    [[ $fork != "$active" || $(gas "$result") == "$(gas "$reference")" ]] ||
      { echo "$active gas differs from mainnet" >&2; return 1; }
    gas "$result"
  }
  for fork in "$active" ${FORKS:-T16 T17}; do with_node "$fork" replay; done
)
