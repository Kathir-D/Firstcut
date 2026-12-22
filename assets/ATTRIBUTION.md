# Asset attribution

Every icon, font, image or other asset committed under `assets/` must have an
entry here, added in the same commit that adds the asset
(docs/v2-plan.md §4.5: no proprietary assets ever). `cargo xtask ci` checks
this mechanically and fails on any unattributed file.

| Asset | Source | License | Added by |
| --- | --- | --- | --- |
| `crates/firstcut-decode/tests/fixtures/tiny.jpg` | Generated locally with `sips` from macOS's own `MakePDF.app/0blank.jpg` (a blank white 1×1), resampled to 8×8 | (generated test fixture; no rights asserted) | Kathir Dev |
| `fonts/Inter-Regular.ttf` | [Inter](https://rsms.me/inter/) 4.1, `extras/ttf/Inter-Regular.ttf` | SIL Open Font License 1.1 (`fonts/Inter-LICENSE.txt`) | Kathir Dev |
| `fonts/Inter-SemiBold.ttf` | [Inter](https://rsms.me/inter/) 4.1, `extras/ttf/Inter-SemiBold.ttf` | SIL Open Font License 1.1 (`fonts/Inter-LICENSE.txt`) | Kathir Dev |
| `fonts/Inter-LICENSE.txt` | Inter 4.1 release archive, `LICENSE.txt` | SIL Open Font License 1.1 | Kathir Dev |
| `fonts/Lucide-subset.ttf` | [Lucide](https://lucide.dev/) 1.94.0, `font/lucide.ttf` from the [lucide-static package](https://registry.npmjs.org/lucide-static/-/lucide-static-1.94.0.tgz), cut down to the icons the app uses with fontTools. The filled star at U+E900 is Lucide's own star outline, filled | ISC (`fonts/Lucide-LICENSE.txt`) | Kathir Dev |
| `fonts/Lucide-LICENSE.txt` | lucide-static 1.94.0 package, `LICENSE` | ISC | Kathir Dev |
| `branding/firstcut-1024.png`, `firstcut-512.png`, `firstcut-256.png`, `firstcut-128.png` | Firstcut's mark — a burst of five frames fading from outline to a photo, on a cyan-to-pink gradient — rendered from `logo/firstcut-icon.svg` (+ `firstcut-icon-small.svg` for 16/32 px). The four PNGs are the owner's v1 exports (`App/Resources/Assets.xcassets/AppIcon.appiconset/`) copied byte-for-byte, so v2's icon is the v1 icon | GPL-3.0-only, same as the app | Kathir Dev |
| `branding/firstcut.icns` | macOS iconset built from the same v1 exports with `iconutil` (all ten sizes, including the simplified small art) | GPL-3.0-only | Kathir Dev |
| `branding/firstcut.ico` | Windows icon built from the same v1 exports (16/32/64/128/256 px) plus a 48 px LANCZOS scale of the 128 px art | GPL-3.0-only | Kathir Dev |

The UI bundles Inter (D10) so macOS, Windows and Linux draw the same glyphs and
the snapshot tolerance does not have to absorb three system fonts. The icons are
glyphs of the Lucide subset, for the same reason.
