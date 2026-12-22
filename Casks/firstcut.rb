# Homebrew cask for Firstcut. `version` and `sha256` below are placeholders:
# `cargo xtask package` fills them in from the zip it has just made, and the release
# workflow copies the result to Kathir-D/homebrew-tap. Do not edit them by hand.
cask "firstcut" do
  version "0.0.0"
  sha256 "REPLACE_WITH_RELEASE_SHA256"

  url "https://github.com/Kathir-D/Firstcut/releases/download/v#{version}/firstcut-#{version}-macos-arm64.zip"
  name "Firstcut"
  desc "Fast, burst-aware photo culler for the keyboard"
  homepage "https://github.com/Kathir-D/Firstcut"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on arch: :arm64
  depends_on macos: :monterey

  app "Firstcut.app"

  # Firstcut is ad-hoc signed and not notarized, so Gatekeeper would make each user approve it
  # by hand at the first launch. Homebrew has verified the SHA-256 before this step runs.
  #
  # `postflight_steps`, not the old `postflight` block: Homebrew deprecated that block, and a
  # cask that Homebrew cannot load stops the whole tap. With `must_succeed: false` a failure
  # only means that the user approves the app once.
  postflight_steps do
    run "/usr/bin/xattr",
        args:         ["-dr", "com.apple.quarantine", "{{appdir}}/Firstcut.app"],
        must_succeed: false
  end

  uninstall quit: "dev.firstcut.app"

  zap trash: [
    "~/Library/Application Support/Firstcut",
    "~/Library/Caches/dev.firstcut.app",
    "~/Library/Preferences/dev.firstcut.app.plist",
    "~/Library/Saved Application State/dev.firstcut.app.savedState",
  ]

  caveats <<~EOS
    Firstcut is ad-hoc signed, not notarized. The install removes the macOS
    quarantine flag for you. If macOS still says Firstcut cannot be opened,
    run this command once:

      xattr -dr com.apple.quarantine /Applications/Firstcut.app
  EOS
end
