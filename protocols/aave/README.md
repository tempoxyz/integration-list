# Aave V4 on Tempo

The [Tempo market tests](https://github.com/aave/aave-v4/tree/0e4c59a9999b45b711eacbb73a71967195d23e2e/scripts/markets/tempo/tests)
fork mainnet at block 54,259,000. They check deployment gas per transaction,
configuration, handover and the activated market. When updating the pin, sync
`libraries` with `TEMPO_LIBRARIES` in Aave's [Makefile](https://github.com/aave/aave-v4/blob/0e4c59a9999b45b711eacbb73a71967195d23e2e/Makefile#L53).

Shadow replay watches [Aave's Tempo contracts](https://github.com/aave-dao/aave-address-book/blob/3445adc95aa890d93dc8f194fea91fe926e6e325/src/AaveV4Tempo.sol).

## Run both regressions

From the repo root, run `./regressions aave`. Both failures must reproduce.
Use Docker, Bash, curl, jq, sha256sum, Git and [Tempo’s build prerequisites](https://github.com/tempoxyz/tempo#readme)
with Rust 1.100.0 via rustup. The first run builds and caches the
[pinned T17 binaries](https://github.com/tempoxyz/tempo/commit/e6d5af8f02c11275a1b78022b2ff8dadd1f6e32b)
under `target/tempo/`.

## Reproduce the original Hub deployment

Run [`tests/aave/hub.sh`](../../tests/aave/hub.sh) without building Tempo. It checks the
[failed batch](https://explore.tempo.xyz/tx/0xda8dcd8a54c58f0265601a580b6aced1e64a009b1d65852dfe2efc42144225e3)
against Aave’s deployment gas budget at parent block 43,344,716. The script
succeeds only when T0 passes and T1 fails the gas assertion.

This recreates the impact of [TIP-1000](https://github.com/tempoxyz/tempo/pull/2166)
on the original creation bytecode. The pricing was already active when Aave
deployed. Nightly checks run the [split deployment](https://github.com/aave/aave-v4/pull/1385).

## Reproduce the T17 gas estimation failure

[Aave’s Risk Steward deployment](https://explore.tempo.xyz/tx/0xb7fac3eaed4ac7d2c3167a30fefa5ab82b7ecec7445af723ecdc93f0e5527373)
uses 21,169,554 gas on T16 and 51,264,816 on [T17](https://github.com/tempoxyz/tempo/pull/8042)
in local simulations. The [reproducer](../../tests/aave/t17.sh) requires T17 to
hit the default 50M RPC cap during estimation. T16 at defaults and T17 with a 100M RPC cap
must reproduce the mainnet runtime bytecode.

For a single dev node, run `ETH_RPC_URL=... tests/aave/t17.sh --check`.

## Replay an Ethereum user supply

Run `./regressions aave-synthetic`, or [`tests/aave-synthetic/supply.sh`](../../tests/aave-synthetic/supply.sh)
directly to print gas. It decodes a
[138.3 USDC supply](https://etherscan.io/tx/0x0263a9f41654589fa1b09b474c3404383b5ae694e7cebcbbc86c4259b53397df)
to Ethereum's Main Spoke and replays it as an OUSD approve and supply by an existing
OUSD holder on Tempo's Main Spoke at block 54,978,770. The Tempo spoke is still
halted there, so the flow first unhalts OUSD from the HubConfigurator role.

`eth_simulateV1` on mainnet is the oracle and must mint shares for exactly the
supplied amount. A prestate trace of the flow seeds T14, T16 and T17 dev nodes
built from the pinned binaries. Each must match the mainnet outcome and local T14 must match
mainnet gas exactly. Nothing is broadcast.
