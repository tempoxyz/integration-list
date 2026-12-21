# integration-list

Register explorer labels, opt into compatibility checks, or do both.

## Register explorer labels

Open a PR adding just `protocols/<name>/manifest.toml`. Replace the sample
addresses and owners below with your own. Use a lowercase slug matching the folder.

```toml
name = "example"
owners = ["@alice", "@bob"]

[addresses.mainnet]
"0x1111111111111111111111111111111111111111" = "Example Pool"
"0x2222222222222222222222222222222222222222" = "Example Oracle"
```

Use `[addresses.moderato]` for testnet. You can list both networks. Addresses
are unique per network, ignoring case. Labels start with an ASCII letter or digit
and can contain up to 64 characters. Use ASCII letters, digits, spaces and
`._()&/+'-`. Trailing spaces are invalid. Include the protocol name in the label.
Link your project's deployment records in the PR so a maintainer can verify
the claim. Once merged, the explorer picks up the labels on its next refresh.
A label doesn't verify token status or contract source.

Labels require no repository pin, tier, tests or replay.

## Project owners

List up to eight trusted GitHub handles in `owners`, including at least one
individual. Anyone can submit a new registration. For later changes, validation
checks the PR author against the **merged** list. Individual owners can update
their project's contracts, tests and owners in `manifest.toml` and edit its
`README.md`. Team handles receive alerts only.

Tempo can set `owners = []` for an advisory pilot. Only Tempo members can
update it until project owners are assigned.

Tempo members can submit changes anywhere and control tiers. The
[registry ruleset](.github/rulesets/registry.json) requires approval from a
[Tempo code owner](.github/CODEOWNERS) on every PR, including those from Tempo
members. Project ownership grants no repository write, approval or merge rights.

## Opt into compatibility checks

Add any of these sections to the same manifest. You can also register tests
alone, as in the [Aave pilot](protocols/aave/manifest.toml). The default tier
is `advisory`. Pin repositories to full lowercase commit SHAs. Keep protocol
code and scripts in your repository. Never include secrets or private RPC URLs.

To replay the addresses you registered, add

```toml
[shadow]
enabled = true
```

When you list both networks, also set `chain = "mainnet"` or `chain = "moderato"`
under `[shadow]`. Replay accepts up to 64 addresses on one network per protocol.
To watch a different set without publishing labels, supply `chain` and an explicit
`contracts` array instead of `enabled`. A finding applies to the whole block.
No coverage and uncaptured reads are inconclusive.

`[forge]` accepts `repo`, `rev`, optional `profile` (defaults to `default`) and
`gas` (defaults to false). Both lanes run `forge test`. With gas enabled, each
also runs `forge snapshot`. Fork tests must use publicly reachable endpoints
configured in the project. Test failures are reported independently of gas changes.

`[script]` accepts `repo`, `rev` and `command`, for example
`command = "forge script script/Deploy.s.sol --broadcast"`. Each lane gets a
fresh node on chain 1337. Its RPC is available as `ETH_RPC_URL`. Use only the
well-known dev accounts and never send funds to them.

## Interpreting results

| Baseline | Candidate | Verdict |
| --- | --- | --- |
| Pass | Pass | Compatible |
| Pass | Fail | Breaking change |
| Fail | Either | Broken test |

A breaking change can hold a release only after 30 consecutive compatible
nights, Tempo approval and a `blocking` tier. Three consecutive nights with
a broken baseline revoke the approval and reset qualification. The manifest
tier stays unchanged. Network-wide shadow replay is a separate release check.
Contact the Tempo team to review any questionable finding.

## Local CLI

From the repository root on Linux or macOS with Rust 1.89 or newer, run

```sh
cargo install --locked --path .
tempo-integration validate
tempo-integration plan
```

`validate` checks the registry offline. `plan` prints the GitHub Actions matrix
and gas list. For a single check, install Docker and Cosign and set `BUNDLE` to
a signed image digest from the Tempo integration build.

```sh
tempo-integration run protocols/aave/manifest.toml --check forge --bundle "$BUNDLE"
```

Use `--check script` for deployment checks or `--checkout PATH` to export a local
repository at its pinned revision. The CLI embeds the container startup script.
Only the temporary results directory is mounted. Run third-party code on disposable
runners. Run `cargo test --locked` to test the harness without executing protocols.

## Private CI

On a disposable GitHub-hosted Ubuntu runner, check out your own manifest and
call the composite action once per bundle. Pin the action to the reviewed
registry commit. Supply the published `ghcr.io/tempoxyz/tempo-integration@sha256:…`
reference in each matrix row. Do not pass credentials to the lane.

```yaml
- uses: tempoxyz/integration-list@<reviewed-commit>
  with:
    manifest: protocols/my-protocol/manifest.toml
    check: forge
    bundle: ${{ matrix.bundle }}
```

The action verifies the bundle signature and runs the pinned public protocol
in a container. For a private project, set the optional `checkout` input to a local
repository at the manifest revision. The action exports that commit with
`git archive`, excluding Git credentials, untracked files and submodule contents.
Vendor dependencies in that commit. Private results do not affect Tempo releases.

## Maintainers

A repository admin must [import the registry ruleset](.github/rulesets/registry.json)
in GitHub Settings → Rules → Rulesets. Committing the file alone has no effect.
It requires `validate` against the latest default branch and fresh code owner
approval after each change. GitHub reads `CODEOWNERS` from the base branch,
so have a Tempo maintainer review the initial setup manually.

Verify a new project's initial owners and deployment records before merging.
Require approval for every outside contributor before running CI.
Reject any PR changing workflow permissions or runner pools before approving its execution.
Keep all jobs on GitHub-hosted runners with no secrets, OIDC or repository
permissions. The trusted workflow reads manifest data at one commit and GitHub
job conclusions. Never use artifacts or log content to decide a release.
