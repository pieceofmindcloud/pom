#!/usr/bin/env bash
# The last step of a sync: publishes pom-plugin-strata through its GitHub Action "Publish release".
#
#   release.sh [--version X.Y.Z] [--prerelease] [--publish]
#
# Without --publish it only checks and shows what it would do. The version defaults to the latest release's next patch.
set -euo pipefail
export LC_ALL=C
repo=pieceofmindcloud/pom-plugin-strata strata=https://github.com/pieceofmindcloud/Strata.git
version="" prerelease=false publish=false
while (($#)); do
  case "$1" in
    --version) version=$2; shift 2 ;;
    --prerelease) prerelease=true; shift ;;
    --publish) publish=true; shift ;;
    *) sed -n '2,6p' "$0" >&2; exit 2 ;;
  esac
done
latest=$(gh release view -R "$repo" --json tagName -q .tagName)
[[ -n "$version" ]] || version=$(awk -F. '{printf "%d.%d.%d", $1, $2, $3 + 1}' <<<"${latest#v}")
if gh release view "v$version" -R "$repo" >/dev/null 2>&1; then echo "v$version already exists" >&2; exit 1; fi

head=$(git ls-remote "$strata" refs/heads/pom | cut -f1)
echo "latest release: $latest   next: v$version (prerelease: $prerelease)"
echo "Strata pom:     $head"
# RUNTIME.txt of the strata-runtime release holds every runtime's RUNTIME.json: the archives need not be downloaded
notes=$(gh release view strata-runtime -R "$repo" --json body -q .body | tr -d '\r')
stale=0
assets=$(gh release view strata-runtime -R "$repo" --json assets -q '.assets[].name' | tr -d '\r')
for asset in strata-runtime-linux-x86_64.tar.zst strata-runtime-hip-linux-x86_64.tar.zst strata-runtime-macos-aarch64.tar.gz strata-runtime-windows-x86_64.tar.gz; do
  # a publishing that failed half way leaves the description without the archive
  grep -qx "$asset" <<<"$assets" || { echo "  $asset: missing"; stale=1; continue; }
  commit=$(awk -v a="$asset" '$0 == a {on = 1; next} on && /strata_commit/ {gsub(/[",]/, ""); print $2; exit}' <<<"$notes")
  if [[ "$commit" == "$head" ]]; then echo "  $asset: up to date"; else echo "  $asset: at ${commit:-nothing}, not the head of pom"; stale=1; fi
done
((stale == 0)) || { echo 'run "Build Strata runtime" first (step 6)' >&2; exit 1; }
"$publish" || { echo "nothing published: add --publish"; exit 0; }

before=$(gh run list -R "$repo" --workflow release.yml --limit 1 --json databaseId -q '.[0].databaseId')
gh workflow run release.yml -R "$repo" --ref main -f version="$version" -f linux=true -f macos=true -f windows=true \
  -f prerelease="$prerelease" -f build_runtime=false
run=$before
for _ in $(seq 30); do
  run=$(gh run list -R "$repo" --workflow release.yml --limit 1 --json databaseId -q '.[0].databaseId')
  [[ "$run" != "$before" ]] && break
  sleep 2
done
[[ "$run" != "$before" ]] || { echo 'the run did not appear: look at the Actions page' >&2; exit 1; }
# polled, not "gh run watch": that one gives up with exit 1 on a network error, while the run goes on
until [[ "$(gh run view "$run" -R "$repo" --json status -q .status 2>/dev/null || true)" == completed ]]; do sleep 20; done
[[ "$(gh run view "$run" -R "$repo" --json conclusion -q .conclusion)" == success ]] || { gh run view "$run" -R "$repo" --log-failed | tail -40; exit 1; }
gh release view "v$version" -R "$repo" --json url,assets -q '.url, (.assets[].name)'
