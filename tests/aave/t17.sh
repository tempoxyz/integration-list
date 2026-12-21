#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source harness/regressions.sh

input=$(deployment_input 0xb7fac3eaed4ac7d2c3167a30fefa5ab82b7ecec7445af723ecdc93f0e5527373 \
  f7751b0ccd105b27aa4a7aef83d4f62b0ea89a48f28ce9012e6e288b03fb62c7)
sender=0x26d595dddbad81bf976ef6f24686a12a800b141f
overrides="{\"$sender\":{\"nonce\":\"0x6\"}}"
call="{\"from\":\"$sender\",\"input\":\"$input\"}"

estimate_gas() {
  rpc "$ETH_RPC_URL" eth_estimateGas "[$call,\"latest\",$overrides]"
}

expect_cap() {
  estimate_gas | jq -er '.error | select(.code == -32003 and .message == "out of gas: gas required exceeds: 50000000") | .message'
}

check_deployment() {
  estimate=$(estimate_gas | jq -er '.result // error(.error.message)')
  block=$(jq -cn --argjson call "$call" --arg gas "$estimate" --argjson state "$overrides" \
    '{stateOverrides:$state,calls:[$call + {gas:$gas}]}')
  result=$(rpc "$ETH_RPC_URL" eth_simulateV1 "[{\"blockStateCalls\":[$block]},\"latest\"]" |
    jq -ec '.result[0].calls[0] | select(.status == "0x1" and .gasUsed)')
  verify_code "$(jq -r .returnData <<<"$result")" ad091bc4c1f26f67077631a62cb30913454afb7b90f74c6182b84b1be40f4adf runtime
  printf 'Risk Steward: %d gas used, %d estimated\n' "$(jq -r .gasUsed <<<"$result")" "$estimate"
}

if [[ ${1:-} == --check ]]; then
  check_deployment
else
  use_tempo e6d5af8f02c11275a1b78022b2ff8dadd1f6e32b
  with_node T16 check_deployment
  with_node T17 expect_cap
  with_node T17 check_deployment --rpc.gascap 100000000
fi
