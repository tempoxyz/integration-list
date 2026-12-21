#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source harness/regressions.sh

# Source: a first-time 138.3 USDC supply to Aave V4's Ethereum Main Spoke (USDC reserve 7).
src=0x0263a9f41654589fa1b09b474c3404383b5ae694e7cebcbbc86c4259b53397df
eth_rpc=${ETH_MAINNET_RPC:-https://ethereum-rpc.publicnode.com}
eth_spoke=0x94e7a5dcbe816e498b89ab752661904e2f56c485

# Target: Aave V4's Tempo Main Spoke OUSD reserve 1, still halted at the pinned block.
tempo_rpc=https://rpc.tempo.xyz
pin=$(printf '0x%x' 54978770)
spoke=0x4bd03a51f49e67ed111fa4be31c0a3896296ae12
hub=0x75c61fc40bb17f74008ae035996842fa734228bc
configurator=0xbc4af653f60ca0be24acb34a8738dfea65c4d55e
# Sole member of the AccessManager role allowed to call updateSpokeHalted.
operator=0x74516924b6385f7f2290c5d8edd809afeae88429
ousd=0x20c0000000000000000000006a37da5c996874be
user=0x58aa7ce42e1d13b2919e2ac7e006c4fbc171442c

word() { printf '%064s' "${1#0x}" | tr ' ' 0; }
call() { jq -nc --arg from "$1" --arg to "$2" --arg input "$3" '{$from,$to,$input}'; }
# Overrides carry contract code, so the request goes through stdin.
simulate() {
  jq -c --arg time $time --arg block $2 --argjson calls "$calls" \
    '{jsonrpc: "2.0", id: 1, method: "eth_simulateV1", params: [{blockStateCalls: [{blockOverrides: {$time}, stateOverrides: ., $calls}]}, $block]}' "$3" |
    curl -fsS --max-time 30 "$1" -H 'Content-Type: application/json' --data-binary @- | jq -ec '.result[0].calls | select(length == 4)'
}
outcome() { jq -c 'map({status, returnData, logs: [.logs[] | {address, topics, data}]})' <<<"$1"; }
gas() { printf 'unhalt %d, approve %d, supply %d\n' $(jq -r '.[:3][].gasUsed' <<<"$1"); }

tx=$(rpc "$eth_rpc" eth_getTransactionByHash "[\"$src\"]" | jq -ec .result)
receipt=$(rpc "$eth_rpc" eth_getTransactionReceipt "[\"$src\"]" | jq -ec .result)
amount=$(jq -er --arg spoke $eth_spoke --argjson r "$receipt" '.input[74:138] as $amount | .from[2:] as $user
  | select(.to == $spoke and $r.status == "0x1" and .input[0:10] == "0x852a56a5" and (.input | length) == 202
    and (.input[10:74] | ltrimstr("0" * 63)) == "7" and .input[162:] == $user
    and any($r.logs[]; .address == $spoke and .topics[3][26:] == $user and .data[66:] == $amount))
  | $amount' <<<"$tx")

calls=$(jq -sc . <<<"$(call $operator $configurator 0x91c28cf9$(word $hub)$(word 1)$(word $spoke)$(word 0))
$(call $user $ousd 0x095ea7b3$(word $spoke)$amount)
$(call $user $spoke 0x852a56a5$(word 1)$amount$(word $user))
$(call $user $spoke 0xf1568a89$(word 1)$(word $user))")
time=$(printf '0x%x' $(($(date +%s) + 3600)))

# The live chain is the oracle. The user must end with exactly the supplied amount.
reference=$(simulate $tempo_rpc $pin <(echo {}))
expected=$(outcome "$reference")
jq -e --arg amount $amount 'all(.[]; .status == "0x1") and .[2].returnData[66:] == $amount
  and .[2].returnData[2:66] != ("0" * 64) and .[3].returnData[2:] == $amount' <<<"$expected" >/dev/null

# Every account and slot the flow reads at the pinned block. The earliest read wins.
state=$(mktemp)
trap 'rm -f "$state"' EXIT
rpc $tempo_rpc debug_traceCallMany "[[{\"transactions\":$calls,\"blockOverride\":{\"time\":\"$time\"}}],{\"blockNumber\":\"$pin\"},{\"tracer\":\"prestateTracer\"}]" |
  jq -ec 'def hex: [recurse(if . >= 16 then ./16 | floor else empty end) | . % 16] | reverse
      | map("0123456789abcdef"[.:.+1]) | "0x" + join("");
    reduce .result[0][] as $tx ({}; reduce ($tx | to_entries[]) as {key: $a, value: $v} (.;
      .[$a] |= if . then .stateDiff = ($v.storage // {}) + .stateDiff
        else {balance: $v.balance, nonce: ($v.nonce // 0 | hex), code: ($v.code // "0x"), stateDiff: ($v.storage // {})} end))' >"$state"

printf 'Ethereum: %d USDC units, %d gas\nTempo mainnet: ' 0x$amount $(jq -r .gasUsed <<<"$receipt")
gas "$reference"

replay() {
  local result
  result=$(simulate "$ETH_RPC_URL" latest "$state")
  [[ $(outcome "$result") == "$expected" ]] || { echo 'Outcome differs from mainnet' >&2; return 1; }
  # Local T14 must match the active mainnet fork exactly, otherwise state is missing.
  [[ $fork != T14 || $(jq -c 'map(.gasUsed)' <<<"$result") == "$(jq -c 'map(.gasUsed)' <<<"$reference")" ]] ||
    { echo 'T14 gas differs from mainnet' >&2; return 1; }
  gas "$result"
}

use_tempo e6d5af8f02c11275a1b78022b2ff8dadd1f6e32b
for fork in T14 T16 T17; do with_node $fork replay; done
