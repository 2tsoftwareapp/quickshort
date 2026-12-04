#!/bin/sh
# Audit version and packaging metadata before a release.
# Pre-release mode accepts asset checksum placeholders; strict mode does not.
set -eu

mode=pre-release
case "${1:-}" in
  --pre-release)
    shift
    ;;
  --strict)
    mode=strict
    shift
    ;;
esac

if [ "$#" -gt 1 ]; then
  echo "usage: $0 [--pre-release|--strict] [version]" >&2
  exit 2
fi

root=$(CDPATH='' cd "$(dirname "$0")/.." && pwd)
cd "$root"

crate_version=$(sed -n 's/^version = "\([^"]*\)".*/\1/p' crates/qs-app/Cargo.toml | head -n 1)
version=${1:-$crate_version}

failures=0
pending_count=0

pass() {
  printf 'ok: %s\n' "$1"
}

fail() {
  failures=$((failures + 1))
  printf 'FAIL: %s\n' "$1" >&2
}

pending() {
  pending_count=$((pending_count + 1))
  printf 'pending: %s\n' "$1"
}

pending_or_fail() {
  if [ "$mode" = strict ]; then
    fail "$1"
  else
    pending "$1"
  fi
}

check_eq() {
  if [ "$2" = "$3" ]; then
    pass "$1 is $3"
  else
    fail "$1 is '$2', expected '$3'"
  fi
}

is_hex64() {
  [ "${#1}" -eq 64 ] && printf '%s' "$1" | grep -Eq '^[0-9A-Fa-f]{64}$'
}

if ! printf '%s' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
  echo "invalid release version '$version'" >&2
  exit 2
fi

printf 'release metadata audit: version %s (%s mode)\n' "$version" "$mode"

check_eq "crates/qs-app/Cargo.toml version" "$crate_version" "$version"

lock_version=$(awk '
  $0 == "name = \"qs-app\"" {
    getline
    if ($1 == "version") {
      gsub(/"/, "", $3)
      print $3
      exit
    }
  }
' Cargo.lock)
check_eq "Cargo.lock qs-app version" "$lock_version" "$version"

for file in \
  packaging/winget/quickshort.version.yaml \
  packaging/winget/quickshort.installer.yaml \
  packaging/winget/quickshort.locale.en-US.yaml
do
  actual=$(sed -n 's/^PackageVersion: *//p' "$file" | head -n 1)
  check_eq "$file PackageVersion" "$actual" "$version"
done

if grep -Fq "releases/download/v$version/Quickshort-Windows-Setup.exe" packaging/winget/quickshort.installer.yaml; then
  pass "winget installer URL targets v$version"
else
  fail "winget installer URL does not target v$version"
fi

winget_sha=$(sed -n 's/^ *InstallerSha256: *//p' packaging/winget/quickshort.installer.yaml | head -n 1)
zero64=0000000000000000000000000000000000000000000000000000000000000000
if [ "$winget_sha" = "$zero64" ]; then
  pending_or_fail "winget InstallerSha256 is still a release-time placeholder"
elif is_hex64 "$winget_sha"; then
  pass "winget InstallerSha256 is a SHA-256 value"
else
  fail "winget InstallerSha256 is missing or malformed"
fi

aur_version=$(sed -n 's/^pkgver=//p' packaging/aur/PKGBUILD | head -n 1)
check_eq "AUR pkgver" "$aur_version" "$version"

aur_sha=$(awk -F"'" '/^sha256sums=/{print $2; exit}' packaging/aur/PKGBUILD)
if [ "$aur_sha" = SKIP ]; then
  pending_or_fail "AUR sha256sums is still a release-time placeholder"
elif is_hex64 "$aur_sha"; then
  pass "AUR sha256sums is a SHA-256 value"
else
  fail "AUR sha256sums is missing or malformed"
fi

if grep -Fq "releases/download/v$version/" docs/UAT-WINDOWS.md && ! grep -q 'releases/download/v0\.' docs/UAT-WINDOWS.md; then
  pass "Windows UAT download URL targets v$version"
else
  fail "Windows UAT download URL is stale or missing v$version"
fi

if grep -Fq "git tag -a v$version" LAUNCH.md; then
  pass "launch checklist tags v$version"
else
  fail "launch checklist does not tag v$version"
fi

if grep -Fq "<release version=\"$version\"" packaging/flatpak/com.truongsoftware.quickshort.metainfo.xml; then
  pass "Flatpak metainfo includes v$version"
else
  fail "Flatpak metainfo does not include v$version"
fi

flatpak_commit=$(sed -n 's/^ *commit: *//p' packaging/flatpak/com.truongsoftware.quickshort.yaml | head -n 1)
if printf '%s' "$flatpak_commit" | grep -Eq '^[0-9a-f]{40}$'; then
  pass "Flatpak source pin is a full commit hash"
else
  fail "Flatpak source pin is missing or malformed"
fi

printf 'summary: %s failure(s), %s pending release-time item(s)\n' "$failures" "$pending_count"
[ "$failures" -eq 0 ]
