<div align="center">

<img src="assets/branding/firstcut-512.png" alt="Firstcut app icon" width="128" height="128">

# Firstcut

**A fast photo culler for the keyboard. It groups a shoot into bursts, so you compare what belongs together.**

[![Release](https://img.shields.io/github/v/release/Kathir-D/Firstcut?label=release)](https://github.com/Kathir-D/Firstcut/releases/latest)
[![CI](https://github.com/Kathir-D/Firstcut/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Kathir-D/Firstcut/actions/workflows/ci.yml)
[![Homebrew: kathir-d/tap/firstcut](https://img.shields.io/badge/homebrew-kathir--d%2Ftap%2Ffirstcut-FBB040?logo=homebrew&logoColor=white)](#install)
![Platforms](https://img.shields.io/badge/macOS%20%7C%20Windows%20%7C%20Linux-555)
[![License: GPL v3](https://img.shields.io/badge/license-GPLv3-blue.svg)](LICENSE)

</div>

![A photo in the loupe, with the filmstrip of its batch below it](docs/images/loupe.webp)

Open a folder of photos. Firstcut puts them in order and splits them into batches. You rate or
reject each photo with one key. At the end, Finish moves the photos you did not keep out of the way.

- **It does not wait.** The camera's own preview is on screen at once, and the next photos are ready
  before you get to them.
- **It does not change your photos.** Ratings go to a session file and to `.xmp` files beside the
  photos.
- **It is local.** There is no account and no upload.

[Watch the 75-second tour](https://github.com/Kathir-D/Firstcut/blob/pr-media/firstcut-2.mp4)

## Install

### macOS (Apple silicon, macOS 12 or later)

```sh
brew install --cask kathir-d/tap/firstcut
```

To update: `brew update && brew upgrade --cask kathir-d/tap/firstcut`.
To remove: `brew uninstall --cask kathir-d/tap/firstcut`.

Firstcut is ad-hoc signed and not notarized. Homebrew checks the SHA-256, and then the install
removes the macOS quarantine flag, so the app opens without a prompt. If you download the zip from
the [latest release](https://github.com/Kathir-D/Firstcut/releases/latest) by hand, macOS blocks the
first launch. Allow it in **System Settings › Privacy & Security › Open Anyway**.

### Windows and Linux

Get the file for your system from the
[latest release](https://github.com/Kathir-D/Firstcut/releases/latest):

| System | File | Start it |
| --- | --- | --- |
| Windows 10 or later, x64 | `firstcut-…-windows-x64.zip` | Unzip it and open `firstcut.exe`. SmartScreen can show a warning, because the file is not signed. |
| Ubuntu 22.04, Debian 12 or later, x64 | `firstcut-…-linux-x64.deb` | `sudo apt install ./firstcut-…-linux-x64.deb` |
| Other Linux with glibc 2.35 or later, x64 | `firstcut-…-linux-x64.AppImage` | `chmod +x` the file and run it |

> [!NOTE]
> The Windows and Linux builds pass the same automatic tests as the macOS build, but they have had
> much less use by hand. Please [report](https://github.com/Kathir-D/Firstcut/issues) what you find.

If a Linux machine has no Vulkan driver, start Firstcut with `FIRSTCUT_WGPU_BACKEND=gl`.

### From source

```sh
git clone https://github.com/Kathir-D/Firstcut.git && cd Firstcut
cargo run --release -p firstcut
```

[CONTRIBUTING.md](CONTRIBUTING.md) lists what each system needs.

## How it works

1. **Open a folder.** At the first open, choose how to batch and how to rate. Firstcut keeps the
   choice for that folder.
   - **Plays** is for sports: one batch is a play, from the snap to the whistle, with the
     celebration after it.
   - **Bursts** is for everything else: one batch is one burst.
2. **Cull.** Use the arrow keys to move, and one key to rate. In **Stars** mode, photos with 4 stars
   or more are kept, and you can change that limit. In **Keep** mode, each photo is kept or not.
3. **Finish.** Choose what happens to the photos you did not keep: move them to a folder, move them
   to the Trash, delete them, or only mark them. Firstcut lists each file before it does anything,
   and you can undo a move, also after a restart. You cannot undo a permanent delete, so you must
   type `DELETE` first.

| | |
| --- | --- |
| ![The Batches overview, with one cover for each batch](docs/images/batches.webp) | ![Three photos side by side](docs/images/compare.webp) |
| **Batches** (`B`): the whole shoot, one cover for each batch | **Compare** (`C`): two or three photos, with the same zoom |
| ![The list of files that Finish will move](docs/images/finish.webp) | |
| **Finish** (`⌘↩`): every file is listed before it moves | |

Firstcut also has a grid, 100% zoom at the camera's focus point, a histogram, overlays for focus
points and clipping, color labels, undo and redo, and it follows changes in the folder while you
work.

## Keys

On Windows and Linux, use `Ctrl` for `⌘`. You can change every key in **Settings › Keyboard**.

| Key | Action | Key | Action |
| --- | --- | --- | --- |
| `←` `→` | Previous or next photo | `G` / `E` | Grid / loupe |
| `⌘←` `⌘→` | Previous or next batch | `C` | Compare 2, compare 3, back |
| `1`–`5`, `0` | Set stars, clear stars | `B` | Batches overview |
| `⇧1`–`⇧5` | Set stars and go on | `⌘L` | Go to a batch by number |
| `P` / `X` / `U` | Pick / reject / clear | `Z` | 100% zoom |
| `6`–`9` | Color label | `I` / `A` / `J` | Info / focus points / clipping |
| `⌘Z` / `⇧⌘Z` | Undo / redo | `⌘↩` | Finish |

## Files it reads

- **RAW:** Canon, Nikon, Sony, Fujifilm, Panasonic, Olympus, Pentax, DNG and the other formats that
  [raw.pixls.us](https://raw.pixls.us) lists. If a RAW file cannot be developed, Firstcut shows the
  JPEG that the camera put in it.
- **Others:** JPEG, PNG, TIFF and HEIC. On Linux, HEIC needs `heif-convert`, `ffmpeg` or ImageMagick.

Firstcut shows the camera's preview by default. **Settings › Viewer** can develop the sensor data
instead. It writes ratings and labels to `.xmp` files in the format that Lightroom and Capture One
use.

## Speed

Measured on an Apple M1 Pro with 24-megapixel Canon CR3 files:

| Step | Time |
| --- | --- |
| Open a folder of 708 files, until the first photo | 0.24–0.29 s |
| Preview of the next photo while you hold an arrow key | 0.006–0.008 s |
| Sharp preview of one photo, not prepared before | 0.057–0.068 s |
| Full sensor develop | 0.257 s |

In a stress test with 920 photos and 30 key presses each second, no frame was blank. The time from
key to screen was 27 ms (median) and 36 ms (99th percentile). The method and more numbers are in
[docs/v2-plan.md](docs/v2-plan.md) §5.1.

## Known limits

- **Do not open the same folder in two copies of the app.** One copy can crash.
- **Plays** has no measured accuracy yet. If the batches look wrong, use **Bursts**.
- If the app is killed during a Finish, some photos can stay hidden in the app. No file is lost.
- On Linux, **Move to Trash** uses `~/.Trash`, which desktop trash folders do not show.
- There is no build for Intel Macs.

## Automation

`firstcut-cli` runs the same engine without a window, and `firstcut --control <port>` lets a script
drive the real app. The installers contain only the app; build the CLI from source. See
[docs/control-protocol.md](docs/control-protocol.md) and [docs/mcp.md](docs/mcp.md).

## Development

```sh
cargo xtask ci        # format, lints, layers and all tests
cargo xtask smoke     # open a window, paint, exit
cargo xtask package   # build the installer for this system
```

[CONTRIBUTING.md](CONTRIBUTING.md) is the place to start. The design and its decisions are in
[docs/v2-plan.md](docs/v2-plan.md), the releases are in [CHANGELOG.md](CHANGELOG.md), and
[packaging/README.md](packaging/README.md) tells how to make one.

## License

[GPL-3.0-only](LICENSE). The licenses of the libraries, the font and the icons are in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). The photos on this page are frames from a
public-domain film of the National Elk Refuge (U.S. Fish and Wildlife Service).
