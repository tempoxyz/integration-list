mod checks;
mod lane;
mod manifest;

use checks::Author;
use clap::Parser;
use eyre::{OptionExt, Result, WrapErr, ensure};
use lane::Check;
use manifest::Manifest;
use serde::Serialize;
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

const MAX_PROTOCOLS: usize = 256;
const MAX_TEST_ENTRIES: usize = 48;

/// Validate Tempo integrations and run isolated compatibility checks.
#[derive(Parser)]
#[command(version)]
enum Cli {
    /// Check every protocol, including explorer-only registrations.
    Validate {
        #[arg(default_value = ".")]
        root: PathBuf,
        /// Print identity, website and source checks using read-only network requests,
        /// optionally only for the comma-separated protocols.
        #[arg(long, num_args = 0..=1, require_equals = true, value_delimiter = ',')]
        online: Option<Vec<String>>,
    },
    /// Check a non-member PR against this checkout using git diff --name-only -z on stdin.
    Review {
        proposed: PathBuf,
        #[arg(long)]
        author: String,
        /// Also print the author's identity, website and source checks.
        #[arg(long)]
        online: bool,
    },
    /// Write registry.json with the explorer listing of every protocol.
    Publish {
        #[arg(long, default_value = "dist")]
        out: PathBuf,
    },
    /// Emit the GitHub Actions matrix and gas snapshot list.
    Plan {
        #[arg(long)]
        check: Option<Check>,
        /// Fail planning if either requested advisory fork has no Forge pin.
        #[arg(long, num_args = 2, action = clap::ArgAction::Set, requires = "check")]
        forks: Vec<String>,
    },
    /// Run an advisory Forge suite or a script against a signed RPC bundle.
    Run(lane::Run),
}

#[derive(Serialize)]
struct Lane<'a> {
    check: &'static str,
    lane: &'static str,
    protocol: &'a str,
}

fn main() -> Result<ExitCode> {
    match Cli::parse() {
        Cli::Validate { root, online } => {
            let entries = registry(&root)?;
            if let Some(names) = online {
                let selected = entries
                    .iter()
                    .filter(|entry| names.is_empty() || names.contains(&entry.name));
                checks::summarize(selected, Author::Tempo)?;
            }
            println!("Validated {} protocols", entries.len());
        }
        Cli::Publish { out } => checks::publish(&registry(Path::new("."))?, &out)?,
        Cli::Review {
            proposed,
            author,
            online,
        } => {
            let proposed = registry(&proposed)?;
            let changed = io::read_to_string(io::stdin())?;
            let base = registry(Path::new("."))?;
            let mut paths = changed.split_terminator('\0').peekable();
            let first = *paths.peek().ok_or_eyre("empty PR")?;
            let name = first
                .split('/')
                .nth(1)
                .ok_or_eyre("outside PRs may update only one protocol")?;
            let prefix = format!("protocols/{name}/");
            ensure!(
                paths.all(|path| matches!(
                    path.strip_prefix(&prefix),
                    Some("manifest.toml" | "README.md")
                )),
                "outside PRs may update only one protocol"
            );
            let proposed = proposed
                .iter()
                .find(|entry| entry.name == name)
                .ok_or_eyre("missing proposed protocol")?;
            let current = base.iter().find(|entry| entry.name == name);
            ensure!(
                proposed.tier == current.map(|entry| entry.tier).unwrap_or_default(),
                "Tempo owns tier"
            );
            ensure!(
                proposed.codeowners().next().is_some(),
                "only Tempo can leave a project without owners"
            );
            ensure!(
                current.is_none_or(|entry| entry
                    .codeowners()
                    .any(|owner| owner.eq_ignore_ascii_case(&author))),
                "author does not own this entry"
            );
            if online {
                let login = author.trim_start_matches('@');
                checks::summarize([proposed], Author::Login(login))?;
            }
        }
        Cli::Plan { check, forks } => {
            if let [baseline, candidate] = forks.as_slice() {
                ensure!(
                    check == Some(Check::Forge),
                    "--forks requires --check forge"
                );
                ensure!(
                    baseline != candidate,
                    "Forge comparison requires distinct hardforks"
                );
                lane::forge_image(&[baseline, candidate])?;
            }
            let mut entries = registry(Path::new("."))?;
            entries.sort_unstable_by(|a, b| a.name.cmp(&b.name));
            let mut lanes = Vec::new();
            let mut gas = Vec::new();
            for entry in &entries {
                let protocol = entry.name.as_str();
                let mut add = |check| {
                    lanes.extend(["baseline", "candidate"].map(|lane| Lane {
                        check,
                        lane,
                        protocol,
                    }));
                };
                if let Some(forge) = entry
                    .forge
                    .as_ref()
                    .filter(|_| check != Some(Check::Script))
                {
                    add("forge");
                    if forge.gas {
                        gas.push(protocol);
                    }
                }
                if check != Some(Check::Forge) && entry.script.is_some() {
                    add("script");
                }
            }
            println!("lanes={}", serde_json::to_string(&lanes)?);
            println!("gas={}", serde_json::to_string(&gas)?);
        }
        Cli::Run(run) => return run.execute(),
    }
    Ok(ExitCode::SUCCESS)
}

fn registry(root: &Path) -> Result<Vec<Manifest>> {
    let dir = root.join("protocols");
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "invalid protocols directory"
    );
    let mut entries = Vec::new();
    let mut claims = HashSet::new();
    let mut test_entries = 0;
    for folder in fs::read_dir(dir)? {
        let folder = folder?;
        ensure!(folder.file_type()?.is_dir(), "invalid protocol directory");
        ensure!(entries.len() < MAX_PROTOCOLS, "too many protocols");
        let path = folder.path().join("manifest.toml");
        let entry = Manifest::read_and_claim(&path, &mut claims)
            .wrap_err_with(|| path.display().to_string())?;
        test_entries += usize::from(entry.has_checks());
        ensure!(test_entries <= MAX_TEST_ENTRIES, "too many test entries");
        entries.push(entry);
    }
    ensure!(!entries.is_empty(), "empty registry");
    Ok(entries)
}
