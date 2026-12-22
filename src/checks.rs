//! Explorer listing checks. Every request is read-only and any error leaves a listing unverified.

use crate::{
    lane::{run, run_capture},
    manifest::{Category, Chain, Manifest, Source, ensure_matches, full_match},
};
use eyre::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    env, fs,
    io::Write,
    iter,
    path::Path,
    process::{Command, Stdio},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::{NamedTempFile, TempDir};

const GITHUB_API: &str = "https://api.github.com";
const CONTRACTS: &str = "https://contracts.tempo.xyz/v2/contract";
const IMPLEMENTATION_SLOT: &str =
    "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";
const INTEGRATION_FILE: &str = ".tempo/integration.toml";
const YEAR_SECS: u64 = 365 * 24 * 60 * 60;

/// Who proposed the listing's current state.
pub(crate) enum Author<'a> {
    /// Tempo members skip the identity check.
    Tempo,
    /// An outside PR author.
    Login(&'a str),
    /// The author of the merged PR that last changed the manifest at this registry commit.
    LastChange(&'a str),
}

#[derive(Serialize)]
struct Registry<'a> {
    version: u32,
    generated_at: String,
    registry_commit: &'a str,
    projects: BTreeMap<&'a str, Project<'a>>,
}

#[derive(Serialize)]
pub(crate) struct Project<'a> {
    display_name: &'a str,
    category: Category,
    #[serde(skip_serializing_if = "Option::is_none")]
    website: Option<String>,
    github: &'a [String],
    identity: Identity,
    networks: BTreeMap<Chain, BTreeMap<String, Address<'a>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Identity {
    Verified,
    Unverified,
    Tempo,
}

#[derive(Serialize)]
struct Address<'a> {
    label: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<SourceMatch<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sourcify_match: Option<String>,
}

#[derive(Serialize)]
struct SourceMatch<'a> {
    repo: &'a str,
    rev: &'a str,
    path: String,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    implementation: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Matched,
    Partial,
}

/// Git tree of one commit with submodules at their recorded commits.
struct Tree {
    blobs: HashMap<String, String>,
    submodules: Vec<Submodule>,
}

struct Submodule {
    path: String,
    commit: String,
    repo: Option<String>,
}

impl Tree {
    fn submodule(&self, path: &str) -> Option<&Submodule> {
        self.submodules.iter().find(|module| {
            path.strip_prefix(&module.path)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    fn is_dependency(&self, path: &str) -> bool {
        path.starts_with("lib/")
            || path.starts_with("node_modules/")
            || self.submodule(path).is_some()
    }
}

#[derive(Deserialize)]
struct Integration {
    name: String,
}

/// Cached network lookups shared by every project in one run.
pub(crate) struct Checks {
    /// Header file so the token never appears in process arguments.
    auth: Option<NamedTempFile>,
    registry: String,
    contracts: HashMap<(Chain, String), Option<Rc<Value>>>,
    trees: HashMap<(String, String), Option<Rc<Tree>>>,
    clones: HashMap<String, Option<TempDir>>,
}

impl Checks {
    pub fn new() -> Result<Self> {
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
            registry: env::var("GITHUB_REPOSITORY")
                .unwrap_or_else(|_| "tempoxyz/integration-list".into()),
            contracts: HashMap::new(),
            trees: HashMap::new(),
            clones: HashMap::new(),
        })
    }

    pub fn project<'a>(&mut self, entry: &'a Manifest, author: Author) -> Project<'a> {
        let identity = self.identity(entry, author);
        let website = match identity {
            Identity::Unverified => None,
            _ => self.website(&entry.github),
        };
        let mut networks = BTreeMap::new();
        for (&chain, labels) in entry.addresses.iter().flatten() {
            let mut addresses = BTreeMap::new();
            for (address, label) in labels {
                let address = address.to_ascii_lowercase();
                let sourcify_match = self.contract(chain, &address).and_then(|contract| {
                    let found = contract["match"].as_str()?;
                    matches!(found, "exact_match" | "match").then(|| found.to_owned())
                });
                let source = entry
                    .source_for(chain, &address)
                    .and_then(|claim| self.source(chain, &address, claim));
                let entry = Address {
                    label,
                    source,
                    sourcify_match,
                };
                addresses.insert(address, entry);
            }
            networks.insert(chain, addresses);
        }
        Project {
            display_name: entry.display_name.as_deref().unwrap_or(&entry.name),
            category: entry.category.unwrap_or_default(),
            website,
            github: &entry.github,
            identity,
            networks,
        }
    }

    fn identity(&mut self, entry: &Manifest, author: Author) -> Identity {
        let login = match author {
            _ if entry.codeowners().next().is_none() => return Identity::Tempo,
            Author::Tempo => return Identity::Tempo,
            Author::Login(login) => login.to_owned(),
            Author::LastChange(commit) => match self.last_change(&entry.name, commit) {
                Some((_, true)) => return Identity::Tempo,
                Some((login, false)) => login,
                None => return Identity::Unverified,
            },
        };
        if self.verifies(entry, &login) {
            Identity::Verified
        } else {
            Identity::Unverified
        }
    }

    /// Accept the author if any listed account vouches for them.
    fn verifies(&self, entry: &Manifest, login: &str) -> bool {
        let orgs = &entry.github;
        full_match!(login, "[A-Za-z0-9-]{1,39}")
            && (orgs.iter().any(|org| {
                org.eq_ignore_ascii_case(login)
                    || self.status(&format!("/orgs/{org}/public_members/{login}")) == Some(204)
            }) || self.merged_by(orgs, login)
                || orgs.iter().any(|org| self.names_author(entry, org, login)))
    }

    /// Whether the author merged a PR in a listed account's repository within a year.
    fn merged_by(&self, orgs: &[String], login: &str) -> bool {
        let since = &utc(now() - YEAR_SECS)[..10];
        // Mergers usually also review, comment on or author the PRs they merge.
        let searches: String = orgs
            .iter()
            .flat_map(|org| ["involves", "reviewed-by"].map(move |qualifier| (org, qualifier)))
            .enumerate()
            .map(|(i, (org, qualifier))| {
                format!(
                    r#"s{i}:search(type:ISSUE,first:100,query:"user:{org} is:pr is:merged merged:>={since} {qualifier}:{login}"){{nodes{{...on PullRequest{{mergedBy{{login}}}}}}}}"#
                )
            })
            .collect();
        let body = json!({ "query": format!("{{{searches}}}") }).to_string();
        let Some(response) = self.json(&format!("{GITHUB_API}/graphql"), Some(&body)) else {
            return false;
        };
        let searches = response["data"]
            .as_object()
            .into_iter()
            .flat_map(Map::values);
        searches
            .filter_map(|search| search["nodes"].as_array())
            .flatten()
            .any(|pr| {
                pr["mergedBy"]["login"]
                    .as_str()
                    .is_some_and(|merger| merger.eq_ignore_ascii_case(login))
            })
    }

    /// Whether the author last changed an integration file naming this project in an
    /// account's `.github` repository or a repository the manifest links.
    fn names_author(&self, entry: &Manifest, org: &str, login: &str) -> bool {
        let linked = entry
            .repos()
            .map(repo_path)
            .filter(|repo| {
                repo.split('/')
                    .next()
                    .is_some_and(|o| o.eq_ignore_ascii_case(org))
            })
            .map(str::to_owned);
        iter::once(format!("{org}/.github"))
            .chain(linked)
            .any(|repo| {
                let named = self
                    .raw(&format!("/repos/{repo}/contents/{INTEGRATION_FILE}"))
                    .and_then(|file| toml::from_str::<Integration>(&file).ok())
                    .is_some_and(|file| file.name == entry.name);
                let author = || {
                    let commits = self.api(&format!(
                        "/repos/{repo}/commits?path={INTEGRATION_FILE}&per_page=1"
                    ))?;
                    Some(
                        commits[0]["author"]["login"]
                            .as_str()?
                            .eq_ignore_ascii_case(login),
                    )
                };
                named && author() == Some(true)
            })
    }

    /// Author of the merged PR that last changed the manifest, and whether the member path
    /// in validate.yml would have reviewed it.
    fn last_change(&self, name: &str, commit: &str) -> Option<(String, bool)> {
        let repo = &self.registry;
        let path = format!("protocols/{name}/manifest.toml");
        let commits = self.api(&format!(
            "/repos/{repo}/commits?sha={commit}&path={path}&per_page=1"
        ))?;
        let sha = commits[0]["sha"].as_str()?;
        let pulls = self.api(&format!("/repos/{repo}/commits/{sha}/pulls"))?;
        let pr = pulls
            .as_array()?
            .iter()
            .find(|pr| pr["merged_at"].is_string())?;
        let login = pr["user"]["login"].as_str()?;
        let member = pr["head"]["repo"]["full_name"] == repo.as_str()
            && self
                .api(&format!("/repos/{repo}/collaborators/{login}/permission"))
                .is_some_and(|perm| perm["user"]["permissions"]["push"] == true)
            && self
                .api(&format!(
                    "/repos/{repo}/collaborators?affiliation=outside&per_page=100"
                ))
                .and_then(|outside| outside.as_array().cloned())
                .is_some_and(|outside| {
                    outside.len() < 100 && outside.iter().all(|user| user["login"] != login)
                });
        Some((login.to_owned(), member))
    }

    /// Blog of the first listed organization that GitHub verified.
    fn website(&self, orgs: &[String]) -> Option<String> {
        orgs.iter().find_map(|org| {
            let org = self.api(&format!("/orgs/{org}"))?;
            if org["is_verified"] != true {
                return None;
            }
            website_url(org["blog"].as_str()?).ok()
        })
    }

    fn source<'a>(
        &mut self,
        chain: Chain,
        address: &str,
        claim: &'a Source,
    ) -> Option<SourceMatch<'a>> {
        let repo = repo_path(&claim.repo);
        if !self.reachable(repo, &claim.rev) {
            return None;
        }
        let implementation = self.implementation(chain, address)?;
        let contract = self.contract(chain, implementation.as_deref().unwrap_or(address))?;
        let (path, _) = contract["compilation"]["fullyQualifiedName"]
            .as_str()?
            .rsplit_once(':')?;
        if !full_match!(path, "[A-Za-z0-9_@./+-]{1,256}") {
            return None;
        }
        let root = self.tree(repo, &claim.rev)?;
        let status = status(
            contract["sources"].as_object()?,
            |file| self.blob(&root, file),
            |file| root.is_dependency(file),
        )?;
        Some(SourceMatch {
            repo: &claim.repo,
            rev: &claim.rev,
            path: path.to_owned(),
            status,
            implementation,
        })
    }

    /// Require `rev` in the history of the repository's own branches or tags. GitHub also
    /// serves fork commits under the parent's URL, so the API cannot tell them apart.
    fn reachable(&mut self, repo: &str, rev: &str) -> bool {
        let clone = self
            .clones
            .entry(repo.to_owned())
            .or_insert_with(|| clone(repo).ok());
        clone.as_ref().is_some_and(|dir| {
            let refs = [
                "for-each-ref",
                "--count=1",
                "--contains",
                rev,
                "refs/heads",
                "refs/tags",
            ];
            run_capture(git(dir).args(refs).stderr(Stdio::null()))
                .is_ok_and(|found| !found.is_empty())
        })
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
        let word = response["result"].as_str()?;
        if !full_match!(word, "0x[0-9a-f]{64}") {
            return None;
        }
        let implementation = &word[26..];
        Some((implementation.bytes().any(|b| b != b'0')).then(|| format!("0x{implementation}")))
    }

    fn contract(&mut self, chain: Chain, address: &str) -> Option<Rc<Value>> {
        let key = (chain, address.to_owned());
        if let Some(contract) = self.contracts.get(&key) {
            return contract.clone();
        }
        let id = network(chain).0;
        let url =
            format!("{CONTRACTS}/{id}/{address}?fields=sources,compilation.fullyQualifiedName");
        let contract = self.json(&url, None).map(Rc::new);
        self.contracts.insert(key, contract.clone());
        contract
    }

    fn blob(&mut self, tree: &Tree, path: &str) -> Option<String> {
        if let Some(sha) = tree.blobs.get(path) {
            return Some(sha.clone());
        }
        let module = tree.submodule(path)?;
        let inner = self.tree(module.repo.as_deref()?, &module.commit)?;
        self.blob(&inner, &path[module.path.len() + 1..])
    }

    fn tree(&mut self, repo: &str, commit: &str) -> Option<Rc<Tree>> {
        let key = (repo.to_owned(), commit.to_owned());
        if let Some(tree) = self.trees.get(&key) {
            return tree.clone();
        }
        let tree = self.fetch_tree(repo, commit).map(Rc::new);
        self.trees.insert(key, tree.clone());
        tree
    }

    fn fetch_tree(&self, repo: &str, commit: &str) -> Option<Tree> {
        let listing = self.api(&format!("/repos/{repo}/git/trees/{commit}?recursive=1"))?;
        if listing["truncated"] != false {
            return None;
        }
        let mut blobs = HashMap::new();
        let mut links = Vec::new();
        for item in listing["tree"].as_array()? {
            let (path, sha) = (
                item["path"].as_str()?.to_owned(),
                item["sha"].as_str()?.to_owned(),
            );
            match item["type"].as_str()? {
                "blob" => {
                    blobs.insert(path, sha);
                }
                "commit" => links.push((path, sha)),
                _ => {}
            }
        }
        let modules = if links.is_empty() {
            HashMap::new()
        } else {
            self.raw(&format!("/repos/{repo}/contents/.gitmodules?ref={commit}"))
                .map(|file| gitmodules(&file))
                .unwrap_or_default()
        };
        let submodules = links
            .into_iter()
            .map(|(path, commit)| Submodule {
                repo: modules.get(&path).and_then(|url| github_repo(url)),
                path,
                commit,
            })
            .collect();
        Some(Tree { blobs, submodules })
    }

    fn api(&self, path: &str) -> Option<Value> {
        self.json(&format!("{GITHUB_API}{path}"), None)
    }

    fn status(&self, path: &str) -> Option<u16> {
        self.fetch(&format!("{GITHUB_API}{path}"), None, false)
            .map(|(code, _)| code)
    }

    fn raw(&self, path: &str) -> Option<String> {
        match self.fetch(&format!("{GITHUB_API}{path}"), None, true)? {
            (200, body) => String::from_utf8(body).ok(),
            _ => None,
        }
    }

    fn json(&self, url: &str, body: Option<&str>) -> Option<Value> {
        match self.fetch(url, body, false)? {
            (200, body) => serde_json::from_slice(&body).ok(),
            _ => None,
        }
    }

    /// Bounded HTTPS request. Only the GitHub API receives the token.
    fn fetch(&self, url: &str, body: Option<&str>, raw: bool) -> Option<(u16, Vec<u8>)> {
        let mut curl = Command::new("curl");
        curl.args(["-sS", "--proto", "=https", "--max-time", "30"])
            .args(["--max-filesize", "64000000", "-w", "%{http_code}"]);
        if let Some(rest) = url.strip_prefix(GITHUB_API) {
            let accept = if raw { ".raw+json" } else { "+json" };
            curl.arg("-H")
                .arg(format!("Accept: application/vnd.github{accept}"));
            if let Some(auth) = &self.auth
                && rest.starts_with('/')
            {
                curl.arg("-H").arg(format!("@{}", auth.path().display()));
            }
        }
        if body.is_some() {
            curl.args([
                "-H",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ]);
        }
        let mut child = curl
            .arg(url)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        child
            .stdin
            .take()?
            .write_all(body.unwrap_or_default().as_bytes())
            .ok()?;
        let mut output = child.wait_with_output().ok()?.stdout;
        let code = output.split_off(output.len().checked_sub(3)?);
        Some((std::str::from_utf8(&code).ok()?.parse().ok()?, output))
    }
}

/// Write registry.json from every manifest at the checked-out registry commit.
pub(crate) fn publish(entries: &[Manifest], out: &Path) -> Result<()> {
    let commit = run_capture(Command::new("git").args(["rev-parse", "HEAD"]))?;
    let mut checks = Checks::new()?;
    let projects = entries
        .iter()
        .map(|entry| {
            (
                entry.name.as_str(),
                checks.project(entry, Author::LastChange(&commit)),
            )
        })
        .collect();
    let registry = Registry {
        version: 1,
        generated_at: utc(now()),
        registry_commit: &commit,
        projects,
    };
    for (name, project) in &registry.projects {
        print(name, project);
    }
    fs::create_dir_all(out)?;
    fs::write(
        out.join("registry.json"),
        serde_json::to_vec_pretty(&registry)?,
    )?;
    Ok(())
}

/// Readable summary of one listing.
pub(crate) fn print(name: &str, project: &Project) {
    let website = project.website.as_deref().unwrap_or("none");
    let identity = format!("{:?}", project.identity).to_lowercase();
    println!("{name}: identity {identity}, website {website}");
    for (chain, addresses) in &project.networks {
        for (address, entry) in addresses {
            let verified = entry.sourcify_match.as_deref().unwrap_or("unverified");
            let source = match &entry.source {
                None => "no source match".to_owned(),
                Some(source) => {
                    let status = format!("{:?}", source.status).to_lowercase();
                    let proxy = source
                        .implementation
                        .as_deref()
                        .map(|i| format!(" via {i}"));
                    format!(
                        "source {status} {}{}",
                        source.path,
                        proxy.unwrap_or_default()
                    )
                }
            };
            let chain = format!("{chain:?}").to_lowercase();
            println!("  {chain} {address} {}: {verified}, {source}", entry.label);
        }
    }
}

/// `matched` when every verified file equals the file at the pinned commit, `partial` when
/// only dependency files differ or are missing.
fn status(
    sources: &Map<String, Value>,
    mut blob: impl FnMut(&str) -> Option<String>,
    is_dependency: impl Fn(&str) -> bool,
) -> Option<Status> {
    let mut status = Status::Matched;
    for (path, source) in sources {
        if blob(path) != Some(blob_sha(source["content"].as_str()?)) {
            if !is_dependency(path) {
                return None;
            }
            status = Status::Partial;
        }
    }
    Some(status)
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
    eyre::ensure!(!host.ends_with(".localhost"), "invalid website");
    Ok(format!("https://{host}"))
}

fn repo_path(url: &str) -> &str {
    let path = url.trim_start_matches("https://github.com/");
    path.strip_suffix(".git").unwrap_or(path)
}

/// Submodule URLs by path from a .gitmodules file.
fn gitmodules(text: &str) -> HashMap<String, String> {
    text.split("[submodule")
        .filter_map(|section| {
            let value = |key| {
                section.lines().find_map(|line| {
                    let (k, v) = line.split_once('=')?;
                    (k.trim() == key).then(|| v.trim().to_owned())
                })
            };
            Some((value("path")?, value("url")?))
        })
        .collect()
}

/// `owner/repo` for a GitHub submodule URL.
fn github_repo(url: &str) -> Option<String> {
    let path = [
        "https://github.com/",
        "git@github.com:",
        "git://github.com/",
    ]
    .iter()
    .find_map(|prefix| url.strip_prefix(prefix))?
    .trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    full_match!(
        path,
        r"[A-Za-z0-9][A-Za-z0-9-]{0,38}/[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}"
    )
    .then(|| path.to_owned())
}

fn git(dir: &TempDir) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir.path())
        .env("GIT_TERMINAL_PROMPT", "0");
    cmd
}

/// Commit-only clone without a remote, so missing commits are never fetched lazily.
fn clone(repo: &str) -> Result<TempDir> {
    let dir = tempfile::tempdir()?;
    let url = format!("https://github.com/{repo}");
    let args = ["clone", "--quiet", "--bare", "--filter=tree:0", &url, "."];
    run(git(&dir).args(args), 120)?;
    run(git(&dir).args(["remote", "remove", "origin"]), 30)?;
    Ok(dir)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// RFC 3339 UTC time using Howard Hinnant's civil-from-days algorithm.
fn utc(secs: u64) -> String {
    let (days, time) = ((secs / 86_400) as i64 + 719_468, secs % 86_400);
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let date = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (time / 3600, time / 60 % 60, time % 60);
    format!("{year:04}-{month:02}-{date:02}T{hour:02}:{minute:02}:{second:02}Z")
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
    #[test_case(None, "" => Some(Status::Matched))]
    #[test_case(Some("src/dependencies/openzeppelin/IBeacon.sol"), "src/dependencies/" => Some(Status::Partial))]
    #[test_case(Some("src/dependencies/openzeppelin/IBeacon.sol"), "lib/" => None)]
    fn source_status(missing: Option<&str>, dependency: &str) -> Option<Status> {
        let fixture = |name| {
            let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
            serde_json::from_str::<Value>(&fs::read_to_string(path).unwrap()).unwrap()
        };
        let (contract, tree) = (fixture("contract.json"), fixture("tree.json"));
        let blobs: HashMap<&str, &str> = tree["tree"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                (
                    item["path"].as_str().unwrap(),
                    item["sha"].as_str().unwrap(),
                )
            })
            .filter(|(path, _)| Some(*path) != missing)
            .collect();
        status(
            contract["sources"].as_object().unwrap(),
            |path| blobs.get(path).map(|sha| sha.to_string()),
            |path| path.starts_with(dependency),
        )
    }

    #[test]
    fn submodule_urls() {
        let modules = gitmodules(
            "[submodule \"lib/forge-std\"]\n\tpath = lib/forge-std\n\turl = https://github.com/foundry-rs/forge-std\n[submodule \"x\"]\n\tpath = lib/x\n\turl = git@github.com:o/x.git\n",
        );
        let repos = ["lib/forge-std", "lib/x"].map(|path| github_repo(&modules[path]));
        assert_eq!(
            repos,
            [Some("foundry-rs/forge-std".into()), Some("o/x".into())]
        );
        assert_eq!(utc(1_766_361_600), "2025-12-22T00:00:00Z");
        assert_eq!(utc(951_825_599), "2000-02-29T11:59:59Z");
    }
}
