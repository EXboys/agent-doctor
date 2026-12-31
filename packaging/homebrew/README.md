# Homebrew Cask for Agent Doctor

**Not enabled yet.** `EXboys/homebrew-tap` does not exist. [`agent-doctor.rb`](agent-doctor.rb) is a template for the personal desktop app.

Current releases publish a macOS desktop DMG only for Apple Silicon: `Agent.Doctor_<version>_aarch64.dmg`, containing `Agent Doctor.app`. The team edition is a separate package (`Agent.Doctor.Team_<version>_aarch64.dmg`). Intel Macs can use the CLI archive described in [docs/install.md](../../docs/install.md).

## Enable or update the tap after a release

1. Create the public repository `EXboys/homebrew-tap` once, and clone it.
2. Wait until the Release workflow has succeeded and published `SHA256SUMS`. From the root of this repository, generate a filled-in cask from a stable release:

```bash
tag=vX.Y.Z   # replace with the published stable tag
tap_dir=/path/to/homebrew-tap
version="${tag#v}"
tmp="$(mktemp -d)"
gh release download "$tag" --repo EXboys/agent-doctor \
  --pattern "Agent.Doctor_${version}_aarch64.dmg" --pattern SHA256SUMS --dir "$tmp"
(
  set -euo pipefail
  dmg="Agent.Doctor_${version}_aarch64.dmg"
  awk -v f="$dmg" '$2 == f { n++; print } END { if (n != 1) exit 1 }' "$tmp/SHA256SUMS" > "$tmp/selected"
  (cd "$tmp" && if command -v sha256sum >/dev/null 2>&1; then sha256sum -c selected; else shasum -a 256 -c selected; fi)
  mkdir -p "$tap_dir/Casks"
  ruby -e '
    tag, sums, template, output = ARGV
    abort "Expected a stable vX.Y.Z tag" unless tag =~ /\Av([0-9]+\.[0-9]+\.[0-9]+)\z/
    version = Regexp.last_match(1)
    hash = File.read(sums).split.first
    abort "Invalid SHA-256" unless hash && hash =~ /\A[0-9a-f]{64}\z/
    text = File.read(template)
    text = text.sub("REPLACE_WITH_VERSION", version).sub("REPLACE_WITH_SHA256", hash)
    abort "Unfilled template" if text.include?("REPLACE_WITH_")
    File.write(output, text)
  ' "$tag" "$tmp/selected" packaging/homebrew/agent-doctor.rb "$tap_dir/Casks/agent-doctor.rb"
)
```

3. Review and commit `Casks/agent-doctor.rb` in the tap repository, then push that change to `EXboys/homebrew-tap`. Repeat steps 2–3 for each later release.
4. Once the tap is public, users on Apple Silicon Macs can install with:

```bash
brew install --cask EXboys/tap/agent-doctor
```

The desktop app includes `/Applications/Agent Doctor.app/Contents/Resources/agent-doctor-cli`; run that binary with `doctor` to verify the installation. The cask does not add a separate `agent-doctor` command to PATH.

`brew uninstall --cask agent-doctor` removes the app and keeps user data. `brew uninstall --cask --zap agent-doctor` also removes the listed user data, including data shared with the CLI and team edition (`~/.agent-doctor` and `~/Library/Application Support/agent-doctor`).
