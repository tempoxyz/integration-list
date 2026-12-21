// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {AaveV4TempoPhasedDeployBase} from 'scripts/markets/tempo/tests/AaveV4TempoPhasedDeploy.t.sol';

contract HistoricalHubTest is AaveV4TempoPhasedDeployBase {
  function setUp() public override {
    vm.createSelectFork('tempo', 43_344_716);
  }

  function test_originalHubFits() public {
    (uint256 used, address batch) = _replay(Broadcast(true, address(0), vm.envBytes('HUB_INITCODE')));
    assertGt(batch.code.length, 0);
    emit log_named_uint('Hub batch gas', used);
    assertLt(used, MAX_TX_GAS, 'Hub batch exceeds gas budget');
  }
}
