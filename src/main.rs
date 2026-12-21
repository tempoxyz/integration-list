mod lane;
mod manifest;

use clap::Parser;
use eyre::{OptionExt, Result, ensure};
use manifest::{Manifest, Tier};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

/// Validate Tempo integrations and run isolated compatibility checks.
#[derive(Parser)]
#[command(version)]
enum Cli {
    /// Check every protocol, including explorer-only registrations.
    Validate {
        #[arg(default_value = ".")]
        root: PathBuf,
    },
    /// Compare a proposed registry against this checkout and read changed paths from git diff -z.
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

fn main() -> Result<()> {
    match Cli::parse() {
        Cli::Validate { root } => println!("Validated {} protocols", registry(&root)?.len()),
        Cli::Review { proposed, author } => {
            let entries = registry(&proposed)?;
            let changed = io::read_to_string(io::stdin())?;
            review(
                &author,
                &fs::read_to_string("CODEOWNERS")?,
                &changed,
                &registry(Path::new("."))?,
                &entries,
            )?;
        }
        Cli::Plan => {
            let mut lanes = Vec::new();
            let mut gas = Vec::new();
            for (name, entry) in registry(Path::new("."))? {
                for (check, enabled) in [
                    ("forge", entry.forge.is_some()),
                    ("script", entry.script.is_some()),
                ] {
                    if enabled {
                        for lane in ["baseline", "candidate"] {
                            lanes.push(json!({"protocol": name, "check": check, "lane": lane}));
                        }
                    }
                }
                if entry.forge.is_some_and(|forge| forge.gas) {
                    gas.push(name);
                }
            }
            println!("lanes={}", serde_json::to_string(&lanes)?);
            println!("gas={}", serde_json::to_string(&gas)?);
        }
        Cli::Run(run) => run.execute()?,
    }
    Ok(())
}

fn registry(root: &Path) -> Result<BTreeMap<String, Manifest>> {
    let dir = root.join("protocols");
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "invalid protocols directory"
    );
    let mut entries = BTreeMap::new();
    let mut claims = BTreeSet::new();
    let mut checks = 0;
    for folder in fs::read_dir(dir)? {
        let folder = folder?;
        ensure!(folder.file_type()?.is_dir(), "invalid protocol directory");
        ensure!(entries.len() < 256, "too many protocols");
        let entry = Manifest::read(&folder.path().join("manifest.toml"))?;
        for (chain, labels) in entry.addresses.iter().flatten() {
            for address in labels.keys() {
                ensure!(
                    claims.insert((*chain, address.to_ascii_lowercase())),
                    "duplicate address on {chain:?}: {address}"
                );
            }
        }
        checks += usize::from(entry.has_checks());
        ensure!(checks <= 48, "too many test entries");
        entries.insert(entry.name.clone(), entry);
    }
    ensure!(!entries.is_empty(), "empty registry");
    Ok(entries)
}

fn review(
    author: &str,
    codeowners: &str,
    changed: &str,
    base: &BTreeMap<String, Manifest>,
    proposed: &BTreeMap<String, Manifest>,
) -> Result<()> {
    let owns = |pattern: &str| {
        codeowners
            .lines()
            .rev()
            .map(str::split_whitespace)
            .find_map(|mut row| {
                (row.next() == Some(pattern)).then(|| row.any(|owner| owner == author))
            })
            .unwrap_or(false)
    };
    if owns("*") {
        return Ok(());
    }
    let mut paths = changed.split_terminator('\0');
    let first = paths.next().ok_or_eyre("empty PR")?;
    let name = first
        .strip_prefix("protocols/")
        .and_then(|path| path.split_once('/'))
        .map(|(name, _)| name)
        .ok_or_eyre("outside PRs may update only one protocol")?;
    let prefix = format!("protocols/{name}/");
    ensure!(
        changed.split_terminator('\0').all(|path| matches!(
            path.strip_prefix(&prefix),
            Some("manifest.toml" | "README.md")
        )),
        "outside PRs may update only one protocol"
    );
    let entry = proposed.get(name).ok_or_eyre("missing proposed protocol")?;
    let old = base.get(name);
    ensure!(
        entry.tier == old.map_or(Tier::Advisory, |e| e.tier),
        "Tempo owns tier"
    );
    ensure!(
        old.is_none() || owns(&format!("/{prefix}")),
        "author does not own this entry"
    );
    Ok(())
}
