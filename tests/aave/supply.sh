#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source harness/regressions.sh

# Ethereum: a first-time 138.3 USDC supply to Aave V4's Main Spoke (USDC reserve 7).
{ read -r reserve; read -r amount; } < <(mainnet_args 0x0263a9f41654589fa1b09b474c3404383b5ae694e7cebcbbc86c4259b53397df \
  0x94e7a5dcbe816e498b89ab752661904e2f56c485 'supply(uint256,uint256,address)')
[[ $reserve == 7 ]]

# Tempo: the same amount of OUSD (reserve 1, 6 decimals) by an existing holder without a position.
# The Main Spoke is still halted at this block, so the role allowed to unhalt it does so first.
spoke=0x4bd03a51f49e67ed111fa4be31c0a3896296ae12
hub=0x75c61fc40bb17f74008ae035996842fa734228bc
configurator=0xbc4af653f60ca0be24acb34a8738dfea65c4d55e
operator=0x74516924b6385f7f2290c5d8edd809afeae88429
ousd=0x20c0000000000000000000006a37da5c996874be
user=0x58aa7ce42e1d13b2919e2ac7e006c4fbc171442c

use_tempo e6d5af8f02c11275a1b78022b2ff8dadd1f6e32b
replay_flow 54978770 ".[3].returnData == \"$(cast abi-encode 'f(uint256)' "$amount")\"" \
  "$(synthetic_call $operator $configurator 'updateSpokeHalted(address,uint256,address,bool)' $hub 1 $spoke false)" \
  "$(synthetic_call $user $ousd 'approve(address,uint256)' $spoke "$amount")" \
  "$(synthetic_call $user $spoke 'supply(uint256,uint256,address)' 1 "$amount" $user)" \
  "$(synthetic_call $user $spoke 'getUserSuppliedAssets(uint256,address)' 1 $user)"
