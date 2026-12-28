#!/bin/sh
set -eu

case "${1-}" in
  publish|retry|conflict) scenario=$1 ;;
  *) printf 'Usage: %s {publish|retry|conflict}\n' "$0" >&2; exit 2 ;;
esac

script="$(cd "$(dirname "$0")" && pwd)/push-release-tag.sh"
scratch=$(mktemp -d "${TMPDIR:-/tmp}/oa-release-tag.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
trap 'exit 1' HUP INT TERM

# Ignore checkout and user Git configuration so every push stays in the fixture.
unset $(git rev-parse --local-env-vars)
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_COUNT=0
remote="$scratch/remote.git"
git init -q --bare --template= "$remote"
git init -q --template= "$scratch/local"
cd "$scratch/local"
git config user.name 'Release Test'
git config user.email 'release-test@example.invalid'
git config commit.gpgsign false
git config tag.gpgSign false
git config push.followTags true
git commit -qm release --allow-empty
sha=$(git rev-parse HEAD)
git commit -qm later --allow-empty
other=$(git rev-parse HEAD)
git tag -a v0.1.0 "$sha" -m 'Unrelated release'
tag=v0.2.0
ref="refs/tags/${tag}"

# Count push attempts even when Git would say everything is up to date.
mkdir .git/hooks
cat > .git/hooks/pre-push <<'HOOK'
#!/bin/sh
printf 'push\n' >> .git/pushes
HOOK
chmod +x .git/hooks/pre-push
touch .git/pushes

local_tag() {
  git for-each-ref --format='%(objectname)' "$ref"
}

remote_tags() {
  git --git-dir="$remote" for-each-ref --format='%(objecttype) %(objectname) %(*objectname) %(refname)' refs/tags
}

assert_published() {
  test -n "$(local_tag)"
  test "$(remote_tags)" = "tag $(local_tag) $sha $ref"
}

reject() {
  local_before=$(local_tag)
  remote_before=$(remote_tags)
  cp .git/pushes "$scratch/pushes-before"
  if sh "$script" "$1" "$tag" "$sha"; then
    printf 'Expected release tag publication to fail\n' >&2
    exit 1
  fi
  test "$(local_tag)" = "$local_before"
  test "$(remote_tags)" = "$remote_before"
  cmp .git/pushes "$scratch/pushes-before"
}

case "$scenario" in
  publish)
    # ls-remote patterns also match ref suffixes. Keep that tag out of the release.
    lookalike="archive/$ref"
    lookalike_ref="refs/tags/$lookalike"
    git tag -a "$lookalike" "$other" -m 'Unrelated tag with a matching suffix'
    git push -q --no-follow-tags "$remote" "${lookalike_ref}:${lookalike_ref}"
    before=$(remote_tags)
    : > .git/pushes
    for shell in zsh sh; do
      "$shell" "$script" "$remote" "$tag" "$sha"
      test -n "$(local_tag)"
      test "$(remote_tags)" = "$(printf '%s\ntag %s %s %s\n' "$before" "$(local_tag)" "$sha" "$ref")"
      git --git-dir="$remote" update-ref -d "$ref"
      git update-ref -d "$ref"
    done
    test "$(cat .git/pushes)" = "$(printf 'push\npush')"
    ;;
  retry)
    git tag -a "$tag" "$sha" -m 'Existing release annotation'
    original=$(local_tag)
    sh "$script" "$remote" "$tag" "$sha"
    test "$(local_tag)" = "$original"
    assert_published
    zsh "$script" "$remote" "$tag" "$sha"
    test "$(local_tag)" = "$original"
    assert_published
    git update-ref -d "$ref"
    sh "$script" "$remote" "$tag" "$sha"
    test -z "$(local_tag)"
    test "$(remote_tags)" = "tag $original $sha $ref"
    test "$(cat .git/pushes)" = push
    ;;
  conflict)
    reject "$scratch/missing.git"

    git tag -a "$tag" "$other" -m 'Wrong local target'
    reject "$remote"
    git update-ref -d "$ref"

    git tag -a "$tag" "$other" -m 'Wrong remote target'
    git push -q --no-follow-tags "$remote" "${ref}:${ref}"
    git update-ref -d "$ref"
    reject "$remote"

    # An annotated tag is required even when a lightweight tag matches the commit.
    git --git-dir="$remote" update-ref -d "$ref"
    git tag "$tag" "$sha"
    reject "$remote"
    git push -q --no-follow-tags "$remote" "${ref}:${ref}"
    git update-ref -d "$ref"
    reject "$remote"

    # A matching remote tag does not excuse a conflicting local tag.
    git --git-dir="$remote" update-ref -d "$ref"
    git tag -a "$tag" "$sha" -m 'Correct remote target'
    git push -q --no-follow-tags "$remote" "${ref}:${ref}"
    git update-ref -d "$ref"
    git tag -a "$tag" "$other" -m 'Wrong local target'
    reject "$remote"
    ;;
esac

printf 'Release tag test passed (%s)\n' "$scenario"
