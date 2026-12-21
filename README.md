# integration-list
First-class Tempo integrations: protocols list their contracts, tests and contacts to get explorer labels and release compatibility checks

Register a protocol to compare your public tests on the released Tempo hardfork
and the next one. An advisory run gives you a GitHub Actions link, two sets of
test logs, and a gas diff when requested. A new nightly regression opens an issue.

## Join

1. Copy [the Aave example](protocols/aave/manifest.toml) to
   `protocols/<name>/manifest.toml`. Use a lowercase slug matching the folder.
   Add a short README with setup assumptions and the tests covered.
2. Start at `tier = "advisory"`. List at least one GitHub user or team in
   `owners`. A shared Slack channel can be registered with a Tempo maintainer.
   Never add a webhook, API key or private RPC URL.
3. Pick one or more checks. Pin public GitHub projects to full 40-character
   lowercase commit SHAs. Include dependencies as pinned submodules. Keep
   protocol source and scripts in your repository.
4. Run `python3 harness/registry.py` and `python3 -m unittest discover -s harness`
   with Python 3.11 or newer. Open a PR touching only your folder. A Tempo
   maintainer reviews every pin and registers individual contributors in
   `CODEOWNERS` before their next update.

`[forge]` accepts `repo`, `rev`, optional `profile` (defaults to `default`) and
`gas` (defaults to false). Both lanes run `forge test`. With gas enabled, each
also runs `forge snapshot`. Fork tests must use publicly reachable endpoints
configured in the project. Test failures are reported independently of gas changes.

`[script]` accepts `repo`, `rev` and `command`, for example
`command = "forge script script/Deploy.s.sol --broadcast"`. Each lane gets a
fresh node on chain 1337. Its RPC is available as `ETH_RPC_URL`. Use only the
well-known dev accounts and never send funds to them.

`[shadow]` accepts `chain` (`mainnet` or `moderato`) and `contracts` (one to
64 distinct 20-byte hex addresses). Tempo compares recent historical blocks
whose account witness includes one of the addresses. Results are attributed
at block granularity. No coverage and uncaptured reads are inconclusive.
A gas-only change is outside the shadow comparison.

## Interpreting results

| Baseline | Candidate | Verdict |
| --- | --- | --- |
| Pass | Pass | Compatible |
| Pass | Fail | Breaking change |
| Fail | Either | Broken test |

Only a breaking change for a Tempo-approved blocking entry can trigger a
protocol hold. Tempo also requires a separate network-wide shadow replay
for releases, regardless of which protocols have registered.
Contact the Tempo team to review any questionable finding. A broken baseline
for three consecutive nights drops a blocking protocol back to advisory.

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

Require approval for every outside contributor before running CI. Install a
branch ruleset requiring the validation check, fresh Tempo review on every
push, CODEOWNER review, and no direct pushes. Restrict changes to `.github/`,
`CODEOWNERS`, `action.yml` and `harness/` to Tempo maintainers. Reject any PR
changing workflow permissions or runner pools before approving its execution.
Keep all jobs on GitHub-hosted runners with no secrets, OIDC or repository
permissions. The trusted workflow reads manifest data at one commit and GitHub
job conclusions. Never use artifacts or log content to decide a release.
