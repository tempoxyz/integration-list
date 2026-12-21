use eyre::{OptionExt, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

// Each constant pattern is compiled once, even across a full registry review.
macro_rules! check {
    ($value:expr, $pattern:literal, $field:literal $(,)?) => {{
        static PATTERN: std::sync::LazyLock<regex_lite::Regex> = std::sync::LazyLock::new(|| {
            regex_lite::Regex::new(concat!("^", $pattern, "$")).expect("valid field pattern")
        });
        eyre::ensure!(PATTERN.is_match($value), concat!("invalid ", $field));
    }};
}
pub(crate) use check;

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
    addresses: Option<BTreeMap<Chain, BTreeMap<String, String>>>,
    shadow: Option<Shadow>,
    /// Optional public Foundry check.
    pub forge: Option<Forge>,
    /// Optional command to run inside the bundle.
    pub script: Option<Script>,
}

impl Manifest {
    /// Validate a manifest and move its explorer claims into the registry-wide set.
    pub fn read(path: &Path, claims: &mut HashSet<(Chain, [u8; 42])>) -> Result<Self> {
        let metadata = path.symlink_metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() <= 16384,
            "invalid manifest file"
        );
        let mut entry: Self = toml::from_str(&fs::read_to_string(path)?)?;
        ensure!(
            path.parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == entry.name.as_str()),
            "name must match directory"
        );
        check!(&entry.name, "[a-z][a-z0-9-]{0,38}", "name");
        ensure!((1..=8).contains(&entry.owners.len()), "invalid owners");
        for owner in &entry.owners {
            check!(owner, "@[a-zA-Z0-9-]{1,39}(/[a-zA-Z0-9_-]{1,64})?", "owner");
        }
        if let Some(contact) = &entry.contact {
            check!(contact, "slack:#[a-z0-9_-]{1,80}", "contact");
        }
        ensure!(
            entry.addresses.as_ref().is_none_or(|nets| !nets.is_empty()),
            "empty networks"
        );
        if !entry.has_checks() {
            ensure!(entry.addresses.is_some(), "no addresses or checks");
            ensure!(entry.tier == Tier::Advisory, "blocking requires checks");
        }
        let networks = entry.addresses.take().unwrap_or_default();
        match &entry.shadow {
            None => {}
            Some(Shadow::Registered { enabled, chain }) => {
                if *enabled {
                    let labels = match chain {
                        Some(chain) => networks.get(chain),
                        None if networks.len() == 1 => networks.values().next(),
                        None => None,
                    }
                    .ok_or_eyre("select a registered shadow chain")?;
                    ensure!(labels.len() <= 64, "invalid contracts");
                } else {
                    ensure!(chain.is_none(), "disabled shadow has a chain");
                }
            }
            Some(Shadow::Explicit { chain, contracts }) => {
                ensure!(
                    (1..=64).contains(&contracts.len()),
                    "invalid contracts for {chain:?}"
                );
                let mut seen = HashSet::with_capacity(contracts.len());
                for address in contracts {
                    ensure!(seen.insert(address_key(address)?), "duplicate address");
                }
            }
        }
        for (chain, labels) in networks {
            ensure!(!labels.is_empty(), "empty address list");
            for (address, label) in labels {
                ensure!(
                    claims.insert((chain, address_key(&address)?)),
                    "duplicate address on {chain:?}: {address}"
                );
                check!(&label, "[A-Za-z0-9][A-Za-z0-9 ._()&/+'-]{0,63}", "label");
                ensure!(label.trim() == label, "invalid label");
            }
        }
        if let Some(forge) = &entry.forge {
            check_source(&forge.repo, &forge.rev)?;
            if let Some(profile) = &forge.profile {
                check!(profile, "[A-Za-z0-9_-]{1,64}", "profile");
            }
        }
        if let Some(script) = &entry.script {
            check_source(&script.repo, &script.rev)?;
            check!(&script.command, "[ -~]{1,1024}", "command");
            ensure!(!script.command.trim().is_empty(), "empty command");
        }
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
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Tier {
    #[default]
    Advisory,
    Blocking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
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
    check!(
        repo,
        r"https://github\.com/[a-zA-Z0-9][a-zA-Z0-9-]{0,38}/[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,99}",
        "repo",
    );
    check!(rev, "[0-9a-f]{40}", "rev");
    Ok(())
}

fn address_key(value: &str) -> Result<[u8; 42]> {
    let mut key: [u8; 42] = value
        .as_bytes()
        .try_into()
        .map_err(|_| eyre::eyre!("invalid address"))?;
    ensure!(
        key.starts_with(b"0x") && key[2..].iter().all(u8::is_ascii_hexdigit),
        "invalid address"
    );
    key.make_ascii_lowercase();
    Ok(key)
}
