use crate::manifest::{Manifest, check};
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
const LANE: &str = include_str!("../harness/lane.sh");

#[derive(Args)]
pub(crate) struct Run {
    /// Path to protocols/NAME/manifest.toml.
    manifest: PathBuf,
    #[arg(long)]
    check: Check,
    /// Signed GHCR image pinned by digest.
    #[arg(long)]
    bundle: String,
    /// Export the pinned commit of a local repository for private CI.
    #[arg(long)]
    checkout: Option<PathBuf>,
}

impl Run {
    /// Verify the signed bundle before pulling it or exporting private source.
    pub fn execute(self) -> Result<()> {
        let entry = Manifest::read(&self.manifest, &mut HashSet::new())
            .wrap_err_with(|| self.manifest.display().to_string())?;
        let (kind, repo, rev, profile, gas, command) = match self.check {
            Check::Forge => {
                let spec = entry.forge.as_ref().ok_or_eyre("no forge check")?;
                let profile = spec.profile.as_deref().unwrap_or("default");
                ("forge", &spec.repo, &spec.rev, profile, spec.gas, "")
            }
            Check::Script => {
                let spec = entry.script.as_ref().ok_or_eyre("no script check")?;
                (
                    "script",
                    &spec.repo,
                    &spec.rev,
                    "default",
                    false,
                    spec.command.as_str(),
                )
            }
        };
        let bundle = &self.bundle;
        check!(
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
            120,
        )
        .wrap_err("bundle signature verification failed")?;
        run(Command::new("docker").args(["pull", bundle]), 300).wrap_err("bundle pull failed")?;
        let fork = output(Command::new("docker").args([
            "inspect",
            "-f",
            r#"{{index .Config.Labels "xyz.tempo.hardfork"}}"#,
            bundle,
        ]))?;
        check!(&fork, "T[0-9]+", "hardfork");
        println!("{} {kind} {fork} {bundle}", entry.name);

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
                output(git().args(["rev-parse", "HEAD"]))? == *rev,
                "private checkout does not match pin"
            );
            run(
                git()
                    .args(["archive", "--format=tar", "-o"])
                    .arg(dir.join("source.tar"))
                    .arg(rev),
                120,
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
                if reader.by_ref().take(65536).read_until(b'\n', &mut line)? == 0 {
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
                .args([bundle, "bash", "-c", LANE, "lane"])
                .args([
                    kind,
                    &fork,
                    repo,
                    rev,
                    profile,
                    if gas { "true" } else { "false" },
                    command,
                ])
                .stdout(writer.try_clone()?)
                .stderr(writer),
            3600,
        );
        printer
            .join()
            .map_err(|_| eyre::eyre!("log reader failed"))??;
        result.wrap_err("protocol lane failed")?;
        if gas {
            let snapshot = dir.join("snapshot");
            let meta = snapshot
                .symlink_metadata()
                .wrap_err("missing gas snapshot")?;
            ensure!(
                meta.is_file() && (1..=8_000_000).contains(&meta.len()),
                "invalid gas snapshot"
            );
            fs::copy(snapshot, "gas.txt").wrap_err("saving gas snapshot")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Check {
    Forge,
    Script,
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

fn output(cmd: &mut Command) -> Result<String> {
    let mut file = tempfile::tempfile()?;
    run(cmd.stdout(file.try_clone()?), 30)?;
    file.rewind()?;
    Ok(io::read_to_string(file.take(1024))?.trim().to_owned())
}
