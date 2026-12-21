use crate::manifest::{Manifest, ensure_matches};
use clap::{Args, ValueEnum};
use eyre::{OptionExt, Result, WrapErr, bail, ensure};
use std::{
    collections::HashSet,
    fs::{self, Permissions},
    io::{self, BufRead, BufReader, Read, Seek, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    time::Duration,
};
use wait_timeout::ChildExt;

const SIGNER: &str =
    "https://github.com/tempoxyz/tempo/.github/workflows/integration-bundle.yml@refs/heads/main";
const LANE_SCRIPT: &str = include_str!("../harness/lane.sh");
const SETUP_TIMEOUT_SECS: u64 = 2 * 60;

/// Run one protocol check in a digest-pinned container.
#[derive(Args)]
pub(crate) struct Run {
    /// Path to protocols/NAME/manifest.toml.
    manifest: PathBuf,
    // Must have a matching section in the manifest.
    #[arg(long)]
    check: Check,
    /// Signed RPC bundle by digest for script checks.
    #[arg(long, conflicts_with = "hardfork")]
    bundle: Option<String>,
    /// Tempo hardfork with a reviewed upstream Forge release.
    #[arg(long)]
    hardfork: Option<String>,
    /// Export the pinned commit of a local repository for private CI.
    #[arg(long)]
    checkout: Option<PathBuf>,
}

impl Run {
    /// Verify before pulling the bundle or exporting source. Save requested snapshots to `gas.txt`.
    pub fn execute(self) -> Result<()> {
        let entry = Manifest::read_and_claim(&self.manifest, &mut HashSet::new())
            .wrap_err_with(|| self.manifest.display().to_string())?;
        let (kind, repo, rev, profile, gas, command) = match self.check {
            Check::Forge => {
                let spec = entry.forge.as_ref().ok_or_eyre("no forge check")?;
                let profile = spec.profile.as_deref().unwrap_or("default");
                ("forge", &spec.repo, &spec.rev, profile, spec.gas, "")
            }
            Check::Script => {
                let spec = entry.script.as_ref().ok_or_eyre("no script check")?;
                let command = spec.command.as_str();
                ("script", &spec.repo, &spec.rev, "default", false, command)
            }
        };
        let (image, fork) = match self.check {
            Check::Forge => {
                let fork = self.hardfork.ok_or_eyre("forge requires --hardfork")?;
                let image = forge_image(&fork)?;
                pull(image)?;
                (image, fork)
            }
            Check::Script => {
                let bundle = self
                    .bundle
                    .as_deref()
                    .ok_or_eyre("script requires --bundle")?;
                (bundle, verify_and_pull_bundle(bundle)?)
            }
        };
        println!("{} {kind} {fork} {image}", entry.name);

        let results = tempfile::tempdir()?;
        let dir = results.path().join("results");
        fs::create_dir(&dir)?;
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
            run(
                git()
                    .args(["archive", "--format=tar", "-o"])
                    .arg(dir.join("source.tar"))
                    .arg(rev),
                SETUP_TIMEOUT_SECS,
            )
            .wrap_err("exporting private checkout")?;
        }
        // Only the disposable results directory crosses the container boundary.
        fs::set_permissions(&dir, Permissions::from_mode(0o777))?;
        let (logs, writer) = io::pipe()?;
        // Prefix both streams so untrusted output cannot issue GitHub workflow commands.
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
        let gas_flag = if gas { "true" } else { "false" };
        let result = run(
            Command::new("docker")
                .args([
                    "run",
                    "--rm",
                    "--cap-drop=ALL",
                    "--security-opt=no-new-privileges",
                    "--pids-limit=1024",
                    "--memory=10g",
                    "-v",
                    &format!("{}:/results", dir.display()),
                ])
                .args([
                    "--workdir=/tmp",
                    "--entrypoint=bash",
                    image,
                    "-c",
                    LANE_SCRIPT,
                    "lane",
                ])
                .args([kind, &fork, repo, rev, profile, gas_flag, command])
                .stdout(writer.try_clone()?)
                .stderr(writer),
            60 * 60,
        );
        printer
            .join()
            .map_err(|_| eyre::eyre!("log reader failed"))??;
        result.wrap_err("protocol lane failed")?;
        if gas {
            let snapshot = dir.join("snapshot");
            let metadata = snapshot
                .symlink_metadata()
                .wrap_err("missing gas snapshot")?;
            ensure!(
                metadata.is_file() && (1..=8_000_000).contains(&metadata.len()),
                "invalid gas snapshot"
            );
            fs::copy(snapshot, "gas.txt").wrap_err("saving gas snapshot")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub(crate) enum Check {
    Forge,
    Script,
}

/// Return the reviewed upstream image for a Tempo hardfork, or fail if coverage is unavailable.
pub(crate) fn forge_image(fork: &str) -> Result<&'static str> {
    match fork {
        // v1.10.1, Tempo e10ed14
        "T14" => Ok(
            "ghcr.io/foundry-rs/foundry@sha256:477ed6a2574fcec250633915433201994a92dc7476697cda02adf684d9b42092",
        ),
        // v1.11.0, Tempo c600587
        "T15" => Ok(
            "ghcr.io/foundry-rs/foundry@sha256:73cea6c040a2389ba81024b192450226be495638e390d3aa1a943c69b4d94610",
        ),
        _ => bail!("Forge unavailable for {fork}"),
    }
}

fn pull(image: &str) -> Result<()> {
    run(Command::new("docker").args(["pull", image]), 5 * 60).wrap_err("lane image unavailable")
}

fn verify_and_pull_bundle(bundle: &str) -> Result<String> {
    ensure_matches!(
        bundle,
        r"ghcr\.io/tempoxyz/tempo-integration@sha256:[0-9a-f]{64}",
        "bundle",
    );
    run(
        Command::new("cosign").args([
            "verify",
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
    let fork = run_capture(Command::new("docker").args([
        "inspect",
        "-f",
        r#"{{index .Config.Labels "xyz.tempo.hardfork"}}"#,
        bundle,
    ]))?;
    ensure_matches!(&fork, "T[0-9]+", "hardfork");
    Ok(fork)
}

fn run(cmd: &mut Command, seconds: u64) -> Result<()> {
    let mut child = cmd
        .spawn()
        .wrap_err_with(|| format!("starting {:?}", cmd.get_program()))?;
    let Some(status) = child.wait_timeout(Duration::from_secs(seconds))? else {
        child.kill()?;
        child.wait()?;
        bail!("command exceeded {seconds} seconds");
    };
    ensure!(status.success(), "command failed with {status}");
    Ok(())
}

fn run_capture(cmd: &mut Command) -> Result<String> {
    let mut file = tempfile::tempfile()?;
    run(cmd.stdout(file.try_clone()?), 30)?;
    file.rewind()?;
    Ok(io::read_to_string(file.take(1024))?.trim().to_owned())
}
