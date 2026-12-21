#!/usr/bin/env bash
set -euo pipefail

rpc() {
  curl -fsS --max-time 30 "$1" -H 'Content-Type: application/json' \
    --data-binary "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":$3}" |
    jq -erc --arg method "$2" '.result // (("\($method): \(.error.message)\n") | halt_error(1))'
}

# Pin the hex strings from eth_getTransactionByHash and eth_getCode at block 54,267,621.
tx=0xb7fac3eaed4ac7d2c3167a30fefa5ab82b7ecec7445af723ecdc93f0e5527373
input=$(rpc https://rpc.tempo.xyz eth_getTransactionByHash "[\"$tx\"]" | jq -er .input) || exit 126
input_hash=$(printf %s "$input" | sha256sum | cut -d' ' -f1)
[[ $input_hash == f7751b0ccd105b27aa4a7aef83d4f62b0ea89a48f28ce9012e6e288b03fb62c7 ]] || {
  echo "Unexpected Risk Steward creation bytecode" >&2
  exit 126
}

sender=0x26d595dddbad81bf976ef6f24686a12a800b141f
overrides="{\"$sender\":{\"nonce\":\"0x6\"}}"
call="{\"from\":\"$sender\",\"input\":\"$input\"}"
estimate=$(rpc "$ETH_RPC_URL" eth_estimateGas "[$call,\"latest\",$overrides]")
block=$(jq -cn --argjson call "$call" --arg gas "$estimate" --argjson state "$overrides" \
  '{stateOverrides:$state,calls:[$call + {gas:$gas}]}')
result=$(rpc "$ETH_RPC_URL" eth_simulateV1 "[{\"blockStateCalls\":[$block]},\"latest\"]" |
  jq -ec '.[0].calls[0] | select(.status == "0x1" and .gasUsed)')
code_hash=$(jq -jr .returnData <<<"$result" | sha256sum | cut -d' ' -f1)
[[ $code_hash == ad091bc4c1f26f67077631a62cb30913454afb7b90f74c6182b84b1be40f4adf ]] || {
  echo "Unexpected Risk Steward runtime bytecode" >&2
  exit 1
}
printf 'Risk Steward: %d gas used, %d estimated\n' "$(jq -r .gasUsed <<<"$result")" "$estimate"
