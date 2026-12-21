# Aave V4 on Tempo

The [Tempo market tests](https://github.com/aave/aave-v4/tree/0e4c59a9999b45b711eacbb73a71967195d23e2e/scripts/markets/tempo/tests)
fork mainnet at block 54,259,000. They check deployment gas per transaction,
configuration, handover and the activated market. When updating the pin, sync
`libraries` with `TEMPO_LIBRARIES` in Aave's [Makefile](https://github.com/aave/aave-v4/blob/0e4c59a9999b45b711eacbb73a71967195d23e2e/Makefile#L53).

Shadow replay watches [Aave's Tempo contracts](https://github.com/aave-dao/aave-address-book/blob/3445adc95aa890d93dc8f194fea91fe926e6e325/src/AaveV4Tempo.sol).

## Reproduce the original Hub deployment

Run [`tests/aave/hub.sh`](../../tests/aave/hub.sh) with Docker. It checks the
[failed batch](https://explore.tempo.xyz/tx/0xda8dcd8a54c58f0265601a580b6aced1e64a009b1d65852dfe2efc42144225e3)
against Aave’s deployment gas budget at parent block 43,344,716. The script
succeeds only when T0 passes and T1 fails the gas assertion.

This recreates the impact of [TIP-1000](https://github.com/tempoxyz/tempo/pull/2166)
on the original creation bytecode. The pricing was already active when Aave
deployed. Nightly checks run the [split deployment](https://github.com/aave/aave-v4/pull/1385).
