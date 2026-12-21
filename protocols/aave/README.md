# Aave V4 on Tempo

The [Tempo market tests](https://github.com/aave/aave-v4/tree/0e4c59a9999b45b711eacbb73a71967195d23e2e/scripts/markets/tempo/tests)
fork mainnet at block 54,259,000. They check deployment gas per transaction,
configuration, handover and the activated market. When updating the pin, sync
`libraries` with `TEMPO_LIBRARIES` in Aave's [Makefile](https://github.com/aave/aave-v4/blob/0e4c59a9999b45b711eacbb73a71967195d23e2e/Makefile#L53).

Shadow replay watches [Aave's Tempo contracts](https://github.com/aave-dao/aave-address-book/blob/3445adc95aa890d93dc8f194fea91fe926e6e325/src/AaveV4Tempo.sol).

## Run both regressions

Both regressions must reproduce for the suite to pass. Default tests and nightly
jobs skip these checks. Run from this repo with Docker, Rust 1.100, the
[Tempo build prerequisites](https://github.com/tempoxyz/tempo#readme), Bash, curl, jq and sha256sum.

```sh
git clone --filter=blob:none --no-checkout https://github.com/tempoxyz/tempo.git ../tempo-t17
git -C ../tempo-t17 checkout --detach e6d5af8f02c11275a1b78022b2ff8dadd1f6e32b
(cd ../tempo-t17 && cargo build --locked -p tempo --bin tempo -p tempo-xtask --bin tempo-xtask)
PATH="$PWD/../tempo-t17/target/debug:$PATH" cargo test --locked --test aave -- --ignored
```

## Reproduce the original Hub deployment

Run [`tests/aave/hub.sh`](../../tests/aave/hub.sh) with Docker. It checks the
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

For a single dev node, run `ETH_RPC_URL=... tests/aave/risk-steward.sh`.
