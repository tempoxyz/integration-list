mod lane;
mod manifest;

use clap::Parser;
use eyre::{OptionExt, Result, WrapErr, ensure};
use manifest::Manifest;
use serde::Serialize;
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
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
    },
    /// Compare a proposed registry against this checkout using git diff -z on stdin.
    Review {
        proposed: PathBuf,
        #[arg(long)]
        author: String,
    },
    /// Emit the GitHub Actions matrix and gas snapshot list.
    Plan,
    /// Run one protocol against a signed Tempo bundle.
    Run(lane::Run),
}

#[derive(Serialize)]
struct Lane<'a> {
    check: &'static str,
    lane: &'static str,
    protocol: &'a str,
}

fn main() -> Result<()> {
    match Cli::parse() {
        Cli::Validate { root } => println!("Validated {} protocols", registry(&root)?.len()),
        Cli::Review { proposed, author } => {
            let proposed = registry(&proposed)?;
            let changed = io::read_to_string(io::stdin())?;
            let codeowners = fs::read_to_string("CODEOWNERS")?;
            let base = registry(Path::new("."))?;
            let owns = |pattern: &str| {
                codeowners
                    .lines()
                    .rev()
                    .map(str::split_whitespace)
                    .find_map(|mut row| (row.next() == Some(pattern)).then_some(row))
                    .is_some_and(|mut row| row.any(|owner| owner == author))
            };
            if owns("*") {
                return Ok(());
            }
            let mut paths = changed.split_terminator('\0').peekable();
            let name = paths
                .peek()
                .copied()
                .ok_or_eyre("empty PR")?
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
            let tier = |entries: &[Manifest]| {
                entries
                    .iter()
                    .find(|entry| entry.name == name)
                    .map(|entry| entry.tier)
            };
            let base_tier = tier(&base);
            let proposed_tier = tier(&proposed).ok_or_eyre("missing proposed protocol")?;
            ensure!(
                proposed_tier == base_tier.unwrap_or_default(),
                "Tempo owns tier"
            );
            ensure!(
                base_tier.is_none() || owns(&format!("/{prefix}")),
                "author does not own this entry"
            );
        }
        Cli::Plan => {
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
                if let Some(forge) = &entry.forge {
                    add("forge");
                    if forge.gas {
                        gas.push(protocol);
                    }
                }
                if entry.script.is_some() {
                    add("script");
                }
            }
            println!("lanes={}", serde_json::to_string(&lanes)?);
            println!("gas={}", serde_json::to_string(&gas)?);
        }
        Cli::Run(run) => run.execute()?,
    }
    Ok(())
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
