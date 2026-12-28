#!/bin/sh
set -eu

die() {
  printf 'push-release-tag: %s\n' "$*" >&2
  exit 1
}

if [ "$#" -ne 3 ]; then
  printf 'Usage: %s <remote> <tag> <commit-sha>\n' "$0" >&2
  exit 2
fi
origin=$1
tag=$2
sha=$3
ref="refs/tags/${tag}"

git check-ref-format "$ref" || die "invalid tag name: $tag"
target=$(git rev-parse --verify --end-of-options "${sha}^{commit}") ||
  die "target is not a commit: $sha"
[ "$target" = "$sha" ] || die "expected a full commit SHA: $sha"

read_remote_tag() {
  refs=$(git ls-remote --tags -- "$origin" "$ref" "${ref}^{}") || return 1
  printf '%s\n' "$refs" | awk -v ref="$ref" '$2 == ref || $2 == ref "^{}"'
}

verify_remote_tag() {
  # Only annotated tags have both the tag object and its peeled target.
  if ! printf '%s\n' "$1" | awk -v ref="$ref" -v sha="$sha" '
    $2 == ref { tag_count++ }
    $2 == ref "^{}" && $1 == sha { target_count++ }
    END { exit !(tag_count == 1 && target_count == 1) }
  '; then
    die "remote $ref is not an annotated tag for $sha"
  fi
}

remote_tag=$(read_remote_tag) || die "could not query remote $ref"
local_tag=$(git show-ref --hash --verify "$ref" 2>/dev/null) || local_tag=
if [ -n "$local_tag" ]; then
  [ "$(git cat-file -t "$local_tag")" = tag ] &&
    [ "$(git rev-parse --verify "${local_tag}^{commit}")" = "$sha" ] ||
    die "local $ref is not an annotated tag for $sha"
fi

if [ -n "$remote_tag" ]; then
  verify_remote_tag "$remote_tag"
  exit 0
fi

if [ -z "$local_tag" ]; then
  git tag -a -m "Release $tag" -- "$tag" "$sha"
fi
git push --no-follow-tags -- "$origin" "${ref}:${ref}"

remote_tag=$(read_remote_tag) || die "could not verify remote $ref after push"
verify_remote_tag "$remote_tag"
