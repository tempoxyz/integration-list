# integration-list

Register explorer labels, opt into compatibility checks, or do both.

## Register explorer labels

Open a PR adding `protocols/<name>/manifest.toml` and link your deployment
records. Match the lowercase folder name. Labels alone require no tests or repo pin.

```toml
name = "example"
owners = ["@alice", "@bob"]

[addresses.mainnet]
"0x1111111111111111111111111111111111111111" = "Example Pool"
"0x2222222222222222222222222222222222222222" = "Example Oracle"
```

Use `[addresses.moderato]` for testnet. You can list both networks. Addresses
must be unique per network, ignoring case. Labels allow 1–64 ASCII letters,
digits, spaces and `._()&/+'-`. Start with a letter or digit, omit trailing
spaces and include the protocol name. Labels appear on the next explorer
refresh after merge and do not verify token status or contract source.

## Project owners

Anyone can submit a new registration. List up to eight GitHub handles, including
at least one individual. Only individuals in the merged `owners` list can propose
updates to that project's manifest and README from outside Tempo. Team handles
receive alerts only. Project ownership grants no write, approval or merge rights.

Tempo members can update any project, set tiers and reserve advisory pilots
with `owners = []`. Every PR needs [Tempo code owner](.github/CODEOWNERS) review.

## Optional checks

Add any combination to your manifest. Checks can run without labels, as in
the [Aave pilot](protocols/aave/manifest.toml). For Forge and scripts, set
`repo` to a GitHub URL and `rev` to a full lowercase commit SHA. Keep code
in your repo. Never include secrets or private RPC URLs.

- `[shadow]` — Set `enabled = true` to replay registered addresses. Select `chain`
  if both networks are listed. For a custom list, replace `enabled` with `chain`
  and `contracts`. Replay accepts up to 64 addresses on one chain per project.
  Findings apply to whole blocks. Missing coverage and uncaptured reads are inconclusive.
- `[forge]` — Compare hardforks using the same [pinned Forge release](src/lane.rs)
  and fuzz seed. Each lane runs `forge test` or, with `gas = true`, `forge snapshot`.
  The profile defaults to `default`. Fork tests require public endpoints.
  Forge runs its embedded Tempo revision. Empty or fully skipped suites are invalid.
- `[script]` — Run a command such as `command = "bash scripts/check.sh"` against
  each actual node at `ETH_RPC_URL` on chain 1337. The RPC image includes Bash,
  curl, jq and Git. Bring any extra tooling your script needs. Use only dev accounts.
  Exit 0 to pass or 1–125 to fail. Higher exit codes invalidate the run.
  A node crash during the script always fails the check.

Setup failures invalidate the comparison and never count toward demotion.
Two passing lanes are compatible. A failed baseline means a broken test.
A candidate-only failure is breaking. Forge and gas are always advisory.
Only scripts and shadow replay can hold a release, after 30 compatible nights,
Tempo approval and a `blocking` tier. Three consecutive broken baseline nights
revoke approval. Network replay remains a separate required check.

## Local CLI

Use Rust 1.89+ on Linux or macOS and Docker for protocol runs. Scripts also
require Cosign and a signed Tempo RPC bundle by digest.

```sh
cargo install --locked --path .
cargo test --locked
tempo-integration validate
tempo-integration plan --check forge --forks T14 T15
tempo-integration run protocols/aave/manifest.toml --check forge --hardfork T15
tempo-integration run protocols/my-protocol/manifest.toml --check script --bundle "$BUNDLE"
```

Run untrusted code on disposable runners without credentials. Only the temporary
results directory is mounted. The CLI exits with 10 for protocol failures.

## Private CI

On a disposable GitHub-hosted Ubuntu runner, pin the action to a reviewed commit.

```yaml
- uses: tempoxyz/integration-list@<reviewed-commit>
  with:
    manifest: protocols/my-protocol/manifest.toml
    check: forge
    hardfork: T15
```

For `check: script`, replace `hardfork` with `bundle` set to the signed
`ghcr.io/tempoxyz/tempo-integration@sha256:…` reference. Supply one action
invocation per lane. For private source, point `checkout` (CLI `--checkout`)
to a local repo at `rev`. Git archives exclude untracked files and submodule
contents. Vendor dependencies in that commit. Private results never affect releases.

## Maintainers

Digest-only dispatches of `compat.yml` default to `script`. For Forge comparisons,
send `check=forge` and two hardfork names.

- [Import the ruleset](.github/rulesets/registry.json) in Settings → Rules → Rulesets
  to require up-to-date `validate` and fresh code owner approval. Review the initial
  setup manually because GitHub reads `CODEOWNERS` from the base branch.
- Verify initial owners and deployment records. Require approval before running
  outside PRs. Reject changes to workflow permissions or runner pools before execution.
- Use GitHub-hosted runners without secrets, OIDC or repository permissions.
  Release decisions use pinned manifests and GitHub job conclusions. Never trust
  protocol logs or artifacts.
