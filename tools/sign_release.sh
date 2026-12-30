#!/bin/sh
# Signs a draft release's checksum list with Cinder's release key and adds the signature to the draft. Only the owner can:
# it asks for the key's password. usage: tools/sign_release.sh v0.21.3   (docs/release-signing.md)
set -eu
cd "$(dirname "$0")/.."
tag=${1:?usage: tools/sign_release.sh v0.21.3}
key=${CINDER_KEY:-$HOME/.minisign/cinder.key}
repo=Kryzillo/cinder
# the key copies of Cinder check with: a signature they would refuse must not go out (CINDER_PUB is for a change of key)
pub=${CINDER_PUB:-$(git show "$tag:src/update.rs" | sed -n 's/^const KEY: &str = "\(.*\)";$/\1/p')}
[ -n "$pub" ] || { echo "$tag has no release key in src/update.rs" >&2; exit 1; }
[ "$(gh release view "$tag" --repo $repo --json isDraft --jq .isDraft)" = true ] || { echo "$tag isn't a draft (any more): sign before publishing" >&2; exit 1; }
dir=$(mktemp -d); trap 'rm -rf "$dir"' EXIT
gh release download "$tag" --repo $repo --dir "$dir"
(cd "$dir" && shasum -a 256 -c SHA256SUMS.txt)
[ "$(grep -c "Cinder-${tag#v}-" "$dir/SHA256SUMS.txt")" = "$(wc -l < "$dir/SHA256SUMS.txt" | tr -d ' ')" ] || { echo "SHA256SUMS.txt lists files of another version" >&2; exit 1; }
cat "$dir/SHA256SUMS.txt"
minisign -S -s "$key" -m "$dir/SHA256SUMS.txt" -x "$dir/CHECKSUMS.minisig" -t "Cinder ${tag#v}"
minisign -V -P "$pub" -m "$dir/SHA256SUMS.txt" -x "$dir/CHECKSUMS.minisig"
gh release upload "$tag" "$dir/CHECKSUMS.minisig" --repo $repo --clobber
echo "Signed. The draft can be published now."
