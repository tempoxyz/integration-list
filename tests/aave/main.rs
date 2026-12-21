use std::process::Command;
use test_case::test_case;

#[test_case("hub")]
#[test_case("t17")]
#[ignore = "requires Tempo mainnet RPC, Docker and the T17 binaries"]
fn reproduce(script: &str) {
    let output = Command::new(format!("tests/aave/{script}.sh"))
        .output()
        .unwrap();
    print!("{}", String::from_utf8_lossy(&output.stdout));
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{}", output.status);
}
