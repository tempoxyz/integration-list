use eyre::{OptionExt, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

const MAX_MANIFEST_BYTES: u64 = 16 * 1024;
const MAX_OWNERS: usize = 8;
const MAX_GITHUB: usize = 4;
const MAX_SHADOW_CONTRACTS: usize = 64;

/// Whether the whole value matches, including for fields passed to external commands.
macro_rules! full_match {
    ($value:expr, $pattern:literal) => {{
        static PATTERN: std::sync::LazyLock<regex_lite::Regex> = std::sync::LazyLock::new(|| {
            regex_lite::Regex::new(concat!("^", $pattern, "$")).expect("valid field pattern")
        });
        PATTERN.is_match($value)
    }};
}
pub(crate) use full_match;

/// Require a full match.
macro_rules! ensure_matches {
    ($value:expr, $pattern:literal, $field:literal $(,)?) => {
        eyre::ensure!(
            $crate::manifest::full_match!($value, $pattern),
            concat!("invalid ", $field)
        )
    };
}
pub(crate) use ensure_matches;

/// A single protocol's explorer registration and opt-in checks.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    /// Protocol slug matching the containing directory.
    pub name: String,
    /// Only Tempo can promote a protocol to blocking.
    #[serde(default)]
    pub tier: Tier,
    /// Individual GitHub logins can update this protocol. Teams receive alerts only.
    owners: Vec<String>,
    /// Opt in to the protocol's preconfigured Slack route.
    contact: Option<String>,
    /// Project title for the explorer, defaulting to the name.
    pub display_name: Option<String>,
    pub category: Option<Category>,
    /// GitHub organizations or users that own the project.
    #[serde(default)]
    pub github: Vec<String>,
    /// Source repository for every address unless overridden in `sources`.
    pub source: Option<Source>,
    /// Per-address source overrides by network.
    #[serde(default)]
    sources: BTreeMap<Chain, BTreeMap<String, Source>>,
    /// Explorer labels by network, independent of replay.
    pub addresses: Option<BTreeMap<Chain, BTreeMap<String, String>>>,
    /// Replay registered addresses or an explicit contract list on one chain.
    shadow: Option<Shadow>,
    /// Optional public Foundry check.
    pub forge: Option<Forge>,
    /// Optional command to run inside the bundle.
    pub script: Option<Script>,
}

impl Manifest {
    /// Validate and reserve addresses per chain. Errors can leave partial claims.
    pub fn read_and_claim(path: &Path, claims: &mut HashSet<(Chain, AddressKey)>) -> Result<Self> {
        let metadata = path.symlink_metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() <= MAX_MANIFEST_BYTES,
            "invalid manifest file"
        );
        let entry: Self = toml::from_str(&fs::read_to_string(path)?)?;
        let directory = path.parent().and_then(Path::file_name);
        ensure!(
            directory == Some(entry.name.as_ref()),
            "name must match directory"
        );
        ensure_matches!(&entry.name, "[a-z][a-z0-9-]{0,38}", "name");
        ensure!(entry.owners.len() <= MAX_OWNERS, "invalid owners");
        for owner in &entry.owners {
            ensure_matches!(owner, "@[a-zA-Z0-9-]{1,39}(/[a-zA-Z0-9_-]{1,64})?", "owner");
        }
        ensure!(
            (entry.owners.is_empty() && entry.tier == Tier::Advisory)
                || entry.codeowners().next().is_some(),
            "owners must include an individual GitHub user"
        );
        if let Some(contact) = &entry.contact {
            ensure_matches!(contact, "slack:#[a-z0-9_-]{1,80}", "contact");
        }
        ensure!(
            entry.addresses.as_ref().is_none_or(|nets| !nets.is_empty()),
            "empty networks"
        );
        ensure!(
            entry.addresses.is_some() || entry.has_checks(),
            "no addresses or checks"
        );
        ensure!(
            entry.tier != Tier::Blocking || entry.has_release_checks(),
            "blocking requires script or shadow"
        );
        if let Some(name) = &entry.display_name {
            check_label(name).map_err(|_| eyre::eyre!("invalid display_name"))?;
        }
        ensure!(entry.github.len() <= MAX_GITHUB, "invalid github");
        for login in &entry.github {
            ensure_matches!(login, "[a-z0-9][a-z0-9-]{0,38}", "github");
        }
        let empty = BTreeMap::new();
        let networks = entry.addresses.as_ref().unwrap_or(&empty);
        match &entry.shadow {
            None => {}
            Some(Shadow::Registered { enabled, chain }) if !enabled => {
                ensure!(chain.is_none(), "disabled shadow has a chain");
            }
            Some(Shadow::Registered { chain, .. }) => {
                let labels = match chain {
                    Some(chain) => networks.get(chain),
                    None if networks.len() == 1 => networks.values().next(),
                    None => networks.get(&Chain::default()),
                }
                .ok_or_eyre("select a registered shadow chain")?;
                ensure!(labels.len() <= MAX_SHADOW_CONTRACTS, "invalid contracts");
            }
            Some(Shadow::Explicit { chain, contracts }) => {
                ensure!(
                    (1..=MAX_SHADOW_CONTRACTS).contains(&contracts.len()),
                    "invalid contracts for {chain:?}"
                );
                let mut seen = HashSet::with_capacity(contracts.len());
                for address in contracts {
                    ensure!(seen.insert(address_key(address)?), "duplicate address");
                }
            }
        }
        for (&chain, labels) in networks {
            ensure!(!labels.is_empty(), "empty address list");
            for (address, label) in labels {
                ensure!(
                    claims.insert((chain, address_key(address)?)),
                    "duplicate address on {chain:?}: {address}"
                );
                check_label(label)?;
            }
        }
        for (chain, overrides) in &entry.sources {
            let mut seen = HashSet::with_capacity(overrides.len());
            for address in overrides.keys() {
                ensure!(seen.insert(address_key(address)?), "duplicate address");
                ensure!(
                    networks.get(chain).is_some_and(|labels| labels
                        .keys()
                        .any(|a| a.eq_ignore_ascii_case(address))),
                    "source for unlisted address on {chain:?}: {address}"
                );
            }
        }
        let claimed = entry.source.iter();
        for source in claimed.chain(entry.sources.values().flat_map(BTreeMap::values)) {
            check_source(&source.repo, &source.rev)?;
            let owner = source.repo.split('/').nth(3).unwrap_or_default();
            ensure!(
                entry
                    .github
                    .iter()
                    .any(|login| login.eq_ignore_ascii_case(owner)),
                "source repo must belong to a github account"
            );
        }
        if let Some(forge) = &entry.forge {
            check_source(&forge.repo, &forge.rev)?;
            if let Some(profile) = &forge.profile {
                ensure_matches!(profile, "[A-Za-z0-9_-]{1,64}", "profile");
            }
            for library in &forge.libraries {
                ensure_matches!(
                    library,
                    r"[a-zA-Z0-9_@./-]+\.sol:[a-zA-Z_$][a-zA-Z0-9_$]*:0x[0-9a-fA-F]{40}",
                    "library",
                );
            }
        }
        if let Some(script) = &entry.script {
            check_source(&script.repo, &script.rev)?;
            ensure_matches!(&script.command, "[ -~]{1,1024}", "command");
            ensure!(!script.command.trim().is_empty(), "empty command");
        }
        Ok(entry)
    }

    /// Individual GitHub logins trusted to update this protocol.
    pub fn codeowners(&self) -> impl Iterator<Item = &str> {
        self.owners
            .iter()
            .map(String::as_str)
            .filter(|owner| !owner.contains('/'))
    }

    /// Source claim for one registered address.
    pub fn source_for(&self, chain: Chain, address: &str) -> Option<&Source> {
        self.sources
            .get(&chain)
            .and_then(|overrides| {
                overrides
                    .iter()
                    .find_map(|(a, source)| a.eq_ignore_ascii_case(address).then_some(source))
            })
            .or(self.source.as_ref())
    }

    /// Every GitHub repository URL the manifest links.
    pub fn repos(&self) -> impl Iterator<Item = &str> {
        let sources = self.source.iter();
        sources
            .chain(self.sources.values().flat_map(BTreeMap::values))
            .map(|source| source.repo.as_str())
            .chain(self.forge.iter().map(|forge| forge.repo.as_str()))
            .chain(self.script.iter().map(|script| script.repo.as_str()))
    }

    /// Whether this protocol counts toward the limit on entries with checks.
    pub fn has_checks(&self) -> bool {
        self.forge.is_some() || self.has_release_checks()
    }

    fn has_release_checks(&self) -> bool {
        self.script.is_some()
            || matches!(
                self.shadow,
                Some(Shadow::Explicit { .. } | Shadow::Registered { enabled: true, .. })
            )
    }
}

type AddressKey = [u8; 42];

/// Release policy requested by the registry. Blocking also requires approval and qualification.
#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Tier {
    #[default]
    Advisory,
    Blocking,
}

/// Network shared by explorer labels and shadow replay.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize,
)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Chain {
    #[default]
    Mainnet,
    Moderato,
}

/// Explorer category.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Category {
    Lending,
    Dex,
    Bridge,
    Payments,
    Stablecoin,
    Oracle,
    Infrastructure,
    #[default]
    Other,
}

/// Public repository and commit that a deployed contract was built from.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub repo: String,
    pub rev: String,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Shadow {
    Registered {
        enabled: bool,
        chain: Option<Chain>,
    },
    Explicit {
        #[serde(default)]
        chain: Chain,
        contracts: Vec<String>,
    },
}

/// Run advisory tests with the pinned Forge release.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Forge {
    /// GitHub repository fetched unless a local checkout is supplied.
    pub repo: String,
    /// Full commit SHA shared with the optional private checkout.
    pub rev: String,
    /// Foundry profile, defaulting to `default`.
    pub profile: Option<String>,
    /// Pre-linked Solidity libraries as path:contract:address.
    #[serde(default)]
    pub libraries: Vec<String>,
    /// Run the suite with gas snapshots.
    #[serde(default)]
    pub gas: bool,
}

/// Run a deployment command against a fresh local node in each lane.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Script {
    /// GitHub repository fetched unless a local checkout is supplied.
    pub repo: String,
    /// Full commit SHA shared with the optional private checkout.
    pub rev: String,
    /// Shell command executed only inside the container.
    pub command: String,
}

fn check_label(label: &str) -> Result<()> {
    ensure_matches!(label, "[A-Za-z0-9][A-Za-z0-9 ._()&/+'-]{0,63}", "label");
    ensure!(label.trim() == label, "invalid label");
    Ok(())
}

fn check_source(repo: &str, rev: &str) -> Result<()> {
    ensure_matches!(
        repo,
        r"https://github\.com/[a-zA-Z0-9][a-zA-Z0-9-]{0,38}/[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,99}",
        "repo",
    );
    ensure_matches!(rev, "[0-9a-f]{40}", "rev");
    Ok(())
}

fn address_key(value: &str) -> Result<AddressKey> {
    let mut key: AddressKey = value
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
