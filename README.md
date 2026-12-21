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
- `[forge]` — Both lanes run `forge test` with `profile = "default"` unless overridden.
  Set `gas = true` to also run `forge snapshot`. Gas diffs are diagnostic.
  Fork tests require public endpoints.
- `[script]` — Each lane runs `command` against a fresh node at `ETH_RPC_URL` on
  chain 1337, e.g. `command = "forge script script/Deploy.s.sol --broadcast"`.
  Use only dev accounts and never send funds to them.

Two passing lanes are compatible. A failed baseline means a broken test.
A candidate-only failure is breaking. Entries default to `advisory`. A release
hold requires a breaking change, 30 consecutive compatible nights, Tempo
approval and a `blocking` tier. Three consecutive nights with a broken baseline
revoke approval and reset qualification without editing the tier. Network-wide
replay remains a separate release check.

## Local CLI

Use Rust 1.89+ on Linux or macOS. Running a protocol also requires Docker,
Cosign and a signed Tempo integration image digest in `BUNDLE`.

```sh
cargo install --locked --path .
cargo test --locked          # Harness tests only
tempo-integration validate   # Offline registry checks
tempo-integration plan       # GitHub Actions matrix and gas list
tempo-integration run protocols/aave/manifest.toml --check forge --bundle "$BUNDLE"
```

Use `--check script` for deployments. Run untrusted code on disposable runners
without credentials. Only the temporary results directory is mounted.

## Private CI

On a disposable GitHub-hosted Ubuntu runner, check out your manifest and
pin the action to a reviewed commit. Supply one signed
`ghcr.io/tempoxyz/tempo-integration@sha256:…` digest per matrix row.

```yaml
- uses: tempoxyz/integration-list@<reviewed-commit>
  with:
    manifest: protocols/my-protocol/manifest.toml
    check: forge
    bundle: ${{ matrix.bundle }}
```

The action verifies the signature before running the protocol in Docker.
For private source, point `checkout` (CLI `--checkout`) to a local repo at `rev`.
`git archive` excludes Git credentials, untracked files and submodule contents.
Vendor dependencies in that commit. Private results do not affect releases.

## Maintainers

- [Import the ruleset](.github/rulesets/registry.json) in Settings → Rules → Rulesets
  to require up-to-date `validate` and fresh code owner approval. Review the initial
  setup manually because GitHub reads `CODEOWNERS` from the base branch.
- Verify initial owners and deployment records. Require approval before running
  outside PRs. Reject changes to workflow permissions or runner pools before execution.
- Use GitHub-hosted runners without secrets, OIDC or repository permissions.
  Release decisions use pinned manifests and GitHub job conclusions. Never trust
  protocol logs or artifacts.
