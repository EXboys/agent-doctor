# Install Agent Doctor

## Prerequisites

- [GitHub CLI](https://cli.github.com/) (`gh`) for downloading release assets
- Or download files manually from [Releases](https://github.com/EXboys/agent-doctor/releases)

## CLI

Pick the archive that matches your OS and CPU:

| Asset pattern | Platform |
|---------------|----------|
| `agent-doctor-*-macos-arm64.tar.gz` | macOS Apple Silicon |
| `agent-doctor-*-macos-x86_64.tar.gz` | macOS Intel |
| `agent-doctor-*-linux-x86_64.tar.gz` | Linux x86_64 |
| `agent-doctor-*-windows-x86_64.zip` | Windows x86_64 |

### macOS (Apple Silicon)

```bash
gh release download --repo EXboys/agent-doctor --pattern 'agent-doctor-*-macos-arm64.tar.gz'
tar -xzf agent-doctor-*-macos-arm64.tar.gz
chmod +x agent-doctor
sudo mv agent-doctor /usr/local/bin/
agent-doctor doctor
```

### macOS (Intel)

```bash
gh release download --repo EXboys/agent-doctor --pattern 'agent-doctor-*-macos-x86_64.tar.gz'
tar -xzf agent-doctor-*-macos-x86_64.tar.gz
chmod +x agent-doctor
sudo mv agent-doctor /usr/local/bin/
agent-doctor doctor
```

### Linux

```bash
gh release download --repo EXboys/agent-doctor --pattern 'agent-doctor-*-linux-x86_64.tar.gz'
tar -xzf agent-doctor-*-linux-x86_64.tar.gz
chmod +x agent-doctor
sudo mv agent-doctor /usr/local/bin/
agent-doctor doctor
```

### Windows (PowerShell)

```powershell
gh release download --repo EXboys/agent-doctor --pattern "agent-doctor-*-windows-x86_64.zip"
Expand-Archive agent-doctor-*-windows-x86_64.zip -DestinationPath .
Move-Item .\agent-doctor.exe "$env:LOCALAPPDATA\Programs\agent-doctor\"
```

Desktop installers (NSIS `.exe`) build `agent-doctor-cli.exe` with a static VCRuntime (`+crt-static`), so fresh Windows PCs should not need a manual Visual C++ Redistributable install for the bundled CLI. If an older build still shows `VCRUNTIME140.dll` missing, install https://aka.ms/vc14/vc_redist.x64.exe once, or reinstall the latest Agent Doctor.

## Desktop (menubar app)

After a release is published, download the desktop bundle for your platform from the same GitHub release:

- **macOS**: `.dmg`
- **Windows**: `.msi` or `.exe` setup
- **Linux**: `.AppImage` or `.deb` (when built by Tauri)

```bash
# List desktop assets for the latest release
gh release view --repo EXboys/agent-doctor --json assets --jq '.assets[].name'
gh release download --repo EXboys/agent-doctor --pattern '*.dmg'
```

## Verify downloads

Releases built with checksum support include `SHA256SUMS`, containing SHA-256 hashes of the release assets under their exact GitHub asset names. Older releases, including v0.1.102, do not include this file. Download the chosen asset and `SHA256SUMS` from the **same** release tag into a new directory:

```bash
tag=vX.Y.Z   # replace with the actual release tag, e.g. a release that contains SHA256SUMS
asset=agent-doctor-${tag#v}-macos-arm64.tar.gz
gh release download "$tag" --repo EXboys/agent-doctor --pattern "$asset" --pattern SHA256SUMS &&
awk -v f="$asset" '$2 == f { n++; print } END { if (n != 1) exit 1 }' SHA256SUMS > SHA256SUMS.selected &&
if [ "$(uname -s)" = Darwin ]; then
  shasum -a 256 -c SHA256SUMS.selected
else
  sha256sum -c SHA256SUMS.selected
fi
```

If the checksum file or matching entry is missing, or verification fails, do not install the download. On Windows PowerShell, compare `(Get-FileHash .\<file> -Algorithm SHA256).Hash` with the hash on the corresponding line of `SHA256SUMS`.

To generate the file locally for a flat directory of already collected release assets (rerunning replaces the previous file):

```bash
./scripts/release.sh --sha256sums ./release-assets
```

The Release workflow does this automatically after all CLI, desktop, and updater assets have been uploaded, and attaches `SHA256SUMS` to the GitHub release.

## Build from source

```bash
# CLI
cargo install --path cli --locked

# Desktop: bundle CLI into Tauri resources (required for Browser MCP on clean installs)
cd desktop
npm install
npm run bundle:cli
npm run tauri dev
```

`npm run tauri -- build` already runs `scripts/prebuild-cli.sh` via `beforeBuildCommand`, so release `.app` / installers ship `agent-doctor-cli` under `Contents/Resources/` (macOS) or beside the exe (Windows/Linux).

### Browser CDP smoke (Chrome / Edge)

```bash
cargo build --release -p agent-doctor
./target/release/agent-doctor mcp smoke --browser chrome --url https://example.com/
./target/release/agent-doctor mcp smoke --browser edge --url https://example.com/
```

CI runs the same smoke matrix on every PR (see `.github/workflows/ci.yml`).

## Create a release (maintainers)

See **[docs/release.md](./release.md)**. Local fmt/clippy/test must pass **before** any tag reaches GitHub:

```bash
./scripts/install-git-hooks.sh   # once per clone — blocks bare v* tag pushes
# bump version on main, commit, then:
./scripts/release.sh             # preflight → tag → push
```

Release CI still re-runs `fmt` + `clippy` online as a backstop. Do not push `v*` tags without the local gate.

## Homebrew Cask (maintainers)

Homebrew installation is not available yet: the `EXboys/homebrew-tap` repository has not been created. The template and activation steps are in [packaging/homebrew/README.md](../packaging/homebrew/README.md).
