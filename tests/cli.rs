use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::{TempDir, tempdir};
use test_case::test_case;

const FORGE: &str = r#"name = "example"
owners = ["@example"]
[forge]
repo = "https://github.com/example/protocol"
rev = "8123456789abcdef0123456789abcdef01234567"
profile = "default"
gas = true
"#;
const HEADER: &str = "name='example'\nowners=['@example']\n";
const ADDRESS: &str = "0xABababababababababababababababababababab";
const LABEL: &str = "[addresses.mainnet]\n'0xABababababababababababababababababababab'='Pool'\n";
const BUNDLE: &str = "ghcr.io/tempoxyz/tempo-integration@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PATH: &str = "protocols/example/manifest.toml";

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tempo-integration"));
    cmd.current_dir(root);
    cmd
}

fn fixture(text: &str) -> TempDir {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("protocols/example")).unwrap();
    fs::write(dir.path().join(PATH), text).unwrap();
    dir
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
    let dir = fixture(FORGE);
    let output = success(cli(dir.path()).arg("plan").output().unwrap());
    assert_eq!(
        output,
        "lanes=[{\"check\":\"forge\",\"lane\":\"baseline\",\"protocol\":\"example\"},{\"check\":\"forge\",\"lane\":\"candidate\",\"protocol\":\"example\"}]\ngas=[\"example\"]\n"
    );
}

#[test_case("")]
#[test_case("[shadow]\nenabled=false")]
#[test_case("[shadow]\nenabled=true")]
#[test_case("[shadow]\nchain='moderato'\ncontracts=['0xabababababababababababababababababababab']")]
fn no_forge_or_script_jobs(shadow: &str) {
    let dir = fixture(&format!("{HEADER}{LABEL}{shadow}"));
    assert_eq!(
        success(cli(dir.path()).arg("plan").output().unwrap()),
        "lanes=[]\ngas=[]\n"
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
#[test_case("[shadow]\nenabled=true", "select a registered shadow chain")]
#[test_case("[shadow]\nenabled='false'", "untagged enum")]
#[test_case("[shadow]\nenabled=true\ncontracts=[]", "untagged enum")]
#[test_case("[shadow]\nchain='mainnet'\ncontracts=['0x1']", "invalid address")]
#[test_case("[shadow]\nchain='moderato'\ncontracts=[]", "invalid contracts")]
#[test_case("[script]\ncommand='true'", "missing field")]
fn rejects_invalid_fields(fields: &str, expected: &str) {
    let dir = fixture(&format!("{HEADER}{fields}"));
    failure(cli(dir.path()).arg("validate").output().unwrap(), expected);
}

#[test_case("Pool", "", "invalid label")]
#[test_case("Pool", "Pool\u{202e}", "invalid label")]
#[test_case(
    "Pool",
    "12345678901234567890123456789012345678901234567890123456789012345",
    "invalid label"
)]
#[test_case("@example", "@bad user", "invalid owner")]
#[test_case("name='example'", "name='other'", "name must match directory")]
#[test_case(
    "[addresses.mainnet]",
    "tier='blocking'\n[addresses.mainnet]",
    "blocking requires checks"
)]
fn rejects_invalid_registration(from: &str, to: &str, expected: &str) {
    let dir = fixture(&format!("{HEADER}{LABEL}").replace(from, to));
    failure(cli(dir.path()).arg("validate").output().unwrap(), expected);
}

#[test_case("github.com", "github.com.evil", "invalid repo")]
#[test_case("github.com", "github.com@evil.com", "invalid repo")]
#[test_case("https:", "ssh:", "invalid repo")]
#[test_case("rev = \"", "rev = \"a", "invalid rev")]
#[test_case("rev = \"8", "rev = \"", "invalid rev")]
#[test_case("default", "x;echo", "invalid profile")]
#[test_case("gas = true", "gas = 'yes'", "invalid type")]
#[test_case("gas = true", "extra = true", "unknown field")]
fn rejects_invalid_forge(from: &str, to: &str, expected: &str) {
    let dir = fixture(&FORGE.replace(from, to));
    failure(cli(dir.path()).arg("validate").output().unwrap(), expected);
}

#[test]
fn script_and_shadow() {
    let source = FORGE
        .split("profile =")
        .next()
        .unwrap()
        .replace("[forge]", "[script]");
    let dir = fixture(&format!(
        "{source}command='forge script Deploy'\n{LABEL}[shadow]\nenabled=true"
    ));
    let output = success(cli(dir.path()).arg("plan").output().unwrap());
    assert_eq!(
        output,
        "lanes=[{\"check\":\"script\",\"lane\":\"baseline\",\"protocol\":\"example\"},{\"check\":\"script\",\"lane\":\"candidate\",\"protocol\":\"example\"}]\ngas=[]\n"
    );
}

#[test]
fn label_only_entries_do_not_count_toward_the_job_limit() {
    let dir = fixture(&format!("{HEADER}{LABEL}"));
    let add_check = |id| {
        let path = dir.path().join(format!("protocols/p{id}"));
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("manifest.toml"),
            FORGE.replace("example", &format!("p{id}")),
        )
        .unwrap();
    };
    for id in 0..48 {
        add_check(id);
    }
    assert_eq!(
        success(cli(dir.path()).arg("validate").output().unwrap()),
        "Validated 49 protocols\n"
    );
    add_check(48);
    failure(
        cli(dir.path()).arg("validate").output().unwrap(),
        "too many test entries",
    );
}

#[test]
fn claims_are_unique_per_chain_and_replay_needs_one_network() {
    let dir = fixture(&format!("{HEADER}{LABEL}"));
    let other = dir.path().join("protocols/other");
    fs::create_dir(&other).unwrap();
    let conflict = format!("{HEADER}{LABEL}")
        .replace("example", "other")
        .to_lowercase();
    let validate = || cli(dir.path()).arg("validate").output().unwrap();
    fs::write(other.join("manifest.toml"), &conflict).unwrap();
    failure(validate(), "duplicate address on Mainnet");
    fs::write(
        other.join("manifest.toml"),
        conflict.replace("mainnet", "moderato"),
    )
    .unwrap();
    assert_eq!(success(validate()), "Validated 2 protocols\n");
    let file = dir.path().join(PATH);
    fs::write(
        &file,
        format!("{HEADER}{LABEL}'{}'='Duplicate'", ADDRESS.to_lowercase()),
    )
    .unwrap();
    failure(validate(), "duplicate address");
    let both = format!(
        "{HEADER}{LABEL}[addresses.moderato]\n'0x{:040x}'='Other'\n[shadow]\nenabled=true\n",
        1
    );
    fs::write(&file, &both).unwrap();
    failure(validate(), "select a registered shadow chain");
    fs::write(file, format!("{both}chain='mainnet'")).unwrap();
    assert_eq!(success(validate()), "Validated 2 protocols\n");
}

#[test]
fn limits_and_symlinks() {
    let labels: String = (0..65)
        .map(|i| format!("'0x{i:040x}'='Pool {i}'\n"))
        .collect();
    let text = format!("{HEADER}[addresses.mainnet]\n{labels}");
    let dir = fixture(&text);
    let file = dir.path().join(PATH);
    let validate = || cli(dir.path()).arg("validate").output().unwrap();
    assert_eq!(success(validate()), "Validated 1 protocols\n");
    fs::write(&file, format!("{text}[shadow]\nenabled=true")).unwrap();
    failure(validate(), "invalid contracts");
    fs::write(&file, " ".repeat(16385)).unwrap();
    failure(validate(), "invalid manifest file");
    fs::remove_file(&file).unwrap();
    symlink("/dev/null", &file).unwrap();
    failure(validate(), "invalid manifest file");
}

#[test]
fn review_uses_base_ownership_and_tier() {
    let dir = fixture(&format!("{HEADER}{LABEL}"));
    let proposed = fixture(&format!("{HEADER}{LABEL}"));
    fs::write(
        dir.path().join("CODEOWNERS"),
        "* @tempo\n/protocols/example/ @alice\n",
    )
    .unwrap();
    let review = |author: &str, paths: &str| {
        let mut child = cli(dir.path())
            .arg("review")
            .arg(proposed.path())
            .args(["--author", author])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(paths.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let new = proposed.path().join("protocols/new");
    fs::create_dir(&new).unwrap();
    fs::write(
        new.join("manifest.toml"),
        format!("{HEADER}{LABEL}")
            .replace("example", "new")
            .replace("mainnet", "moderato"),
    )
    .unwrap();
    assert_eq!(success(review("@new", "protocols/new/manifest.toml")), "");
    assert_eq!(success(review("@alice", PATH)), "");
    failure(review("@mallory", PATH), "author does not own this entry");
    failure(
        review("@alice", &format!("{PATH}\0src/main.rs\0")),
        "outside PRs may update only one protocol",
    );
    failure(
        review("@alice", &format!("{PATH}\0protocols/other/README.md")),
        "outside PRs may update only one protocol",
    );
    fs::write(
        proposed.path().join(PATH),
        format!("{HEADER}tier='blocking'\n{LABEL}[shadow]\nenabled=true"),
    )
    .unwrap();
    failure(review("@alice", PATH), "Tempo owns tier");
    assert_eq!(success(review("@tempo", PATH)), "");
}

fn executable(root: &Path, name: &str, body: &str) {
    let file = root.join(name);
    fs::write(&file, format!("#!/bin/sh\nset -eu\n{body}")).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn lane_verifies_before_pull_and_isolates_outputs() {
    let dir = fixture(FORGE);
    let root = dir.path();
    let run = |bundle: &str| {
        let mut cmd = cli(root);
        cmd.env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .args(["run", PATH, "--check", "forge", "--bundle", bundle]);
        cmd
    };
    executable(root, "cosign", "echo \"$@\" > verification; exit 1");
    executable(
        root,
        "docker",
        r#"echo "$1" >> calls
case "$1" in
  inspect) echo T15 ;;
  run)
    test "$3" = --cap-drop=ALL
    test "$4" = --security-opt=no-new-privileges
    test "$7" = -v
    test "$9" = 'ghcr.io/tempoxyz/tempo-integration@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'
    test "${14}" = forge && test "${15}" = T15
    test "${19}" = true
    echo '##[error]legacy'
    echo '::error::protocol'
    printf '\r::notice::test\n' >&2
    if test -n "${BAD:-}"; then ln -s /etc/passwd "${8%:/results}/snapshot"; else echo gas > "${8%:/results}/snapshot"; fi ;;
esac"#,
    );
    failure(
        run("ghcr.io/tempoxyz/tempo-integration:latest")
            .output()
            .unwrap(),
        "invalid bundle",
    );
    assert!(!root.join("verification").exists());
    failure(
        run(BUNDLE).output().unwrap(),
        "bundle signature verification failed",
    );
    let args = fs::read_to_string(root.join("verification")).unwrap();
    assert!(args.contains("--certificate-identity https://github.com/tempoxyz/tempo/.github/workflows/integration-bundle.yml@refs/heads/main"));
    assert!(args.contains("--certificate-oidc-issuer https://token.actions.githubusercontent.com"));
    assert!(!root.join("calls").exists());
    executable(root, "cosign", "exit 0");
    executable(root, "git", "echo wrong-revision");
    failure(
        run(BUNDLE).args(["--checkout", "."]).output().unwrap(),
        "private checkout does not match pin",
    );
    assert_eq!(
        fs::read_to_string(root.join("calls")).unwrap(),
        "pull\ninspect\n"
    );
    failure(
        run(BUNDLE).env("BAD", "1").output().unwrap(),
        "invalid gas snapshot",
    );
    let logs = success(run(BUNDLE).output().unwrap());
    assert!(logs.ends_with("| # #[error]legacy\n| ::error::protocol\n| ::notice::test\n"));
    assert_eq!(fs::read_to_string(root.join("gas.txt")).unwrap(), "gas\n");
}
