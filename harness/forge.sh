#!/usr/bin/env bash
# Print the Forge image: the pin in harness/forge.toml, or else the latest Foundry release once
# its build attestation verifies.
set -euo pipefail

repo=foundry-rs/foundry
image=$(sed -n 's/^image = "\(.*\)"$/\1/p' "$(dirname "$0")/forge.toml")
if [[ -z $image ]]; then
  tag=$(gh api "repos/$repo/releases/latest" --jq .tag_name)
  [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Unexpected Foundry release $tag" >&2; exit 1; }
  token=$(curl -fsS "https://ghcr.io/token?scope=repository:$repo:pull" | jq -er .token)
  digest=$(curl -fsSI -H "Authorization: Bearer $token" -H 'Accept: application/vnd.oci.image.index.v1+json' \
    "https://ghcr.io/v2/$repo/manifests/$tag" | tr -d '\r' | sed -n 's/^docker-content-digest: //Ip')
  image=ghcr.io/$repo@$digest
  gh attestation verify "oci://$image" --repo "$repo" --source-ref "refs/tags/$tag" \
    --signer-workflow "$repo/.github/workflows/docker-publish.yml" >/dev/null
fi
[[ $image =~ ^ghcr\.io/foundry-rs/foundry@sha256:[0-9a-f]{64}$ ]] || { echo "Invalid Forge image $image" >&2; exit 1; }
echo "$image"
