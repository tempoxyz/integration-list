//! Explorer listing checks. Requests are read-only and any failure leaves a listing unverified.

use crate::manifest::{Chain, Manifest, Source, ensure_matches, full_match};
use eyre::{Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    env, fs,
    io::Write,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const GITHUB_API: &str = "https://api.github.com";
const CONTRACTS: &str = "https://contracts.tempo.xyz/v2/contract";
const IMPLEMENTATION_SLOT: &str =
    "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";

#[derive(Serialize)]
struct Project<'a> {
    display_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    website: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    github: Option<&'a str>,
    networks: BTreeMap<Chain, BTreeMap<String, Address<'a>>>,
}

#[derive(Serialize)]
struct Address<'a> {
    label: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<SourceMatch<'a>>,
}

#[derive(Serialize)]
struct SourceMatch<'a> {
    repo: &'a str,
    rev: &'a str,
    path: String,
}

struct Checks {
    /// Header file so the token never appears in process arguments.
    auth: Option<NamedTempFile>,
    /// Set when a request fails without a definite answer.
    failed: Cell<bool>,
    deadline: Option<Instant>,
}

impl Checks {
    fn new(budget: Option<Duration>) -> Result<Self> {
        let token = env::var("GH_TOKEN").or_else(|_| env::var("GITHUB_TOKEN"));
        let auth = match token {
            Ok(token) if !token.is_empty() => {
                let mut file = NamedTempFile::new()?;
                writeln!(file, "Authorization: Bearer {token}")?;
                Some(file)
            }
            _ => None,
        };
        Ok(Self {
            auth,
            failed: Cell::new(false),
            deadline: budget.map(|budget| Instant::now() + budget),
        })
    }

    fn project<'a>(&self, entry: &'a Manifest) -> Project<'a> {
        let source = entry.source.as_ref();
        let tree = source
            .filter(|s| self.on_default_branch(s))
            .and_then(|s| self.tree(s));
        let mut networks = BTreeMap::new();
        for (&chain, labels) in entry.addresses.iter().flatten() {
            let mut addresses = BTreeMap::new();
            for (address, label) in labels {
                let address = address.to_ascii_lowercase();
                let source = source.zip(tree.as_ref()).and_then(|(source, tree)| {
                    Some(SourceMatch {
                        repo: &source.repo,
                        rev: &source.rev,
                        path: self.matched_path(chain, &address, tree)?,
                    })
                });
                addresses.insert(address, Address { label, source });
            }
            networks.insert(chain, addresses);
        }
        Project {
            display_name: entry.display_name.as_deref().unwrap_or(&entry.name),
            website: entry.github.as_deref().and_then(|org| self.website(org)),
            github: entry.github.as_deref(),
            networks,
        }
    }

    /// Whether the author merged a PR in the account's repositories within a year or is a
    /// public member of it.
    fn vouches(&self, org: &str, login: &str) -> bool {
        let member = format!("{GITHUB_API}/orgs/{org}/public_members/{login}");
        full_match!(login, "[A-Za-z0-9-]{1,39}")
            && (self
                .fetch(&member, None)
                .is_some_and(|(code, _)| code == 204)
                || self.merged_by(org, login) == Some(true))
    }

    /// Whether the author merged a PR in the account's repositories within a year.
    fn merged_by(&self, org: &str, login: &str) -> Option<bool> {
        // Mergers usually also comment on or author the PRs they merge. The rate limit
        // resets within the hour, so it dates the response.
        let query = format!(
            r#"{{rateLimit{{resetAt}} search(type:ISSUE,first:100,query:"user:{org} is:pr is:merged sort:updated-desc involves:{login}"){{nodes{{...on PullRequest{{mergedAt mergedBy{{login}}}}}}}}}}"#
        );
        let body = json!({ "query": query }).to_string();
        let response = self.json(&format!("{GITHUB_API}/graphql"), Some(&body));
        let data = &response.as_ref()?["data"];
        let now = data["rateLimit"]["resetAt"]
            .as_str()
            .filter(|t| t.len() > 4)?;
        let since = format!("{}{}", now[..4].parse::<u32>().ok()? - 1, &now[4..]);
        let prs = data["search"]["nodes"].as_array()?;
        Some(prs.iter().any(|pr| {
            pr["mergedBy"]["login"] == login && pr["mergedAt"].as_str() >= Some(since.as_str())
        }))
    }

    /// Blog of the account if GitHub verified it.
    fn website(&self, org: &str) -> Option<String> {
        let org = self.api(&format!("/orgs/{org}"))?;
        if org["is_verified"] != true {
            return None;
        }
        website_url(org["blog"].as_str()?).ok()
    }

    /// Whether `rev` is in the history of the default branch. GitHub also serves fork
    /// commits under the parent's URL, and those always compare as diverged.
    fn on_default_branch(&self, source: &Source) -> bool {
        let (repo, rev) = (repo_path(&source.repo), &source.rev);
        self.api(&format!("/repos/{repo}/compare/HEAD...{rev}?per_page=1"))
            .is_some_and(|compare| {
                matches!(compare["status"].as_str(), Some("behind" | "identical"))
            })
    }

    /// Blob SHAs by path at the pinned commit.
    fn tree(&self, source: &Source) -> Option<HashMap<String, String>> {
        let (repo, rev) = (repo_path(&source.repo), &source.rev);
        let listing = self.api(&format!("/repos/{repo}/git/trees/{rev}?recursive=1"))?;
        if listing["truncated"] != false {
            return None;
        }
        let blobs = listing["tree"]
            .as_array()?
            .iter()
            .filter(|item| item["type"] == "blob");
        blobs
            .map(|item| Some((item["path"].as_str()?.into(), item["sha"].as_str()?.into())))
            .collect()
    }

    /// Main contract path when the verified contract, or the implementation behind an
    /// EIP-1967 proxy, was built from the tree.
    fn matched_path(
        &self,
        chain: Chain,
        address: &str,
        tree: &HashMap<String, String>,
    ) -> Option<String> {
        let target = self.implementation(chain, address)?;
        let id = network(chain).0;
        let url = format!(
            "{CONTRACTS}/{id}/{}?fields=sources,compilation.fullyQualifiedName,compilation.compilerSettings",
            target.as_deref().unwrap_or(address)
        );
        matched_path(&self.json(&url, None)?, tree)
    }

    /// EIP-1967 implementation, or `None` inside when the address is not a proxy.
    fn implementation(&self, chain: Chain, address: &str) -> Option<Option<String>> {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "eth_getStorageAt",
            "params": [address, IMPLEMENTATION_SLOT, "latest"],
        });
        let response = self.json(network(chain).1, Some(&request.to_string()))?;
        let word = response["result"].as_str().unwrap_or_default();
        if !full_match!(word, "0x[0-9a-f]{64}") {
            self.failed.set(true);
            return None;
        }
        let implementation = &word[26..];
        Some((implementation.bytes().any(|b| b != b'0')).then(|| format!("0x{implementation}")))
    }

    fn api(&self, path: &str) -> Option<Value> {
        self.json(&format!("{GITHUB_API}{path}"), None)
    }

    fn json(&self, url: &str, body: Option<&str>) -> Option<Value> {
        let (200, body) = self.fetch(url, body)? else {
            return None;
        };
        let value = serde_json::from_slice(&body).ok();
        self.failed.set(self.failed.get() || value.is_none());
        value
    }

    /// Bounded HTTPS request. Only the GitHub API receives the token. Transport errors, rate
    /// limits, server errors and a spent budget mark the run incomplete.
    fn fetch(&self, url: &str, body: Option<&str>) -> Option<(u16, Vec<u8>)> {
        let response = self
            .deadline
            .is_none_or(|deadline| Instant::now() < deadline)
            .then(|| self.request(url, body))
            .flatten()
            .filter(|(code, _)| !matches!(code, 403 | 429 | 500..));
        self.failed.set(self.failed.get() || response.is_none());
        response
    }

    fn request(&self, url: &str, body: Option<&str>) -> Option<(u16, Vec<u8>)> {
        let mut curl = Command::new("curl");
        curl.args([
            "-sS",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "-w",
            "%{http_code}",
        ]);
        if let Some(auth) = &self.auth
            && url.starts_with(&format!("{GITHUB_API}/"))
        {
            curl.arg("-H").arg(format!("@{}", auth.path().display()));
        }
        if let Some(body) = body {
            curl.args([
                "-H",
                "Content-Type: application/json",
                "--data-binary",
                body,
            ]);
        }
        let output = curl
            .arg(url)
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        let mut body = output.stdout;
        let code = body.split_off(body.len().checked_sub(3)?);
        Some((std::str::from_utf8(&code).ok()?.parse().ok()?, body))
    }
}

/// Print listing checks without writing anything. `author` adds the identity check.
pub(crate) fn summarize<'a>(
    entries: impl IntoIterator<Item = &'a Manifest>,
    author: Option<&str>,
) -> Result<()> {
    let checks = Checks::new(Some(Duration::from_secs(3 * 60)))?;
    for entry in entries {
        let project = checks.project(entry);
        let website = project.website.as_deref().unwrap_or("none");
        let identity = match (author, entry.github.as_deref()) {
            (Some(login), Some(org)) if checks.vouches(org, login) => ", identity verified",
            (Some(_), _) => ", identity unverified",
            _ => "",
        };
        println!("{}: website {website}{identity}", entry.name);
        for (chain, addresses) in &project.networks {
            for (address, entry) in addresses {
                let source = entry.source.as_ref().map(|source| source.path.as_str());
                let chain = format!("{chain:?}").to_lowercase();
                let source =
                    source.map_or("no source match".into(), |path| format!("source {path}"));
                println!("  {chain} {address} {}: {source}", entry.label);
            }
        }
    }
    if checks.failed.get() {
        println!("Some checks could not run. Their results count as unverified.");
    }
    Ok(())
}

/// Write registry.json at the checked-out registry commit. Fail instead of writing when a
/// check could not run, so the last complete registry stays published.
pub(crate) fn publish(entries: &[Manifest], out: &Path) -> Result<()> {
    let git = Command::new("git").args(["rev-parse", "HEAD"]).output()?;
    ensure!(git.status.success(), "unknown registry commit");
    let commit = String::from_utf8(git.stdout)?;
    let checks = Checks::new(None)?;
    let projects: BTreeMap<_, _> = entries
        .iter()
        .map(|e| (&e.name, checks.project(e)))
        .collect();
    let registry = json!({ "version": 1, "registry_commit": commit.trim(), "projects": projects });
    ensure!(!checks.failed.get(), "some checks could not run");
    fs::create_dir_all(out)?;
    fs::write(
        out.join("registry.json"),
        serde_json::to_vec_pretty(&registry)?,
    )?;
    Ok(())
}

/// Main contract path when every file outside dependency paths equals the file in the tree.
/// Dependencies are `lib/`, `node_modules/` and remapping targets.
fn matched_path(contract: &Value, tree: &HashMap<String, String>) -> Option<String> {
    let (path, _) = contract["compilation"]["fullyQualifiedName"]
        .as_str()?
        .rsplit_once(':')?;
    let remappings = contract["compilation"]["compilerSettings"]["remappings"].as_array();
    let dependencies = remappings
        .into_iter()
        .flatten()
        .filter_map(|r| r.as_str()?.split_once('='));
    let remapped = |file: &str| {
        dependencies
            .clone()
            .any(|(_, dir)| !dir.is_empty() && file.starts_with(dir))
    };
    let own = |file: &str| {
        !file.starts_with("lib/") && !file.starts_with("node_modules/") && !remapped(file)
    };
    let sources = contract["sources"].as_object()?;
    let matched = sources
        .iter()
        .filter(|(file, _)| own(file))
        .all(|(file, source)| {
            let content = source["content"].as_str().unwrap_or_default();
            tree.get(file) == Some(&blob_sha(content))
        });
    (matched
        && own(path)
        && sources.contains_key(path)
        && full_match!(path, "[A-Za-z0-9_@./+-]{1,256}"))
    .then(|| path.to_owned())
}

fn blob_sha(content: &str) -> String {
    let mut hash = sha1_smol::Sha1::new();
    hash.update(format!("blob {}\0", content.len()).as_bytes());
    hash.update(content.as_bytes());
    hash.digest().to_string()
}

fn network(chain: Chain) -> (u32, &'static str) {
    match chain {
        Chain::Mainnet => (4217, "https://rpc.tempo.xyz"),
        Chain::Moderato => (42431, "https://rpc.moderato.tempo.xyz"),
    }
}

/// Reduce a profile blog to `https://<host>`, rejecting other schemes, IPs and localhost.
fn website_url(blog: &str) -> Result<String> {
    let blog = blog.trim().to_ascii_lowercase();
    let rest = blog
        .strip_prefix("https://")
        .or_else(|| blog.strip_prefix("http://"));
    let host = rest
        .unwrap_or(&blog)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    ensure_matches!(
        host,
        r"([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}",
        "website"
    );
    ensure!(!host.ends_with(".localhost"), "invalid website");
    Ok(format!("https://{host}"))
}

fn repo_path(url: &str) -> &str {
    let path = url.trim_start_matches("https://github.com/");
    path.strip_suffix(".git").unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use test_case::test_case;

    #[test_case("http://Aave.com" => Some("https://aave.com".into()))]
    #[test_case("example.org/team?x#y" => Some("https://example.org".into()))]
    #[test_case("ftp://example.org" => None)]
    #[test_case("javascript:alert(1)" => None)]
    #[test_case("https://127.0.0.1" => None)]
    #[test_case("https://[::1]" => None)]
    #[test_case("http://localhost" => None)]
    #[test_case("https://app.localhost" => None)]
    #[test_case("https://user@example.org" => None)]
    #[test_case("" => None)]
    fn websites(blog: &str) -> Option<String> {
        website_url(blog).ok()
    }

    // Recorded from contracts.tempo.xyz and the GitHub trees API for aave/aave-v4.
    #[test_case("", "", "" => Some("src/dependencies/openzeppelin/IBeacon.sol".into()))]
    #[test_case("IERC1967", "", "" => None)]
    #[test_case("", "lib/x/A.sol", "" => Some("src/dependencies/openzeppelin/IBeacon.sol".into()))]
    #[test_case("IERC1967", "", "oz/=src/dependencies/" => None)]
    fn source_match(missing: &str, dependency: &str, remapping: &str) -> Option<String> {
        let fixture = |name| {
            let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
            serde_json::from_str::<Value>(&fs::read_to_string(path).unwrap()).unwrap()
        };
        let (mut contract, tree) = (fixture("contract.json"), fixture("tree.json"));
        contract["compilation"]["compilerSettings"]["remappings"] = json!([remapping]);
        if !dependency.is_empty() {
            contract["sources"][dependency] = json!({ "content": "differs" });
        }
        let blobs = tree["tree"].as_array().unwrap().iter();
        let blobs = blobs
            .map(|item| {
                (
                    item["path"].as_str().unwrap().into(),
                    item["sha"].as_str().unwrap().into(),
                )
            })
            .filter(|(path, _): &(String, String)| missing.is_empty() || !path.contains(missing))
            .collect();
        matched_path(&contract, &blobs)
    }
}
