# Aave V4 on Tempo

The [Tempo market tests](https://github.com/aave/aave-v4/tree/0e4c59a9999b45b711eacbb73a71967195d23e2e/scripts/markets/tempo/tests)
fork mainnet at block 54,259,000. They check deployment gas per transaction,
configuration, handover and the activated market. When updating the pin, sync
`libraries` with `TEMPO_LIBRARIES` in Aave's [Makefile](https://github.com/aave/aave-v4/blob/0e4c59a9999b45b711eacbb73a71967195d23e2e/Makefile#L53).

Shadow replay watches [Aave's Tempo contracts](https://github.com/aave-dao/aave-address-book/blob/3445adc95aa890d93dc8f194fea91fe926e6e325/src/AaveV4Tempo.sol).
Check the transaction index before attributing a block finding to Aave.
Both checks are advisory. Tempo maintains the pilot until Aave confirms its owners.
