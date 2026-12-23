#!/usr/bin/env bash
# Print the latest Foundry release image by index digest once its build attestation verifies.
set -euo pipefail

repo=foundry-rs/foundry
tag=$(gh api "repos/$repo/releases/latest" --jq .tag_name)
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Unexpected Foundry release $tag" >&2; exit 1; }
token=$(curl -fsS "https://ghcr.io/token?scope=repository:$repo:pull" | jq -er .token)
digest=$(curl -fsSI -H "Authorization: Bearer $token" -H 'Accept: application/vnd.oci.image.index.v1+json' \
  "https://ghcr.io/v2/$repo/manifests/$tag" | tr -d '\r' | sed -n 's/^docker-content-digest: //Ip')
image=ghcr.io/$repo@$digest
[[ $image =~ ^ghcr\.io/foundry-rs/foundry@sha256:[0-9a-f]{64}$ ]] || { echo "Invalid Forge image $image" >&2; exit 1; }
gh attestation verify "oci://$image" --repo "$repo" --source-ref "refs/tags/$tag" \
  --signer-workflow "$repo/.github/workflows/docker-publish.yml" >/dev/null
echo "$image"
