use crate::manifest::{Installer, Manifest, ensure_matches};
use clap::{Args, ValueEnum};
use eyre::{OptionExt, Result, WrapErr, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, Permissions},
    io::{self, BufRead, BufReader, Read, Seek, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode, ExitStatus},
    time::Duration,
};
use wait_timeout::ChildExt;

// The workflow reports only this exit code as a protocol failure.
const PROTOCOL_FAILURE: u8 = 10;
const SIGNER: &str =
    "https://github.com/tempoxyz/tempo/.github/workflows/integration-bundle.yml@refs/heads/main";
// Node.js 24 with Corepack and Git. Only installs dependencies, so Forge never sees Node.js.
const NODE_IMAGE: &str = "docker.io/library/node@sha256:94e2ee3f505eff24c7ce2b866a6df9285f9652c42c9beefd1070ec3effc13e1f";
const LANE_SCRIPT: &str = include_str!("../harness/lane.sh");
// Archive the pinned commit and each submodule at its recorded commit. Git archive skips submodules.
const EXPORT_SCRIPT: &str = r#"
git diff --cached --quiet "$1" || { echo 'staged changes differ from the pin' >&2; exit 1; }
status=$(git submodule status --recursive)
if [[ -n $status ]] && grep -v '^ ' <<<"$status" >&2; then
  echo 'submodules must be checked out at their recorded commits' >&2
  exit 1
fi
git archive --format=tar -o "$SOURCE/root.tar" "$1"
git submodule foreach --quiet --recursive 'git archive --format=tar --prefix="$displaypath/" \
  -o "$SOURCE/$(printf %s "$displaypath" | git hash-object --stdin).tar" "$sha1"'
"#;
const SETUP_TIMEOUT_SECS: u64 = 2 * 60;
const INSTALL_TIMEOUT_SECS: u64 = 15 * 60;
const MAX_REPORT_BYTES: u64 = 64_000_000;
const MAX_SNAPSHOT_BYTES: u64 = 8_000_000;
const MAX_REPORT_ROWS: usize = 500;

/// Run one protocol check in a digest-pinned container.
#[derive(Args)]
pub(crate) struct Run {
    /// Path to protocols/NAME/manifest.toml.
    manifest: PathBuf,
    /// Check declared in the manifest.
    #[arg(long)]
    check: Check,
    /// Signed RPC bundle by digest for script checks.
    #[arg(long, conflicts_with = "hardfork")]
    bundle: Option<String>,
    /// Require an advisory PR bundle instead of a release bundle.
    #[arg(long, requires = "bundle")]
    compat: bool,
    /// Tempo hardfork that the Forge image supports.
    #[arg(long)]
    hardfork: Option<String>,
    /// Foundry release image by index digest for Forge checks.
    #[arg(long, requires = "hardfork")]
    image: Option<String>,
    /// Export the pinned commit of a local repository for private CI.
    #[arg(long)]
    checkout: Option<PathBuf>,
}

impl Run {
    /// Return exit code 10 for failed protocol checks. Setup errors invalidate the comparison.
    pub fn execute(self) -> Result<ExitCode> {
        let entry = Manifest::read_and_claim(&self.manifest, &mut HashSet::new())
            .wrap_err_with(|| self.manifest.display().to_string())?;
        let results = tempfile::tempdir()?;
        let dir = results.path().join("results");
        fs::create_dir(&dir)?;
        let configure = |image: &str, kind: &str, fork: &str| {
            println!("{} {kind} {fork} {image}", entry.name);
            let mut docker = Command::new("docker");
            docker.args([
                "run",
                "--rm",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
                "--pids-limit=1024",
                "--memory=10g",
                "-v",
                &format!("{}:/results", dir.display()),
                "--workdir=/tmp",
                "--entrypoint=bash",
                image,
                "-c",
                LANE_SCRIPT,
                "lane",
                kind,
                fork,
            ]);
            docker
        };
        let mut install = None;
        let (docker, rev, gas) = match self.check {
            Check::Forge => {
                let spec = entry.forge.as_ref().ok_or_eyre("no forge check")?;
                let fork = self
                    .hardfork
                    .as_deref()
                    .ok_or_eyre("forge requires --hardfork")?;
                let image = self.image.as_deref().ok_or_eyre("forge requires --image")?;
                ensure_matches!(
                    image,
                    r"ghcr\.io/foundry-rs/foundry@sha256:[0-9a-f]{64}",
                    "Forge image",
                );
                pull(image)?;
                let profile = spec.profile.as_deref().unwrap_or("default");
                let gas = spec.gas.as_deref().unwrap_or_default();
                let path = spec.path.as_deref().unwrap_or(".");
                if let Some(installer) = spec.install {
                    let image = if installer == Installer::Soldeer {
                        image
                    } else {
                        pull(NODE_IMAGE)?;
                        NODE_IMAGE
                    };
                    let mut docker = configure(image, "install", fork);
                    docker.args([&spec.repo, &spec.rev, installer.name(), path]);
                    install = Some(docker);
                }
                let mut docker = configure(image, "forge", fork);
                docker
                    .args([&spec.repo, &spec.rev, profile, gas])
                    .arg(spec.libraries.join(","))
                    .arg(path);
                (docker, &spec.rev, spec.gas.is_some())
            }
            Check::Script => {
                let spec = entry.script.as_ref().ok_or_eyre("no script check")?;
                let bundle = self
                    .bundle
                    .as_deref()
                    .ok_or_eyre("script requires --bundle")?;
                let fork = verify_and_pull_bundle(bundle, self.compat)?;
                let mut docker = configure(bundle, "script", &fork);
                docker.args([&spec.repo, &spec.rev, &spec.command]);
                (docker, &spec.rev, false)
            }
        };
        if let Some(checkout) = self.checkout {
            let git = || {
                let mut cmd = Command::new("git");
                cmd.arg("-C").arg(&checkout);
                cmd
            };
            ensure!(
                run_capture(git().args(["rev-parse", "HEAD"]))? == *rev,
                "private checkout does not match pin"
            );
            let source = dir.join("source");
            fs::create_dir(&source)?;
            run(
                Command::new("bash")
                    .args(["-euo", "pipefail", "-c", EXPORT_SCRIPT, "export", rev])
                    .current_dir(&checkout)
                    .env("SOURCE", source),
                SETUP_TIMEOUT_SECS,
            )
            .wrap_err("exporting private checkout")?;
        }
        // Only the disposable results directory crosses the container boundary.
        fs::set_permissions(&dir, Permissions::from_mode(0o777))?;
        if let Some(install) = install {
            let source = dir.join("source");
            fs::create_dir_all(&source)?;
            fs::set_permissions(&source, Permissions::from_mode(0o777))?;
            let status = run_logged(install, INSTALL_TIMEOUT_SECS)?;
            ensure!(
                status.success(),
                "installing dependencies failed with {status}"
            );
        }
        let status = run_logged(docker, 60 * 60).wrap_err("running protocol lane")?;
        if self.check == Check::Script && status.code() == Some(i32::from(PROTOCOL_FAILURE)) {
            return Ok(ExitCode::from(PROTOCOL_FAILURE));
        }
        ensure!(status.success(), "lane setup failed with {status}");
        let mut failed = false;
        if self.check == Check::Forge {
            let report = read_report(&dir.join("tests.json"))?;
            failed = report.has(Status::Failure);
            ensure!(
                failed || report.has(Status::Success),
                "no Forge tests passed"
            );
            fs::write("tests.json", serde_json::to_vec(&report)?)
                .wrap_err("saving test results")?;
        }
        if gas {
            match gas_table(&dir).wrap_err("invalid gas snapshot") {
                Ok(table) => fs::write("gas.txt", table).wrap_err("saving gas snapshot")?,
                // The snapshot can be empty if the gas tests fail too.
                Err(err) if failed => eprintln!("No gas comparison: {err:#}"),
                Err(err) => return Err(err),
            }
        }
        Ok(if failed {
            ExitCode::from(PROTOCOL_FAILURE)
        } else {
            ExitCode::SUCCESS
        })
    }
}

/// Compare the `tests.json` files of two Forge runs by test.
#[derive(Args)]
pub(crate) struct Compare {
    /// Results on the baseline hardfork.
    baseline: PathBuf,
    /// Results on the candidate hardfork.
    candidate: PathBuf,
    /// Baseline and candidate hardfork names for the report.
    #[arg(long, num_args = 2, required = true)]
    forks: Vec<String>,
}

impl Compare {
    /// Print a Markdown report. Return exit code 10 if a test fails only on the candidate.
    pub fn execute(self) -> Result<ExitCode> {
        let baseline = read_report(&self.baseline)?;
        let candidate = read_report(&self.candidate)?;
        let [from, to] = self.forks.as_slice() else {
            bail!("expected two hardforks");
        };
        ensure!(baseline.has(Status::Success), "no test passes on {from}");
        let (mut breaking, mut known) = (Vec::new(), Vec::new());
        for (suite, test, result) in candidate.tests() {
            if result.status != Status::Failure {
                continue;
            }
            // A suite that fails to deploy or set up reports only that failure.
            let before = [test, "constructor()", "setUp()"]
                .into_iter()
                .find_map(|test| baseline.get(suite, test));
            let rows = if before.is_some_and(|before| before.status == Status::Failure) {
                &mut known
            } else {
                &mut breaking
            };
            let reason = result.reason.as_deref().unwrap_or_default();
            rows.push(format!(
                "| {} | {} |",
                cell(&format!("{suite}.{test}")),
                cell(reason)
            ));
        }
        println!(
            "{} tests fail only on {to}, {} fail on both {from} and {to}.",
            breaking.len(),
            known.len()
        );
        for (title, rows) in [
            (format!("Fails only on {to}"), &breaking),
            (format!("Fails on both {from} and {to}"), &known),
        ] {
            if !rows.is_empty() {
                println!("\n| {title} | Reason |\n| --- | --- |");
                rows.iter()
                    .take(MAX_REPORT_ROWS)
                    .for_each(|row| println!("{row}"));
            }
        }
        Ok(if breaking.is_empty() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(PROTOCOL_FAILURE)
        })
    }
}

/// Keep untrusted text within one Markdown table cell.
fn cell(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !"|<>`[]".contains(*c))
        .take(200)
        .collect()
}

/// Write `name<TAB>gas` rows from `vm.snapshotGas` groups, or from `forge snapshot` totals
/// when the protocol records none. Fuzz tests are left out because their inputs vary the gas.
fn gas_table(dir: &Path) -> Result<String> {
    let mut rows = BTreeMap::new();
    let named = dir.join("snapshots");
    if named.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        let mut bytes = 0;
        for entry in fs::read_dir(named)? {
            let path = entry?.path();
            check_output(&path, MAX_SNAPSHOT_BYTES)?;
            let text = fs::read(&path)?;
            bytes += text.len() as u64;
            ensure!(bytes <= MAX_SNAPSHOT_BYTES, "gas snapshots too large");
            let group = path
                .file_stem()
                .ok_or_eyre("unnamed group")?
                .to_string_lossy();
            let values: BTreeMap<String, String> = serde_json::from_slice(&text)?;
            // vm.snapshotValue entries share these files and may not fit a gas value.
            for (name, gas) in values {
                if let Ok(gas) = gas.parse::<u64>() {
                    rows.insert(format!("{group}.{name}"), gas);
                }
            }
        }
    }
    if rows.is_empty() {
        let snapshot = dir.join("snapshot");
        check_output(&snapshot, MAX_SNAPSHOT_BYTES)?;
        for line in fs::read_to_string(snapshot)?.lines() {
            let (name, stats) = line.rsplit_once(" (").ok_or_eyre("invalid row")?;
            // Fuzz and invariant rows start with their number of runs instead.
            if let Some(gas) = stats.strip_prefix("gas: ") {
                rows.insert(name.to_owned(), gas.trim_end_matches(')').parse()?);
            }
        }
    }
    ensure!(!rows.is_empty(), "empty gas snapshot");
    Ok(rows
        .iter()
        .map(|(name, gas)| format!("{}\t{gas}\n", name.replace(['\t', '\n', '\r'], " ")))
        .collect())
}

/// Forge test results by suite, without logs and traces.
#[derive(Serialize, Deserialize)]
struct Report(BTreeMap<String, Suite>);

impl Report {
    fn tests(&self) -> impl Iterator<Item = (&str, &str, &Test)> {
        self.0.iter().flat_map(|(suite, results)| {
            let tests = results.test_results.iter();
            tests.map(move |(test, result)| (suite.as_str(), test.as_str(), result))
        })
    }

    fn get(&self, suite: &str, test: &str) -> Option<&Test> {
        self.0.get(suite)?.test_results.get(test)
    }

    fn has(&self, status: Status) -> bool {
        self.tests().any(|(_, _, result)| result.status == status)
    }
}

#[derive(Serialize, Deserialize)]
struct Suite {
    test_results: BTreeMap<String, Test>,
}

#[derive(Serialize, Deserialize)]
struct Test {
    status: Status,
    reason: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Status {
    Success,
    Failure,
    Skipped,
}

fn read_report(path: &Path) -> Result<Report> {
    check_output(path, MAX_REPORT_BYTES)?;
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn check_output(path: &Path, max_bytes: u64) -> Result<()> {
    let metadata = path
        .symlink_metadata()
        .wrap_err_with(|| format!("missing {}", path.display()))?;
    ensure!(
        metadata.is_file() && (1..=max_bytes).contains(&metadata.len()),
        "expected a regular file of 1–{max_bytes} bytes at {}",
        path.display()
    );
    Ok(())
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub(crate) enum Check {
    Forge,
    Script,
}

fn pull(image: &str) -> Result<()> {
    run(Command::new("docker").args(["pull", image]), 5 * 60).wrap_err("lane image unavailable")
}

fn verify_and_pull_bundle(bundle: &str, compat: bool) -> Result<String> {
    ensure_matches!(
        bundle,
        r"ghcr\.io/tempoxyz/tempo-integration@sha256:[0-9a-f]{64}",
        "bundle",
    );
    run(
        Command::new("cosign").args([
            "verify",
            "-a",
            &format!("compat={compat}"),
            "--certificate-identity",
            SIGNER,
            "--certificate-oidc-issuer",
            "https://token.actions.githubusercontent.com",
            bundle,
        ]),
        SETUP_TIMEOUT_SECS,
    )
    .wrap_err("bundle signature verification failed")?;
    pull(bundle)?;
    let labels = run_capture(Command::new("docker").args([
        "inspect",
        "-f",
        r#"{{index .Config.Labels "xyz.tempo.compat"}} {{index .Config.Labels "xyz.tempo.hardfork"}}"#,
        bundle,
    ]))?;
    let (mode, fork) = labels.split_once(' ').ok_or_eyre("missing bundle labels")?;
    ensure!(mode.parse::<bool>()? == compat, "bundle mode mismatch");
    ensure_matches!(fork, "T[0-9]+", "hardfork");
    Ok(fork.to_owned())
}

/// Run a container and prefix both output streams so untrusted output cannot issue GitHub
/// workflow commands.
fn run_logged(mut docker: Command, seconds: u64) -> Result<ExitStatus> {
    let (logs, writer) = io::pipe()?;
    let printer = std::thread::spawn(move || -> io::Result<()> {
        let mut reader = BufReader::new(logs);
        let mut line = Vec::new();
        let mut out = io::stdout().lock();
        loop {
            line.clear();
            let mut chunk = reader.by_ref().take(64 * 1024);
            if chunk.read_until(b'\n', &mut line)? == 0 {
                return Ok(());
            }
            line.retain(|&b| b != b'\r' && b != b'\n');
            let text = String::from_utf8_lossy(&line);
            if text.contains("##[") {
                writeln!(out, "| {}", text.replace("##[", "# #["))?;
            } else {
                writeln!(out, "| {text}")?;
            }
        }
    });
    let result = run_status(docker.stdout(writer.try_clone()?).stderr(writer), seconds);
    drop(docker); // Close both pipe writers before joining the reader.
    printer
        .join()
        .map_err(|_| eyre::eyre!("log reader failed"))??;
    result
}

fn run(cmd: &mut Command, seconds: u64) -> Result<()> {
    let status = run_status(cmd, seconds)?;
    ensure!(status.success(), "command failed with {status}");
    Ok(())
}

fn run_status(cmd: &mut Command, seconds: u64) -> Result<ExitStatus> {
    let mut child = cmd
        .spawn()
        .wrap_err_with(|| format!("starting {:?}", cmd.get_program()))?;
    let Some(status) = child.wait_timeout(Duration::from_secs(seconds))? else {
        child.kill()?;
        child.wait()?;
        bail!("command exceeded {seconds} seconds");
    };
    Ok(status)
}

fn run_capture(cmd: &mut Command) -> Result<String> {
    let mut file = tempfile::tempfile()?;
    run(cmd.stdout(file.try_clone()?), 30)?;
    file.rewind()?;
    Ok(io::read_to_string(file.take(1024))?.trim().to_owned())
}
