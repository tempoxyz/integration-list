#!/usr/bin/env bash
# Checks that a Tempo token accepts calldata with extra bytes at the end, which some partners send.
# T11 rejected it, which broke Relay's transfers and token supply reads padded to 32 bytes. Tests
# that use mock tokens do not catch this.
set -euo pipefail
cd "$(dirname "$0")/../.."
source harness/regressions.sh

token=0x20c0000000000000000000000000000000000000 # pathUSD
sender=0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266 # First dev account.
zeros=$(printf '0%.0s' {1..64})
total_supply=0x18160ddd
transfer=0xa9059cbb${zeros:2}aa${zeros:1}1

# Print the calls that return a word. A call without an answer counts as rejected.
accepted_calls() {
  local name input
  while read -r name input; do
    rpc "$ETH_RPC_URL" eth_call "[{\"from\":\"$sender\",\"to\":\"$token\",\"data\":\"$input\"},\"latest\"]" |
      jq -r --arg name "$name" 'select(.result // "" | length == 66) | $name' || true
  done <<CALLS
plain-read $total_supply
padded-read $total_supply${zeros:8}
plain-transfer $transfer
transfer-with-order-id $transfer${zeros:4}beef
CALLS
}

expect_accepted() {
  local accepted
  accepted=$(accepted_calls | paste -sd ' ' -)
  echo "accepts ${accepted:-nothing}"
  [[ $accepted == "$1" ]]
}

accepts_all() { expect_accepted 'plain-read padded-read plain-transfer transfer-with-order-id'; }
rejects_extra_bytes() { expect_accepted 'plain-read plain-transfer'; }

if [[ ${1:-} == --check ]]; then
  accepts_all
else
  use_tempo bf0c0b8bc2b1836d1db21c98850b6d823372f899
  with_node T10 accepts_all
  with_node T11 rejects_extra_bytes
  for fork in T12 T14 T15; do with_node "$fork" accepts_all; done
fi
