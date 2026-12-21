#!/usr/bin/env bash
set -euo pipefail

rpc() {
  curl -fsS --max-time 30 "$1" -H 'Content-Type: application/json' \
    --data-binary "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":$3}"
}

# Pin the hex strings from eth_getTransactionByHash and eth_getCode at block 54,267,621.
verify_code() {
  local sum
  sum=$(sha256sum)
  [[ ${sum%% *} == "$1" ]] || { echo "Unexpected Risk Steward $2 bytecode" >&2; return 1; }
}

tx=0xb7fac3eaed4ac7d2c3167a30fefa5ab82b7ecec7445af723ecdc93f0e5527373
input=$(rpc https://rpc.tempo.xyz eth_getTransactionByHash "[\"$tx\"]" | jq -er .result.input) || exit 126
printf %s "$input" | verify_code f7751b0ccd105b27aa4a7aef83d4f62b0ea89a48f28ce9012e6e288b03fb62c7 creation || exit 126

sender=0x26d595dddbad81bf976ef6f24686a12a800b141f
overrides="{\"$sender\":{\"nonce\":\"0x6\"}}"
call="{\"from\":\"$sender\",\"input\":\"$input\"}"

check_deployment() {
  local response estimate block result
  response=$(rpc "$1" eth_estimateGas "[$call,\"latest\",$overrides]")
  if [[ ${2:-} == expect-cap ]]; then
    jq -er '.error | select(.code == -32003 and .message == "out of gas: gas required exceeds: 50000000") | .message' <<<"$response"
    return
  fi
  estimate=$(jq -er '.result // error(.error.message)' <<<"$response")
  block=$(jq -cn --argjson call "$call" --arg gas "$estimate" --argjson state "$overrides" \
    '{stateOverrides:$state,calls:[$call + {gas:$gas}]}')
  result=$(rpc "$1" eth_simulateV1 "[{\"blockStateCalls\":[$block]},\"latest\"]" |
    jq -ec '.result[0].calls[0] | select(.status == "0x1" and .gasUsed)')
  jq -jr .returnData <<<"$result" | verify_code ad091bc4c1f26f67077631a62cb30913454afb7b90f74c6182b84b1be40f4adf runtime
  printf 'Risk Steward: %d gas used, %d estimated\n' "$(jq -r .gasUsed <<<"$result")" "$estimate"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  check_deployment "$ETH_RPC_URL"
fi
