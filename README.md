# Tempo integration registry

Register contract addresses for the Tempo explorer, test your protocol against
Tempo upgrades, or do both. **Labels alone require no tests or source repository.**

[Register a project](#register-a-project) · [Add checks](#optional-checks) · [Run locally](#run-locally) · [Private CI](#private-ci) · [Maintainers](#maintainers)

## Register a project

Create `protocols/<name>/manifest.toml`. Replace the sample values in this
example for `protocols/example/manifest.toml`.

```toml
name = "example"
owners = ["@alice", "@bob"]

[addresses.mainnet]
"0x1111111111111111111111111111111111111111" = "Example Pool"
"0x2222222222222222222222222222222222222222" = "Example Oracle"
```

- **Name** must match the directory. Start with a lowercase letter and use up
  to 39 lowercase letters, digits or hyphens.
- **Owners** can include up to eight GitHub handles, with at least one individual.
  Team handles receive alerts only.
- **Addresses** must be unique per network across the registry, ignoring case.
  Use `[addresses.moderato]` for testnet. You can include both networks.
- **Labels** should include the project name. Use 1–64 ASCII letters, digits,
  spaces or `._()&/+'-`. Start with a letter or digit and omit trailing spaces.
  Labels do not verify tokens or contract source.

Run `cargo run --locked -- validate` from the repository root to check all
manifests without executing protocol code. Keep each manifest within 16 KiB.
Open one PR per project and link deployment records and proof of ownership.

### Who can make changes?

Anyone can propose a new project. For updates, CI checks external PR authors
against the **merged** `owners` list. An owner may change their project's manifest
and README, including contracts, tests and owners. This grants no repository permissions.

[Tempo code owners](.github/CODEOWNERS) review registry changes. From branches in this repository,
Tempo members can update any project, set release tiers and reserve advisory pilots with `owners = []`.

### Explorer listing

Add optional metadata for the project page and source links.

```toml
display_name = "Example Protocol"
category = "lending"
github = ["example"]
source = { repo = "https://github.com/example/protocol", rev = "0123456789abcdef0123456789abcdef01234567" }

[sources.mainnet]
"0x2222222222222222222222222222222222222222" = { repo = "https://github.com/example/oracle", rev = "89abcdef0123456789abcdef0123456789abcdef" }
```

- **Display name** follows the label rules and defaults to the project name.
- **Category** is `lending`, `dex`, `bridge`, `payments`, `stablecoin`, `oracle`, `infrastructure` or `other` (default).
- **GitHub** lists up to four lowercase organization or user logins that own the project.
- **Source** applies to every address. A `[sources.<network>]` entry overrides it for one
  registered address. Each repository must belong to a `github` account.
- Status, website and verification are computed, so manifests cannot set them.

CI checks listings with read-only requests and never fails a PR over them. Errors count as unverified.

- **Identity** applies to outside PRs that change a project with `github`. For any listed account,
  the author must have merged one of its PRs in the last 12 months, be a public member, or have last
  changed `.tempo/integration.toml` with `name = "<project>"` on the default branch of its `.github`
  repository or a repository the manifest links. Otherwise CI reports an unverified identity and code
  owners review as usual. Tempo members and pilots skip this check.
- **Website** is the blog of the first GitHub-verified organization that vouched for the author
  (any listed one for Tempo), reduced to `https://<host>`. Unverified identities get none.
- **Source** requires `rev` in the history of a branch or tag of `repo` itself, not only of a fork.
  Each file of the contract verified on [contracts.tempo.xyz](https://contracts.tempo.xyz) must equal the
  file at `rev`, with submodules at their recorded commits. An EIP-1967 proxy and its implementation
  must both match, and the weaker result applies. `partial` means only files under `lib/`,
  `node_modules/` or submodules differ, never the main contract file.

Run `cargo run --locked -- validate --online` to print these checks. Set `GH_TOKEN` for the merged PR check.

The [publish workflow](.github/workflows/publish.yml) serves `registry.json` on GitHub Pages after each
merge and nightly, judging identity by the author of the PR that last changed each manifest. A listing
loses its website or source once a check stops holding. If any request fails, the previous registry
stays published. Optional fields are omitted and addresses are lowercase.

```json
{
  "version": 1,
  "generated_at": "2026-01-01T00:00:00Z",
  "registry_commit": "<sha>",
  "projects": {
    "example": {
      "display_name": "Example Protocol",
      "category": "lending",
      "website": "https://example.com",
      "github": ["example"],
      "identity": "verified",
      "networks": {
        "mainnet": {
          "0x1111111111111111111111111111111111111111": {
            "label": "Example Pool",
            "source": {
              "repo": "https://github.com/example/protocol",
              "rev": "0123456789abcdef0123456789abcdef01234567",
              "path": "src/Pool.sol",
              "status": "matched",
              "implementation": "0x3333333333333333333333333333333333333333"
            },
            "sourcify_match": "exact_match"
          }
        }
      }
    }
  }
}
```

`identity` is `verified`, `unverified` or `tempo`. `status` is `matched` or `partial`.
`implementation` appears for proxies and `sourcify_match` is `exact_match` or `match` for verified contracts.

## Optional checks

Append any combination of these sections, with or without labels. For public
Forge and script checks, set `repo` to a public GitHub URL and `rev` to a full
lowercase commit SHA. Update `rev` by PR. Never include secrets or private URLs.

### Shadow replay

Replay recent blocks touching the registered contracts. Replay uses the sole
registered network or defaults to mainnet when both are listed.

```toml
[shadow]
enabled = true
```

For a subset or unlabeled contracts, replace `enabled` with
`contracts = ["0x1111111111111111111111111111111111111111"]`. Explicit lists
default to mainnet. Add `chain = "moderato"` to either form for testnet.
Watch up to 64 addresses on one network. State differences count at the changed
address, including candidate-only writes. Transaction findings also apply to
watched addresses the transaction read or changed on the canonical chain.

### Forge tests and gas snapshots

Compare hardforks using the same [pinned Forge image](harness/forge.toml) and fuzz seed.
Forge executes its embedded Tempo revision. Results are always advisory.

```toml
[forge]
repo = "https://github.com/example/protocol"
rev = "0123456789abcdef0123456789abcdef01234567"
gas = true
```

Set `gas = true` to run `forge snapshot` instead of `forge test`. Use `profile`
to override the default Foundry profile. For pre-linked contracts, list
`libraries` as `path.sol:Library:0x…` strings. The runner sets `RPC_TEMPO` to
`https://rpc.tempo.xyz`. Fork tests must use public endpoints.
Empty or fully skipped suites are invalid. See the [Aave manifest](protocols/aave/manifest.toml).

### RPC scripts

Test exact node revisions using signed Tempo bundles. Each script runs from the
repository root against a fresh dev chain at `ETH_RPC_URL` with chain ID `1337`.

```toml
[script]
repo = "https://github.com/example/protocol"
rev = "0123456789abcdef0123456789abcdef01234567"
command = "bash scripts/check.sh"
```

The bundle includes Bash, curl, jq and Git. Supply any other tools your script
needs. Use only dev accounts. Exit 0 to pass or 1–125 to fail. Higher exit codes
invalidate the run. A node crash during the script fails the check.

### Results and release policy

| Result | Meaning |
| --- | --- |
| Compatible | Both runs passed, or replay found no regression with sufficient coverage. |
| Broken | The baseline failed. Investigate it before comparing revisions. |
| Breaking | Only the candidate failed, or replay found a regression. |
| Inconclusive | Replay had insufficient coverage, such as no matching blocks. |
| Invalid run | Setup failed or evidence was missing. Fix the cause and retry. |

Checks start as advisory. Only scripts and shadow replay can hold a release,
after 30 consecutive compatible nights, Tempo approval and `tier = "blocking"`.
Three consecutive broken baseline nights revoke approval. Setup failures never
count toward demotion. Network-wide replay remains independent.

## Run locally

Use Rust 1.89+ on Linux or macOS. Only protocol runs require Docker. Test code
can execute arbitrary commands in the container, so use a disposable runner
without credentials. The last command runs the public Aave suite.

```sh
cargo install --locked --path .
tempo-integration validate
tempo-integration plan --check forge --forks T14 T15
tempo-integration run protocols/aave/manifest.toml --check forge --hardfork T15
```

For scripts, install Cosign and set `BUNDLE` to a signed
`ghcr.io/tempoxyz/tempo-integration@sha256:…` reference. The CLI verifies
the signature before pulling the image and checks the signed image labels.
It requires a release bundle by default. Pass `--compat` for a PR bundle.

```sh
tempo-integration run protocols/example/manifest.toml --check script --bundle "$BUNDLE"
```

The CLI exits with 10 for protocol failures. Successful snapshots write `gas.txt`.
The [compatibility workflow](.github/workflows/compat.yml) compares gas when both runs pass.

### Reproduce a regression

Run `./regressions aave` for [all Aave cases](protocols/aave/README.md#run-all-checks).
To add a project locally, put one Bash script per case in `tests/<project>/` and
run `./regressions <project>`. No manifest or runner edits are needed.

The runner executes every top-level `*.sh` in that directory in parallel from the
repo root. Exit zero only when the expected behavior is verified. Put helpers in
a subdirectory. Only run reviewed scripts on a disposable machine without credentials.
These local checks run outside registry CI and release gates.

Source [harness/regressions.sh](harness/regressions.sh) to load pinned deployment
bytecode, run a script in the pinned [Forge container](tests/aave/hub.sh), or
start a [fresh Tempo node](tests/aave/t17.sh) for a specific fork.

### Replay Ethereum user flows

Tempo may have little traffic for your protocol. Use a successful Ethereum mainnet
transaction as the template for a synthetic flow on Tempo forks. Nothing is broadcast.
These scripts also need [Foundry](https://getfoundry.sh)'s `cast`.

1. `mainnet_args <tx> <to> <signature>` checks the source call succeeded and prints its arguments.
2. Map it to your Tempo deployment: contract addresses, tokens and decimals, and a real
   account that holds the token, passes its transfer policy and has no conflicting state.
   Add setup calls for missing prerequisites, such as approvals or halted markets.
3. `replay_flow <block> <jq condition> <calls…>` takes calls built by `synthetic_call <from> <to> <signature> <args…>`.

`replay_flow` runs the flow on mainnet one second after the pinned block and requires every
call to succeed and the condition to hold. Choose a condition that proves the state changed.
It then seeds local nodes with every account and slot the flow reads. Each fork must
reproduce the mainnet outcomes, and the fork active on mainnet at that time must also
reproduce its gas. Set `FORKS` to choose the other forks. [Aave's supply](tests/aave/supply.sh) is the reference case.

## Private CI

Check out your manifest on a disposable GitHub-hosted Ubuntu runner. Pin the
[action](action.yml) to a reviewed commit. Use a separate job for each hardfork or bundle.

```yaml
- uses: tempoxyz/integration-list@<full-commit-sha>
  with:
    manifest: protocols/example/manifest.toml
    check: forge
    hardfork: T15
```

For scripts, use `check: script` and replace `hardfork` with `bundle`.
Set `compat: true` for a PR bundle. The default requires a release bundle.
For private source, point `checkout` (CLI `--checkout`) at a local repository
whose HEAD matches `rev`, with submodules checked out at their recorded commits. The run
exports tracked files and submodules, not untracked files. Private runs never affect releases.

## Maintainers

- Verify owners and deployment records. Review workflow changes before approving
  external runs. Use disposable runners without secrets or OIDC permissions.
  Never base release decisions on protocol logs or artifacts.
- To enforce fresh code owner approval and up-to-date validation, import the
  [branch ruleset](.github/rulesets/registry.json) in GitHub repository settings.
- Run `cargo test --locked` for harness changes. Dispatch checks with the current
  `main` SHA as `registry`. Supply signed bundle digests as `baseline` and
  `candidate` for `script` (default) or distinct hardfork names for `forge`.
  Set `compat=true` only for a PR candidate. The baseline must be a release.
- For a Forge upgrade, run `docker buildx imagetools inspect ghcr.io/foundry-rs/foundry:<tag>`.
  Verify `tempo-evm` in the release's `Cargo.lock`. Update the index digest and
  supported forks in [harness/forge.toml](harness/forge.toml), then rebuild and test both forks.
