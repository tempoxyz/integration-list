use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};
use test_case::test_case;

const SOURCE: &str = r#"repo = "https://github.com/example/protocol"
rev = "8123456789abcdef0123456789abcdef01234567"
"#;
const HEADER: &str = "name='example'\nowners=['@example']\n";
const ADDRESS: &str = "0xABababababababababababababababababababab";
const LABEL: &str = "[addresses.mainnet]\n'0xABababababababababababababababababababab'='Pool'\n";
const BUNDLE: &str = "ghcr.io/tempoxyz/tempo-integration@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const FORGE: &str = "ghcr.io/foundry-rs/foundry@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const MANIFEST_PATH: &str = "protocols/example/manifest.toml";
const LISTING: &str = "display_name='Example Pool'\nsource={repo='https://github.com/example/protocol',rev='8123456789abcdef0123456789abcdef01234567'}\n";

fn forge() -> String {
    format!("{HEADER}[forge]\n{SOURCE}profile = \"default\"\ngas = \"gas\"\n")
}

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tempo-integration"));
    cmd.current_dir(root);
    cmd
}

fn write_protocol(dir: &TempDir, name: &str, text: &str) {
    let path = dir.path().join("protocols").join(name);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("manifest.toml"), text).unwrap();
}

fn fixture(text: &str) -> TempDir {
    let dir = tempdir().unwrap();
    write_protocol(&dir, "example", text);
    dir
}

fn validate(dir: &TempDir) -> Output {
    cli(dir.path()).arg("validate").output().unwrap()
}

fn plan(text: &str) -> String {
    let dir = fixture(text);
    success(cli(dir.path()).arg("plan").output().unwrap())
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn failure(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(err.contains(expected), "expected {expected:?}, got {err:?}");
}

#[test]
fn forge_matrix() {
    assert_eq!(
        plan(&forge()),
        "lanes=[{\"check\":\"forge\",\"lane\":\"baseline\",\"protocol\":\"example\"},{\"check\":\"forge\",\"lane\":\"candidate\",\"protocol\":\"example\"}]\nforge=[\"example\"]\ngas=[\"example\"]\n"
    );
}

#[test]
fn labels_add_no_jobs() {
    assert_eq!(
        plan(&format!("{HEADER}{LABEL}")),
        "lanes=[]\nforge=[]\ngas=[]\n"
    );
}

#[test_case("", "no addresses or checks")]
#[test_case("tier='required'", "unknown variant")]
#[test_case("contact='https://invalid'", "invalid contact")]
#[test_case("unknown=true", "unknown field")]
#[test_case("[addresses.devnet]\na='Pool'", "unknown variant")]
#[test_case("[addresses]", "empty networks")]
#[test_case("[addresses.mainnet]", "empty address list")]
#[test_case("[addresses.mainnet]\n'0x1'='Pool'", "invalid address")]
#[test_case("[shadow]\nenabled=true", "unknown field")]
#[test_case("[script]\ncommand='true'", "missing field")]
fn rejects_invalid_fields(fields: &str, expected: &str) {
    failure(validate(&fixture(&format!("{HEADER}{fields}"))), expected);
}

#[test_case("0xAB", "0xAG", "invalid address")]
#[test_case("0xAB", "0XAB", "invalid address")]
#[test_case("Pool", "", "invalid label")]
#[test_case("Pool", "Pool\u{202e}", "invalid label")]
#[test_case(
    "Pool",
    "12345678901234567890123456789012345678901234567890123456789012345",
    "invalid label"
)]
#[test_case("@example", "@bad user", "invalid owner")]
#[test_case(
    "@example",
    "@project/team",
    "owners must include an individual GitHub user"
)]
#[test_case("name='example'", "name='other'", "name must match directory")]
#[test_case(
    "[addresses.mainnet]",
    "tier='blocking'\n[addresses.mainnet]",
    "blocking requires script"
)]
fn rejects_invalid_registration(from: &str, to: &str, expected: &str) {
    let text = format!("{HEADER}{LABEL}").replace(from, to);
    failure(validate(&fixture(&text)), expected);
}

fn listing() -> String {
    format!("{HEADER}{LISTING}{LABEL}")
}

#[test_case("={", "'}")]
#[test_case("=[{", "'}]")]
#[test_case("={", "',path='contracts/evm'}")]
fn accepts_listing_metadata(open: &str, close: &str) {
    let text = listing().replace("={", open).replace("'}", close);
    assert_eq!(
        success(validate(&fixture(&text))),
        "Validated 1 protocols\n"
    );
}

#[test_case("Example Pool", "Pool ", "invalid display_name")]
#[test_case("protocol'", "protocol',status='matched'", "untagged enum")]
#[test_case("protocol'", "protocol',path='a/../b'", "invalid path")]
#[test_case("protocol'", "protocol',path='a/'", "invalid path")]
#[test_case("display_name", "repo='x'\ndisplay_name", "unknown field")]
fn rejects_invalid_listing(from: &str, to: &str, expected: &str) {
    failure(validate(&fixture(&listing().replace(from, to))), expected);
}

#[test_case("github.com", "github.com.evil", "invalid repo")]
#[test_case("github.com", "github.com@evil.com", "invalid repo")]
#[test_case("https:", "ssh:", "invalid repo")]
#[test_case("rev = \"", "rev = \"a", "invalid rev")]
#[test_case("rev = \"8", "rev = \"", "invalid rev")]
#[test_case("default", "x;echo", "invalid profile")]
#[test_case(
    "gas = \"gas\"",
    "libraries = ['src/Lib.sol:Lib:0x1234']",
    "invalid library"
)]
#[test_case("gas = \"gas\"", "libraries = ['--ffi']", "invalid library")]
#[test_case("gas = \"gas\"", "gas = true", "invalid type")]
#[test_case("gas = \"gas\"", "gas = 'x;y'", "invalid profile")]
#[test_case("gas = \"gas\"", "path = '../other'", "invalid path")]
#[test_case("gas = \"gas\"", "install = 'npx'", "unknown variant")]
#[test_case("gas = \"gas\"", "extra = true", "unknown field")]
#[test_case(
    "owners=['@example']",
    "owners=[]\ntier='blocking'",
    "owners must include an individual GitHub user"
)]
fn rejects_invalid_forge(from: &str, to: &str, expected: &str) {
    failure(validate(&fixture(&forge().replace(from, to))), expected);
}

#[test]
fn label_only_entries_do_not_count_toward_the_job_limit() {
    let dir = fixture(&format!("{HEADER}{LABEL}"));
    let forge = forge();
    let add_check = |id| {
        let name = format!("p{id}");
        write_protocol(&dir, &name, &forge.replace("example", &name));
    };
    for id in 0..48 {
        add_check(id);
    }
    assert_eq!(success(validate(&dir)), "Validated 49 protocols\n");
    add_check(48);
    failure(validate(&dir), "too many test entries");
}

#[test]
fn claims_are_unique_per_chain() {
    let dir = fixture(&format!("{HEADER}{LABEL}"));
    let conflict = format!("{HEADER}{LABEL}")
        .replace("example", "other")
        .to_lowercase();
    write_protocol(&dir, "other", &conflict);
    failure(validate(&dir), "duplicate address on Mainnet");
    write_protocol(&dir, "other", &conflict.replace("mainnet", "moderato"));
    assert_eq!(success(validate(&dir)), "Validated 2 protocols\n");
    let lower = ADDRESS.to_lowercase();
    write_protocol(
        &dir,
        "example",
        &format!("{HEADER}{LABEL}'{lower}'='Duplicate'"),
    );
    failure(validate(&dir), "duplicate address");
}

#[test]
fn rejects_oversized_and_symlinked_manifests() {
    let dir = fixture(&" ".repeat(16 * 1024 + 1));
    let file = dir.path().join(MANIFEST_PATH);
    failure(validate(&dir), "invalid manifest file");
    fs::remove_file(&file).unwrap();
    symlink("/dev/null", &file).unwrap();
    failure(validate(&dir), "invalid manifest file");
}

#[test]
fn review_uses_merged_project_owners_and_tier() {
    let text = format!("{HEADER}{LABEL}");
    let dir = fixture(&text.replace("'@example'", "'@Alice', '@bob', '@example/team'"));
    let proposed = fixture(&text.replace("@example", "@mallory"));
    let propose = |manifest: &str| write_protocol(&proposed, "example", manifest);
    let review = |author: &str, paths: &str| {
        let diff = dir.path().join("changes");
        fs::write(&diff, paths).unwrap();
        cli(dir.path())
            .arg("review")
            .arg(proposed.path())
            .args(["--author", author])
            .stdin(fs::File::open(diff).unwrap())
            .output()
            .unwrap()
    };
    let denied = |author| {
        failure(
            review(author, MANIFEST_PATH),
            "author does not own this entry",
        )
    };
    write_protocol(
        &proposed,
        "new",
        &text
            .replace("example", "new")
            .replace("mainnet", "moderato"),
    );
    assert_eq!(success(review("@new", "protocols/new/manifest.toml")), "");
    assert_eq!(success(review("@alice", MANIFEST_PATH)), "");
    assert_eq!(success(review("@bob", "protocols/example/README.md")), "");
    for author in ["@mallory", "@example/team", "@example"] {
        denied(author);
    }
    for paths in [
        ".github/CODEOWNERS".to_owned(),
        "harness/forge.sh".to_owned(),
        format!("{MANIFEST_PATH}\0src/main.rs\0"),
        format!("{MANIFEST_PATH}\0protocols/other/README.md"),
    ] {
        failure(
            review("@alice", &paths),
            "outside PRs may update only one protocol",
        );
    }
    propose(&format!(
        "{HEADER}tier='blocking'\n[script]\n{SOURCE}command='true'\n{LABEL}"
    ));
    failure(review("@alice", MANIFEST_PATH), "Tempo owns tier");
    let pilot = forge().replace("'@example'", "");
    propose(&pilot);
    failure(
        review("@alice", MANIFEST_PATH),
        "only Tempo can leave a project without owners",
    );
    write_protocol(&dir, "example", &pilot);
    let claimed = text.replace("@example", "@mallory");
    propose(&claimed);
    denied("@mallory");
    write_protocol(&dir, "example", &claimed);
    propose(&forge().replace("@example", "@mallory"));
    assert_eq!(success(review("@mallory", MANIFEST_PATH)), "");
    denied("@bob");
}

fn executable(root: &Path, name: &str, body: &str) {
    let file = root.join(name);
    fs::write(&file, format!("#!/bin/sh\nset -eu\n{body}")).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn plans_keep_forge_and_scripts_independent() {
    let script = format!("[script]\n{SOURCE}command='true'\n");
    let blocking = format!("tier='blocking'\n{}", forge());
    failure(validate(&fixture(&blocking)), "blocking requires script");
    success(validate(&fixture(&format!("{blocking}{script}"))));
    let dir = fixture(&format!("{}{script}", forge()));
    let filtered = |args: &[&str]| {
        cli(dir.path())
            .args(["plan", "--check"])
            .args(args)
            .output()
            .unwrap()
    };
    assert_eq!(
        success(filtered(&["script"])),
        plan(&format!("{HEADER}{script}"))
    );
    assert_eq!(
        success(filtered(&["forge", "--forks", "T14", "T15"])),
        plan(&forge())
    );
    let repeated = filtered(&["forge", "--forks", "T14", "T999", "--forks", "T14", "T15"]);
    assert_eq!(repeated.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&repeated.stderr).contains("cannot be used multiple times"));
    failure(
        filtered(&["script", "--forks", "T14", "T15"]),
        "--forks requires --check forge",
    );
    failure(
        filtered(&["forge", "--forks", "T14", "T14"]),
        "Forge comparison requires distinct hardforks",
    );
}

#[test_case("10", "true" => 1)]
#[test_case("0", "true" => 0)]
#[test_case("0", "false" => 10)]
#[test_case("0", "exit 127" => 1)]
#[test_case("0", "crash; true" => 10)]
#[test_case("0", "crash; false" => 10)]
fn script_distinguishes_setup_from_protocol_failure(genesis_exit: &str, command: &str) -> i32 {
    let dir = tempdir().unwrap();
    let root = dir.path();
    executable(
        root,
        "git",
        r#"case "$1" in init) mkdir protocol ;; rev-parse) echo rev ;; esac"#,
    );
    executable(root, "tempo-xtask", r#"exit "$GENESIS_EXIT""#);
    executable(root, "tempo", "echo $$ > node.pid; exec sleep 5");
    executable(root, "curl", "test -s node.pid && echo ok");
    executable(
        root,
        "crash",
        r#"pid=$(cat node.pid)
kill "$pid"
for _ in 1 2 3 4 5; do
    kill -0 "$pid" 2>/dev/null || exit 0
    sleep 0.02
done
exit 127"#,
    );
    executable(root, "jq", "grep -q ok");
    Command::new("bash")
        .current_dir(root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .env("GENESIS_EXIT", genesis_exit)
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/harness/lane.sh"))
        .args(["script", "T14", "repo", "rev", command])
        .status()
        .unwrap()
        .code()
        .unwrap()
}

#[test]
fn lane_verifies_before_pull_and_isolates_outputs() {
    let libraries = [
        format!("src/A.sol:A:{ADDRESS}"),
        format!("src/B.sol:B:{ADDRESS}"),
    ];
    let dir = fixture(&format!(
        "{}path = 'contracts/evm'\nlibraries = {libraries:?}\n[script]\n{SOURCE}command='true'\n",
        forge()
    ));
    let root = dir.path();
    let run = |check: &str, flag: &str, value: &str| {
        let mut cmd = cli(root);
        cmd.env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .env("EXPECTED_BUNDLE", BUNDLE)
            .env("EXPECTED_LIBRARIES", libraries.join(","))
            .args(["run", MANIFEST_PATH, "--check", check, flag, value]);
        cmd
    };
    let script = |bundle: &str| run("script", "--bundle", bundle);
    let forge = |fork: &str| {
        let mut cmd = run("forge", "--hardfork", fork);
        cmd.args(["--image", FORGE]);
        cmd
    };
    executable(root, "cosign", "echo \"$@\" > verification; exit 1");
    executable(
        root,
        "docker",
        r#"echo "$1" >> calls
case "$1" in
  inspect) echo "${MODE-false} T15" ;;
  run)
    for flag in --cap-drop=ALL --security-opt=no-new-privileges --workdir=/tmp --entrypoint=bash; do
        case " $* " in *" $flag "*) ;; *) exit 1 ;; esac
    done
    while test "$1" != -c; do
        case "$1" in
            -v) results=${2%:/results} ;;
            ghcr.io/*) image=$1 ;;
        esac
        shift
    done
    shift 3
    test "$2" = T15
    if test "$1" = script; then
        test "$image" = "$EXPECTED_BUNDLE"
        test "$5" = true
        exit "${SCRIPT_EXIT:-0}"
    fi
    test "$1" = forge
    case "$image" in ghcr.io/foundry-rs/foundry@sha256:*) ;; *) exit 1 ;; esac
    test "$6" = gas
    test "$7" = "$EXPECTED_LIBRARIES"
    test "$8" = contracts/evm
    printf '{"suite":{"test_results":{"test()":{"status":"%s"}}}}' "${TEST_STATUS:-Success}" > "$results/tests.json"
    if test -n "${REPORT_PADDING:-}"; then
        printf '%*s' "$REPORT_PADDING" '' >> "$results/tests.json"
    fi
    if test -n "${LANE_EXIT:-}"; then exit "$LANE_EXIT"; fi
    echo '##[error]legacy'
    echo '::error::protocol'
    printf '\r::notice::test\n' >&2
    if test -n "${NAMED:-}"; then mkdir "$results/snapshots"; echo '{"add":"91610","value":"99999999999999999999999"}' > "$results/snapshots/Hub.json"; fi
    if test -n "${EMPTY_SNAPSHOT:-}"; then : > "$results/snapshot"
    elif test -n "${SYMLINK_SNAPSHOT:-}"; then ln -s /etc/passwd "$results/snapshot"; else
        printf 'C:test() (gas: 7)\nC:fuzz(uint256) (runs: 256, μ: 9, ~: 8)\nC:invariant() (runs: 1, calls: 2, reverts: 3)\n' > "$results/snapshot"
    fi ;;
esac"#,
    );
    failure(
        script("ghcr.io/tempoxyz/tempo-integration:latest")
            .output()
            .unwrap(),
        "invalid bundle",
    );
    assert!(!root.join("verification").exists());
    failure(
        script(BUNDLE).output().unwrap(),
        "bundle signature verification failed",
    );
    let args = fs::read_to_string(root.join("verification")).unwrap();
    assert!(args.contains("--certificate-identity https://github.com/tempoxyz/tempo/.github/workflows/integration-bundle.yml@refs/heads/main"));
    assert!(args.contains("--certificate-oidc-issuer https://token.actions.githubusercontent.com"));
    assert!(args.contains("-a compat=false"));
    failure(
        script(BUNDLE).arg("--compat").output().unwrap(),
        "bundle signature verification failed",
    );
    assert!(
        fs::read_to_string(root.join("verification"))
            .unwrap()
            .contains("-a compat=true")
    );
    assert!(!root.join("calls").exists());
    executable(root, "cosign", "exit 0");
    executable(root, "git", "echo wrong-revision");
    failure(
        script(BUNDLE).args(["--checkout", "."]).output().unwrap(),
        "private checkout does not match pin",
    );
    assert_eq!(
        fs::read_to_string(root.join("calls")).unwrap(),
        "pull\ninspect\n"
    );
    success(script(BUNDLE).output().unwrap());
    failure(
        script(BUNDLE).env("MODE", "true").output().unwrap(),
        "bundle mode mismatch",
    );
    failure(
        script(BUNDLE).env("MODE", "").output().unwrap(),
        "missing bundle labels",
    );
    failure(
        script(BUNDLE).arg("--compat").output().unwrap(),
        "bundle mode mismatch",
    );
    success(
        script(BUNDLE)
            .arg("--compat")
            .env("MODE", "true")
            .output()
            .unwrap(),
    );
    assert!(!root.join("gas.txt").exists());
    failure(
        script(BUNDLE).env("SCRIPT_EXIT", "1").output().unwrap(),
        "lane setup failed",
    );
    let failed = script(BUNDLE).env("SCRIPT_EXIT", "10").output().unwrap();
    assert_eq!(failed.status.code(), Some(10));
    executable(root, "cosign", "exit 1");
    failure(
        run("forge", "--hardfork", "T15").output().unwrap(),
        "forge requires --image",
    );
    failure(
        run("forge", "--hardfork", "T15")
            .args(["--image", "ghcr.io/foundry-rs/foundry:stable"])
            .output()
            .unwrap(),
        "invalid Forge image",
    );
    failure(
        run("forge", "--bundle", BUNDLE).output().unwrap(),
        "forge requires --hardfork",
    );
    failure(
        run("script", "--hardfork", "T15").output().unwrap(),
        "script requires --bundle",
    );
    failure(
        forge("T15").env("TEST_STATUS", "Skipped").output().unwrap(),
        "no Forge tests passed",
    );
    let failed = forge("T15").env("TEST_STATUS", "Failure").output().unwrap();
    assert_eq!(failed.status.code(), Some(10));
    assert_eq!(
        fs::read_to_string(root.join("tests.json")).unwrap(),
        r#"{"suite":{"test_results":{"test()":{"status":"Failure","reason":null}}}}"#
    );
    fs::remove_file(root.join("gas.txt")).unwrap();
    // Failing gas tests leave no rows, which must not hide the test results.
    let failed = forge("T15")
        .envs([("TEST_STATUS", "Failure"), ("EMPTY_SNAPSHOT", "1")])
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(10));
    assert!(!root.join("gas.txt").exists());
    failure(
        forge("T15").env("EMPTY_SNAPSHOT", "1").output().unwrap(),
        "invalid gas snapshot",
    );
    failure(
        forge("T15").env("LANE_EXIT", "1").output().unwrap(),
        "lane setup failed",
    );
    failure(
        forge("T15").env("SYMLINK_SNAPSHOT", "1").output().unwrap(),
        "invalid gas snapshot",
    );
    let logs = success(
        forge("T15")
            .env("REPORT_PADDING", "8000000")
            .output()
            .unwrap(),
    );
    assert!(logs.ends_with("| # #[error]legacy\n| ::error::protocol\n| ::notice::test\n"));
    assert_eq!(
        fs::read_to_string(root.join("gas.txt")).unwrap(),
        "C:test()\t7\n"
    );
    success(forge("T15").env("NAMED", "1").output().unwrap());
    assert_eq!(
        fs::read_to_string(root.join("gas.txt")).unwrap(),
        "Hub.add\t91610\n"
    );
}

#[test_case("soldeer", "ghcr.io/foundry-rs/foundry@")]
#[test_case("yarn", "docker.io/library/node@")]
fn installs_dependencies_before_forge(installer: &str, image: &str) {
    let dir = fixture(&format!("{HEADER}[forge]\n{SOURCE}install='{installer}'\n"));
    let root = dir.path();
    executable(
        root,
        "docker",
        r#"test "$1" = run || exit 0
while test "$1" != -c; do
    case "$1" in
        -v) results=${2%:/results} ;;
        *@sha256:*) image=$1 ;;
    esac
    shift
done
shift 3
echo "$1 $image $5" >> calls
case "$1" in
  install) echo archive > "$results/source/root.tar"; exit "${INSTALL_EXIT:-0}" ;;
  forge)
    test -s "$results/source/root.tar"
    echo '{"A":{"test_results":{"test()":{"status":"Success"}}}}' > "$results/tests.json" ;;
esac"#,
    );
    let run = |exit: &str| {
        cli(root)
            .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .env("INSTALL_EXIT", exit)
            .args(["run", MANIFEST_PATH, "--check", "forge"])
            .args(["--hardfork", "T15", "--image", FORGE])
            .output()
            .unwrap()
    };
    failure(run("1"), "installing dependencies failed");
    success(run("0"));
    let calls = fs::read_to_string(root.join("calls")).unwrap();
    let calls: Vec<_> = calls.lines().collect();
    assert_eq!(calls.len(), 3);
    for call in &calls[..2] {
        assert!(call.starts_with(&format!("install {image}")) && call.ends_with(installer));
    }
    assert_eq!(calls[2], format!("forge {FORGE} default"));
}

/// Forge results of one suite, with a reason for each failure.
fn report(root: &Path, name: &str, tests: &[(&str, &str)]) {
    let results: Vec<_> = tests
        .iter()
        .map(|(test, status)| {
            format!(r#""{test}":{{"status":"{status}","reason":"a|b\n<c>","logs":[]}}"#)
        })
        .collect();
    let json = format!(
        r#"{{"test/A.t.sol:A":{{"duration":"1ms","test_results":{{{}}}}}}}"#,
        results.join(",")
    );
    fs::write(root.join(name), json).unwrap();
}

#[test_case(&[("ok()", "Success"), ("bad()", "Failure")], &[("ok()", "Success"), ("bad()", "Failure")] => (0, 0, 1); "fails on both")]
#[test_case(&[("ok()", "Success"), ("bad()", "Failure")], &[("ok()", "Failure"), ("bad()", "Failure")] => (10, 1, 1); "new failure")]
#[test_case(&[("ok()", "Success"), ("bad()", "Failure")], &[("ok()", "Success"), ("bad()", "Success")] => (0, 0, 0); "fixed")]
#[test_case(&[("ok()", "Success"), ("skip()", "Skipped")], &[("ok()", "Skipped"), ("skip()", "Failure")] => (10, 1, 0); "skipped before")]
#[test_case(&[("ok()", "Success")], &[("setUp()", "Failure")] => (10, 1, 0); "candidate setup")]
fn compares_tests_by_name(
    baseline: &[(&str, &str)],
    candidate: &[(&str, &str)],
) -> (i32, usize, usize) {
    let dir = tempdir().unwrap();
    report(dir.path(), "baseline.json", baseline);
    report(dir.path(), "candidate.json", candidate);
    let output = compare(dir.path());
    let text = String::from_utf8(output.stdout).unwrap();
    let rows = |title: &str| {
        let table = text.split("\n\n").find(|table| table.contains(title));
        table.map_or(0, |table| table.matches("| test/A.t.sol:A.").count())
    };
    (
        output.status.code().unwrap(),
        rows("| Fails only on T15 |"),
        rows("| Fails on both T14 and T15 |"),
    )
}

fn compare(root: &Path) -> Output {
    cli(root)
        .args(["compare", "baseline.json", "candidate.json"])
        .args(["--forks", "T14", "T15"])
        .output()
        .unwrap()
}

#[test_case("setUp()")]
#[test_case("constructor()")]
fn comparison_covers_setup_failures_and_untrusted_text(setup: &str) {
    let dir = tempdir().unwrap();
    let root = dir.path();
    report(root, "candidate.json", &[("test_a()", "Failure")]);
    report(root, "baseline.json", &[(setup, "Failure")]);
    failure(compare(root), "no test passes on T14");
    // The suite did not run on the baseline, so its failures are not new.
    fs::write(
        root.join("baseline.json"),
        r#"{"test/A.t.sol:A":{"test_results":{"SETUP":{"status":"Failure","reason":null}}},"B":{"test_results":{"test()":{"status":"Success","reason":null}}}}"#
            .replace("SETUP", setup),
    )
    .unwrap();
    assert_eq!(
        success(compare(root)),
        "0 tests fail only on T15, 1 fail on both T14 and T15.\n\n\
         | Fails on both T14 and T15 | Reason |\n| --- | --- |\n\
         | test/A.t.sol:A.test_a() | ab c |\n"
    );
}
