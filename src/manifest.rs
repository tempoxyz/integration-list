use eyre::{OptionExt, Result, WrapErr, ensure};
use regex_lite::Regex;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const SHA: &str = "[0-9a-f]{40}";
const REPO: &str =
    r"https://github\.com/[a-zA-Z0-9][a-zA-Z0-9-]{0,38}/[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,99}";

/// A single protocol's explorer registration and opt-in checks.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    /// Protocol slug matching the containing directory.
    pub name: String,
    /// Only Tempo can promote a protocol to blocking.
    #[serde(default)]
    pub tier: Tier,
    owners: Vec<String>,
    contact: Option<String>,
    /// Explorer labels by network, independent of replay.
    pub addresses: Option<BTreeMap<Chain, BTreeMap<String, String>>>,
    shadow: Option<Shadow>,
    /// Optional public Foundry check.
    pub forge: Option<Forge>,
    /// Optional command to run inside the bundle.
    pub script: Option<Script>,
}

impl Manifest {
    /// Read a regular manifest file and verify its name against its directory.
    pub fn read(path: &Path) -> Result<Self> {
        let metadata = path
            .symlink_metadata()
            .wrap_err_with(|| path.display().to_string())?;
        ensure!(
            metadata.is_file() && metadata.len() <= 16384,
            "invalid manifest file"
        );
        let text = fs::read_to_string(path)?;
        let entry: Self = toml::from_str(&text).wrap_err_with(|| path.display().to_string())?;
        ensure!(
            path.parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == entry.name.as_str()),
            "name must match directory"
        );
        entry
            .validate()
            .wrap_err_with(|| path.display().to_string())?;
        Ok(entry)
    }

    /// Whether this entry counts toward the compatibility job limit.
    pub fn has_checks(&self) -> bool {
        self.forge.is_some()
            || self.script.is_some()
            || matches!(
                self.shadow,
                Some(Shadow::Explicit { .. } | Shadow::Registered { enabled: true, .. })
            )
    }

    fn validate(&self) -> Result<()> {
        check(&self.name, "[a-z][a-z0-9-]{0,38}", "name")?;
        ensure!((1..=8).contains(&self.owners.len()), "invalid owners");
        for owner in &self.owners {
            check(owner, "@[a-zA-Z0-9-]{1,39}(/[a-zA-Z0-9_-]{1,64})?", "owner")?;
        }
        if let Some(contact) = &self.contact {
            check(contact, "slack:#[a-z0-9_-]{1,80}", "contact")?;
        }
        ensure!(
            self.addresses.as_ref().is_none_or(|a| !a.is_empty()),
            "empty networks"
        );
        if !self.has_checks() {
            ensure!(self.addresses.is_some(), "no addresses or checks");
            ensure!(self.tier == Tier::Advisory, "blocking requires checks");
        }
        for labels in self.addresses.iter().flat_map(BTreeMap::values) {
            ensure!(!labels.is_empty(), "empty address list");
            unique_addresses(labels.keys())?;
            for label in labels.values() {
                check(label, "[A-Za-z0-9][A-Za-z0-9 ._()&/+'-]{0,63}", "label")?;
                ensure!(label.trim() == label, "invalid label");
            }
        }
        if let Some(shadow) = &self.shadow {
            match shadow {
                Shadow::Registered {
                    enabled: false,
                    chain,
                } => ensure!(chain.is_none(), "disabled shadow has a chain"),
                Shadow::Registered {
                    enabled: true,
                    chain,
                } => {
                    let networks = self
                        .addresses
                        .as_ref()
                        .ok_or_eyre("select a registered shadow chain")?;
                    let labels = match chain {
                        Some(chain) => networks.get(chain),
                        None if networks.len() == 1 => networks.values().next(),
                        None => None,
                    };
                    let labels = labels.ok_or_eyre("select a registered shadow chain")?;
                    ensure!(labels.len() <= 64, "invalid contracts");
                }
                Shadow::Explicit { chain, contracts } => {
                    ensure!(
                        (1..=64).contains(&contracts.len()),
                        "invalid contracts for {chain:?}"
                    );
                    unique_addresses(contracts)?;
                }
            }
        }
        if let Some(forge) = &self.forge {
            check_source(&forge.repo, &forge.rev)?;
            if let Some(profile) = &forge.profile {
                check(profile, "[A-Za-z0-9_-]{1,64}", "profile")?;
            }
        }
        if let Some(script) = &self.script {
            check_source(&script.repo, &script.rev)?;
            check(&script.command, "[ -~]{1,1024}", "command")?;
            ensure!(!script.command.trim().is_empty(), "empty command");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Tier {
    #[default]
    Advisory,
    Blocking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Chain {
    Mainnet,
    Moderato,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Shadow {
    Registered {
        enabled: bool,
        chain: Option<Chain>,
    },
    Explicit {
        chain: Chain,
        contracts: Vec<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Forge {
    /// Public GitHub repository fetched in the isolated container.
    pub repo: String,
    /// Full commit SHA shared with the optional private checkout.
    pub rev: String,
    /// Foundry profile, defaulting to `default`.
    pub profile: Option<String>,
    /// Capture a gas snapshot after tests pass.
    #[serde(default)]
    pub gas: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Script {
    /// Public GitHub repository fetched in the isolated container.
    pub repo: String,
    /// Full commit SHA shared with the optional private checkout.
    pub rev: String,
    /// Shell command executed only inside the container.
    pub command: String,
}

fn check_source(repo: &str, rev: &str) -> Result<()> {
    check(repo, REPO, "repo")?;
    check(rev, SHA, "rev")
}

fn unique_addresses<'a>(addresses: impl IntoIterator<Item = &'a String>) -> Result<()> {
    let mut seen = BTreeSet::new();
    for address in addresses {
        check(address, "0x[0-9a-fA-F]{40}", "address")?;
        ensure!(
            seen.insert(address.to_ascii_lowercase()),
            "duplicate address"
        );
    }
    Ok(())
}

/// Require a full match, including for values passed to external commands.
pub(crate) fn check(value: &str, pattern: &str, field: &str) -> Result<()> {
    ensure!(
        Regex::new(&format!("^{pattern}$"))?.is_match(value),
        "invalid {field}"
    );
    Ok(())
}
