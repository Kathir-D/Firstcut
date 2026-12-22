# Contributing to Firstcut

Thank you for wanting to help. Firstcut is a small project with one rule that matters more than the
rest: **it never modifies a photo, and it never loses a rating**. Anything that touches the session
database, sidecars, or the Finish step needs a test that proves it.

## Before you start

Open an issue for anything bigger than a small fix, so the direction can be agreed first. The plan,
the decisions already made, and what is still open are in [`todo.md`](todo.md); the module contracts
are in [`docs/contracts/`](docs/contracts/).

## Building

```sh
git clone https://github.com/Kathir-D/Firstcut.git && cd Firstcut
cargo run -p firstcut                 # the app
cargo run -p firstcut-cli -- --help   # the same engine without a window
```

`rust-toolchain.toml` selects the Rust version, so you only need `rustup` and these parts:

- **macOS**: the Xcode Command Line Tools. LibRaw is built from source by a crate.
- **Windows**: the MSVC toolchain and the Visual Studio C++ build tools.
- **Linux**: a Vulkan driver (or `FIRSTCUT_WGPU_BACKEND=gl`), `libxkbcommon`, `libwayland-client`
  and `libgl`.

## Checks

These are exactly what CI runs on macOS, Windows and Linux. Run them before you push.

```sh
cargo xtask ci        # format, clippy, the crate layers, the asset list and all tests
cargo xtask smoke     # open a window, paint a few frames, exit
```

Code outside the tests must not panic, and `unsafe` is allowed in one crate only.
[AGENTS.md](AGENTS.md) has the full rules.

## Tests that use real photos

Never commit a photo. Tests that need real files look in `FIRSTCUT_TEST_PHOTOS` and skip themselves
when it is not set:

```sh
FIRSTCUT_TEST_PHOTOS=/path/to/photos FIRSTCUT_ALLOW_PHOTO_TESTS=1 \
  cargo test --workspace -- --include-ignored
```

## Batching changes

Batching changes are judged against a hand-checked answer key in `tests/fixtures/ground-truth/`, not
against the batcher's own output. If you change a threshold, say what you looked at.

## Style

Match the code around you. Comments explain *why*, and the bug a rule exists to prevent, rather than
restating the code. Commit messages say what changed and why, in plain prose.

## License

By contributing you agree that your work is released under the
[GPL-3.0](LICENSE), like the rest of the project.
