#!/usr/bin/env bash
# Cut a release locally: preflight → annotated tag → push (main + tag).
# Usage: ./scripts/release.sh [vX.Y.Z | vX.Y.Z-beta.N]
#        ./scripts/release.sh --sha256sums <directory>  (local checksums only)
# If omitted, reads version from Cargo.toml workspace.
# X.Y.Z → stable channel; X.Y.Z-beta.N → beta channel (GitHub prerelease,
# OSS <prefix>/beta/ only — never touches stable download.json / latest.json).
set -euo pipefail

# Generate checksums for a flat directory of release assets. Local only:
#   ./scripts/release.sh --sha256sums <directory>
# Re-running replaces SHA256SUMS atomically and never hashes the file itself.
generate_sha256sums() (
  set -euo pipefail
  export LC_ALL=C

  dir="$1"
  if [[ ! -d "$dir" ]]; then
    echo "Checksum directory does not exist: $dir" >&2
    exit 1
  fi
  cd "$dir"

  if command -v sha256sum >/dev/null 2>&1; then
    hasher="sha256sum"
  elif command -v shasum >/dev/null 2>&1; then
    hasher="shasum"
  else
    echo "Neither sha256sum nor shasum is available." >&2
    exit 1
  fi

  if [[ -L SHA256SUMS || ( -e SHA256SUMS && ! -f SHA256SUMS ) ]]; then
    echo "Cannot write SHA256SUMS: destination is not a regular file." >&2
    exit 1
  fi

  sums_tmp="$(mktemp ./.SHA256SUMS.XXXXXX)"
  trap 'rm -f -- "$sums_tmp"' EXIT

  shopt -s nullglob dotglob
  count=0
  for file in *; do
    case "$file" in
      SHA256SUMS|.SHA256SUMS.*) continue ;;
    esac
    if [[ -L "$file" ]]; then
      echo "Refusing to checksum symlink: $file" >&2
      exit 1
    fi
    [[ -f "$file" ]] || continue
    case "$file" in
      *$'\n'*|*$'\r'*|*'\'*)
        echo "Unsupported filename in checksum directory." >&2
        exit 1
        ;;
    esac

    if [[ "$hasher" == "sha256sum" ]]; then
      line="$(sha256sum < "$file")"
    else
      line="$(shasum -a 256 < "$file")"
    fi
    hash="${line%% *}"
    if [[ ! "$hash" =~ ^[0-9a-f]{64}$ ]]; then
      echo "Could not compute SHA-256 for: $file" >&2
      exit 1
    fi
    printf '%s  %s\n' "$hash" "$file" >> "$sums_tmp"
    count=$((count + 1))
  done

  if [[ "$count" -eq 0 ]]; then
    echo "No release files found in $dir" >&2
    exit 1
  fi

  chmod 644 "$sums_tmp"
  mv -f -- "$sums_tmp" SHA256SUMS
  echo "==> wrote $dir/SHA256SUMS ($count files)"
)

if [[ "${1:-}" == "--sha256sums" ]]; then
  if [[ $# -ne 2 || -z "$2" ]]; then
    echo "Usage: ./scripts/release.sh --sha256sums <directory>" >&2
    exit 1
  fi
  generate_sha256sums "$2"
  exit 0
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ ! -x "$ROOT/.git/hooks/pre-push" ]]; then
  echo "==> installing git hooks (release pre-push gate)"
  ./scripts/install-git-hooks.sh
fi

version_arg="${1:-}"
workspace_version="$(
  python3 - <<'PY'
from pathlib import Path
import re
text = Path("Cargo.toml").read_text()
m = re.search(r'^version\s*=\s*"([^"]+)"', text, re.M)
print(m.group(1) if m else "")
PY
)"

if [[ -z "$workspace_version" ]]; then
  echo "Could not read workspace version from Cargo.toml" >&2
  exit 1
fi

bash "$ROOT/scripts/check-versions.sh"

if [[ -n "$version_arg" ]]; then
  tag="${version_arg#v}"
  tag="v$tag"
  expected="${tag#v}"
  if [[ "$expected" != "$workspace_version" ]]; then
    echo "Tag $tag does not match Cargo.toml version $workspace_version" >&2
    echo "Bump manifests first (Cargo.toml, desktop/package.json, tauri.conf.json, locks)." >&2
    exit 1
  fi
else
  tag="v$workspace_version"
fi

if [[ "$workspace_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  channel="stable"
elif [[ "$workspace_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-beta\.[0-9]+$ ]]; then
  channel="beta"
else
  echo "Version $workspace_version is neither X.Y.Z (stable) nor X.Y.Z-beta.N (beta)." >&2
  exit 1
fi

if [[ -n "$(git status --porcelain)" ]]; then
  echo "Working tree is dirty. Commit or stash before releasing." >&2
  git status --short >&2
  exit 1
fi

branch="$(git rev-parse --abbrev-ref HEAD)"
if [[ "$branch" != "main" ]]; then
  echo "Refusing to release from branch '$branch' (expected main)." >&2
  exit 1
fi

if git rev-parse "$tag" >/dev/null 2>&1; then
  echo "Tag $tag already exists locally." >&2
  exit 1
fi

echo "==> release $tag (channel: $channel)"
./scripts/check.sh release-preflight

echo "==> creating annotated tag $tag"
git tag -a "$tag" -m "$tag"

echo "==> pushing main + $tag"
git push origin HEAD
git push origin "$tag"

echo "==> done. Watch Release workflow: gh run list --workflow Release --limit 3"
