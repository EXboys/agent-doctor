#!/usr/bin/env bash
# Ensure a stable, self-signed local code-signing identity for macOS dev builds.
#
# Ad-hoc signing (`codesign -s -`) changes the CDHash on every rebuild, so macOS
# TCC silently stops honoring Screen Recording and Accessibility grants until
# toggled off/on again. Signing dev bundles with a persistent local identity
# stored in its own keychain keeps those permissions intact across rebuilds.
#
# Usage:
#   macos-local-identity.sh --check   # print identity name if present, else exit 1
#   macos-local-identity.sh --ensure  # create once if missing, then print identity name
#
# Reference: walidboulanouar/freefall `app/scripts/local-identity.sh` (MIT).
set -euo pipefail

IDENTITY_NAME="${AGENT_DOCTOR_LOCAL_SIGN_NAME:-Agent Doctor Local Dev}"
KEYCHAIN_PATH="${AGENT_DOCTOR_LOCAL_KEYCHAIN:-$HOME/Library/Keychains/agent-doctor-dev.keychain-db}"
KEYCHAIN_PASS="agent-doctor-local-dev"

mode="${1:---check}"

find_existing() {
  if [ -f "$KEYCHAIN_PATH" ]; then
    security unlock-keychain -p "$KEYCHAIN_PASS" "$KEYCHAIN_PATH" 2>/dev/null || true
    if security find-identity -v -p codesigning "$KEYCHAIN_PATH" 2>/dev/null | grep -Fq "\"$IDENTITY_NAME\""; then
      printf '%s\n' "$IDENTITY_NAME"
      return 0
    fi
  fi
  if security find-identity -v -p codesigning 2>/dev/null | grep -Fq "\"$IDENTITY_NAME\""; then
    printf '%s\n' "$IDENTITY_NAME"
    return 0
  fi
  return 1
}

if [ "$mode" = "--check" ]; then
  find_existing
  exit $?
fi

if [ "$mode" != "--ensure" ]; then
  echo "usage: $0 [--check|--ensure]" >&2
  exit 64
fi

if find_existing; then
  exit 0
fi

command -v openssl >/dev/null 2>&1 || exit 1
command -v security >/dev/null 2>&1 || exit 1

mkdir -p "$(dirname "$KEYCHAIN_PATH")"
if [ ! -f "$KEYCHAIN_PATH" ]; then
  security create-keychain -p "$KEYCHAIN_PASS" "$KEYCHAIN_PATH"
  security set-keychain-settings -lut 21600 "$KEYCHAIN_PATH" 2>/dev/null || true
fi
security unlock-keychain -p "$KEYCHAIN_PASS" "$KEYCHAIN_PATH"

# Keep the custom keychain on the user's search list so codesign can locate it.
existing_keychains=()
while IFS= read -r line; do
  cleaned="$(printf '%s' "$line" | sed -e 's/^[[:space:]]*"//' -e 's/"[[:space:]]*$//')"
  [ -n "$cleaned" ] && existing_keychains+=("$cleaned")
done < <(security list-keychains -d user)

already_listed=false
for kc in "${existing_keychains[@]:-}"; do
  if [ "$kc" = "$KEYCHAIN_PATH" ]; then
    already_listed=true
    break
  fi
done
if [ "$already_listed" = false ]; then
  security list-keychains -d user -s "${existing_keychains[@]:-}" "$KEYCHAIN_PATH"
fi

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

cat > "$tmpdir/cert.cnf" <<EOF
[ req ]
default_bits       = 2048
distinguished_name = req_dn
x509_extensions    = codesign_ext
prompt             = no

[ req_dn ]
CN = $IDENTITY_NAME

[ codesign_ext ]
basicConstraints       = critical,CA:FALSE
keyUsage               = critical,digitalSignature
extendedKeyUsage       = critical,codeSigning
subjectKeyIdentifier   = hash
EOF

openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout "$tmpdir/key.pem" \
  -out "$tmpdir/cert.pem" \
  -days 3650 \
  -config "$tmpdir/cert.cnf" >/dev/null 2>&1

openssl pkcs12 -export \
  -inkey "$tmpdir/key.pem" \
  -in "$tmpdir/cert.pem" \
  -out "$tmpdir/id.p12" \
  -passout "pass:$KEYCHAIN_PASS" >/dev/null 2>&1

security import "$tmpdir/id.p12" -k "$KEYCHAIN_PATH" -P "$KEYCHAIN_PASS" \
  -T /usr/bin/codesign -T /usr/bin/security >/dev/null

# Allow codesign to access the key without prompting on every rebuild.
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$KEYCHAIN_PASS" "$KEYCHAIN_PATH" >/dev/null 2>&1 || true

# Trust for code signing only (for current user). May fail silently in headless sessions.
security add-trusted-cert -r trustRoot -p codeSign -k "$KEYCHAIN_PATH" "$tmpdir/cert.pem" >/dev/null 2>&1 || true

printf '%s\n' "$IDENTITY_NAME"
