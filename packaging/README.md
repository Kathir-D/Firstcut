# Packaging

`cargo xtask package` builds the release app **on the host it runs on** and wraps it in the
installer that host expects. It never cross-compiles: the 3-OS release workflow runs the same
command on macOS, Windows and Linux and attaches the results to one Release.

```sh
cargo xtask package                       # this OS, workspace version (e.g. 2.0.0)
FIRSTCUT_VERSION=2.1.0 cargo xtask package # another version
```

Every artifact gets a sibling `.sha256` and a `SHA256SUMS-firstcut-<version>-<os>-<arch>` file.
The release workflow uploads the checksums with the installers; nothing is signed by a secret
that lives in this repository.

## Artifacts

| Host | Files |
| --- | --- |
| macOS | `Firstcut.app` inside `firstcut-<version>-macos-<arch>.zip`, plus the filled-in Homebrew cask `firstcut.rb` (Apple silicon only) |
| Windows | `firstcut-<version>-windows-x64.zip` containing `firstcut.exe`, the `.ico`, `LICENSE.txt`, `THIRD-PARTY-NOTICES.md` and `README.md` |
| Linux | `firstcut-<version>-linux-x64.AppImage` when `appimagetool` is installed; `firstcut-<version>-linux-x64.deb` when `dpkg-deb` is installed; otherwise a `.tar.gz` of the AppDir |

`Firstcut.app` carries `NSDocumentsFolderUsageDescription`, `NSDesktopFolderUsageDescription`
and `NSDownloadsFolderUsageDescription`. Without them macOS refuses to show the document-folder
prompt, and the native picker that M5 added cannot grant access to the shoot.

## Signing (optional)

- **macOS**: ad-hoc (`codesign --sign -`) by default, which is enough for a local run. A real
  Developer ID sets `FIRSTCUT_CODESIGN_IDENTITY="Developer ID Application: …"`; notarisation is
  the owner's release step.
- **Windows**: the zip is unsigned unless `FIRSTCUT_SIGNTOOL` (e.g. `signtool.exe`) and
  `FIRSTCUT_SIGN_CERT` are set. Windows shows its one-time SmartScreen warning for an unsigned
  download, which is expected for a v2 build without a certificate.
- **Linux**: AppImage and `.deb` are unsigned; checksums are the integrity record.

## Linux floor

The `.deb` depends on `libc6 (>= 2.35)` (Ubuntu 22.04), plus `libxkbcommon0`,
`libwayland-client0`, `libgl1` and `libvulkan1`. The AppImage bundles the app but not the
graphics driver; an old machine without a Vulkan driver can run it with
`FIRSTCUT_WGPU_BACKEND=gl firstcut` (or the AppImage) and wgpu takes the GL path.

## The cask

`Casks/firstcut.rb` is the only source of the cask. It has a placeholder for the version and one for
the checksum. `cargo xtask package` fills them in from the zip it has just made and writes
`target/package/firstcut.rb`. The release workflow copies that file to
[Kathir-D/homebrew-tap](https://github.com/Kathir-D/homebrew-tap). Do not edit the cask in the tap.

## Make a release

1. Set the new version in `Cargo.toml` (`[workspace.package]`), and run `cargo check` so that
   `Cargo.lock` follows.
2. Add a `## [X.Y.Z] - date` section to `CHANGELOG.md`. The text before its "In detail" part becomes
   the release notes.
3. If the dependencies changed, run `scripts/third-party-notices.sh`.
4. Merge to `main`, and wait until `ci` is green.
5. Push the tag: `git tag vX.Y.Z && git push origin vX.Y.Z`.

`.github/workflows/release.yml` then runs the full CI matrix, builds each installer, publishes one
GitHub Release, and updates the tap. It stops if the tag, `Cargo.toml` and `CHANGELOG.md` do not
agree, and it publishes nothing if one system fails. A tag with a `-`, such as `v2.1.0-beta.1`,
becomes a pre-release and does not go to the tap.

To rehearse without a release: `gh workflow run release.yml`.

The tap step uses the secret `TAP_DEPLOY_KEY`: a deploy key with write access to the tap repository
and nothing else. If that step fails, correct the cause and run the job again. The release stays.
