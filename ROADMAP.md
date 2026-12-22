# Roadmap

Firstcut 2.0.0 is the first public release. What it contains is in [CHANGELOG.md](CHANGELOG.md),
and the decisions behind it are in [docs/v2-plan.md](docs/v2-plan.md).

## Next

- Measure and tune Plays. It needs shoots with plays that a person has labelled.
- Make two copies of the app on one folder safe.
- Show all photos again after the app was killed during a Finish.
- Test the packages by hand on Windows and Linux, and the sidecars in Lightroom and Capture One.
- A custom CRX decoder, if the exact-RAW floor (the CRX decode alone is ~0.12 s of the
  current 0.257 s warm develop, and the fused PPG demosaic ~0.094 s) is worth multi-day work.
  It is priced in the plan's §5.
- Installer signing for Windows and notarisation for macOS, when certificates exist.
- Manual batch split/merge and importable presets (`.xmp`, `.lrtemplate`, `.costyle`).
- Sparkle-class desktop updates.

## Not planned

- Web/WASM. v2 is native-only (plan D4).
- A second metadata parser for formats the existing readers already cover.
- Bundled proprietary assets or SF Symbols (plan D10).
