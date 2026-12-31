# Template only: Homebrew distribution is not enabled yet.
# Replace version and sha256 using the same published release; see README.md.
# The desktop DMG is currently built only for macOS Apple Silicon.
# Intel Macs can use the agent-doctor-<version>-macos-x86_64.tar.gz CLI archive.
cask "agent-doctor" do
  version "REPLACE_WITH_VERSION"
  sha256 "REPLACE_WITH_SHA256"

  url "https://github.com/EXboys/agent-doctor/releases/download/v#{version}/Agent.Doctor_#{version}_aarch64.dmg"
  name "Agent Doctor"
  desc "Manage and diagnose local AI agent runtimes"
  homepage "https://github.com/EXboys/agent-doctor"

  auto_updates true
  depends_on arch: :arm64

  app "Agent Doctor.app"

  uninstall quit: "com.agentdoctor.app"

  zap trash: [
    "~/.agent-doctor",
    "~/Library/Application Support/agent-doctor",
    "~/Library/Application Support/com.agentdoctor.app",
    "~/Library/Caches/agent-doctor",
    "~/Library/Caches/com.agentdoctor.app",
    "~/Library/Logs/com.agentdoctor.app",
    "~/Library/WebKit/com.agentdoctor.app",
  ]
end
