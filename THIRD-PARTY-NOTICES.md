# Third-party notices

Firstcut is released under the [GNU General Public License v3.0](LICENSE). The app statically links
the open-source crates in the table below, each under its own license. The list covers macOS,
Windows and Linux, so one build does not contain all of them. Where a crate is offered under several
licenses, Firstcut uses it under the most permissive one. All crates are used unmodified, and their
source is at the address in the table.

Some parts are not crates of their own:

- [LibRaw](https://www.libraw.org/), compiled in through `rsraw-sys`, is offered under LGPL-2.1 or
  CDDL-1.0. Firstcut uses it under LGPL-2.1.
- [SQLite](https://sqlite.org/), compiled in through `rusqlite`, is in the public domain.
- The [Inter](https://rsms.me/inter/) font is under the SIL Open Font License 1.1
  (`assets/fonts/Inter-LICENSE.txt`).
- The [Lucide](https://lucide.dev/) icons are under the ISC license
  (`assets/fonts/Lucide-LICENSE.txt`).

`scripts/third-party-notices.sh` writes this file. Run it before each release.

| Crate | Version | License | Source |
| --- | --- | --- | --- |
| `accesskit` | 0.25.1 | Apache-2.0 OR MIT | <https://github.com/AccessKit/accesskit> |
| `accesskit_consumer` | 0.39.1 | Apache-2.0 OR MIT | <https://github.com/AccessKit/accesskit> |
| `addr2line` | 0.25.1 | Apache-2.0 OR MIT | <https://github.com/gimli-rs/addr2line> |
| `adler2` | 2.0.1 | 0BSD OR Apache-2.0 OR MIT | <https://github.com/oyvindln/adler2> |
| `adler32` | 1.2.0 | Zlib | <https://github.com/remram44/adler32-rs> |
| `ahash` | 0.8.12 | Apache-2.0 OR MIT | <https://github.com/tkaitchuck/ahash> |
| `aho-corasick` | 1.1.5 | MIT OR Unlicense | <https://github.com/BurntSushi/aho-corasick> |
| `alloc-no-stdlib` | 2.0.4 | BSD-3-Clause | <https://github.com/dropbox/rust-alloc-no-stdlib> |
| `alloc-stdlib` | 0.2.4 | BSD-3-Clause | <https://github.com/dropbox/rust-alloc-no-stdlib> |
| `allocator-api2` | 0.2.21 | Apache-2.0 OR MIT | <https://github.com/zakarumych/allocator-api2> |
| `android-activity` | 0.6.1 | Apache-2.0 OR MIT | <https://github.com/rust-mobile/android-activity> |
| `android-properties` | 0.2.2 | MIT | <https://github.com/miklelappo/android-properties> |
| `android_system_properties` | 0.1.6 | Apache-2.0 OR MIT | <https://github.com/nical/android_system_properties> |
| `anyhow` | 1.0.104 | Apache-2.0 OR MIT | <https://github.com/dtolnay/anyhow> |
| `arboard` | 3.7.0 | Apache-2.0 OR MIT | <https://github.com/1Password/arboard> |
| `arrayvec` | 0.7.8 | Apache-2.0 OR MIT | <https://github.com/bluss/arrayvec> |
| `as-raw-xcb-connection` | 1.0.1 | Apache-2.0 OR MIT | <https://github.com/psychon/as-raw-xcb-connection> |
| `ash` | 0.38.0+1.3.281 | Apache-2.0 OR MIT | <https://github.com/ash-rs/ash> |
| `atomic-waker` | 1.1.2 | Apache-2.0 OR MIT | <https://github.com/smol-rs/atomic-waker> |
| `autocfg` | 1.5.1 | Apache-2.0 OR MIT | <https://github.com/cuviper/autocfg> |
| `backtrace` | 0.3.76 | Apache-2.0 OR MIT | <https://github.com/rust-lang/backtrace-rs> |
| `bindgen` | 0.71.1 | BSD-3-Clause | <https://github.com/rust-lang/rust-bindgen> |
| `bit-set` | 0.10.0 | Apache-2.0 OR MIT | <https://github.com/contain-rs/bit-set> |
| `bit-vec` | 0.9.1 | Apache-2.0 OR MIT | <https://github.com/contain-rs/bit-vec> |
| `bitflags` | 1.3.2 | Apache-2.0 OR MIT | <https://github.com/bitflags/bitflags> |
| `bitflags` | 2.13.2 | Apache-2.0 OR MIT | <https://github.com/bitflags/bitflags> |
| `bitstream-io` | 4.10.0 | Apache-2.0 OR MIT | <https://github.com/tuffy/bitstream-io> |
| `block2` | 0.5.1 | MIT | <https://github.com/madsmtm/objc2> |
| `block2` | 0.6.2 | MIT | <https://github.com/madsmtm/objc2> |
| `brotli-decompressor` | 5.0.3 | BSD-3-Clause OR MIT | <https://github.com/dropbox/rust-brotli-decompressor> |
| `bumpalo` | 3.20.3 | Apache-2.0 OR MIT | <https://github.com/fitzgen/bumpalo> |
| `bytemuck` | 1.25.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/Lokathor/bytemuck> |
| `bytemuck_derive` | 1.12.1 | Apache-2.0 OR MIT OR Zlib | <https://github.com/Lokathor/bytemuck> |
| `byteorder` | 1.5.0 | MIT OR Unlicense | <https://github.com/BurntSushi/byteorder> |
| `byteorder-lite` | 0.1.0 | MIT OR Unlicense | <https://github.com/image-rs/byteorder-lite> |
| `bytes` | 1.12.1 | MIT | <https://github.com/tokio-rs/bytes> |
| `calloop` | 0.13.0 | MIT | <https://github.com/Smithay/calloop> |
| `calloop-wayland-source` | 0.3.0 | MIT | <https://github.com/smithay/calloop-wayland-source> |
| `cc` | 1.9.0 | Apache-2.0 OR MIT | <https://github.com/rust-lang/cc-rs> |
| `cexpr` | 0.6.0 | Apache-2.0 OR MIT | <https://github.com/jethrogb/rust-cexpr> |
| `cfg-if` | 1.0.5 | Apache-2.0 OR MIT | <https://github.com/rust-lang/cfg-if> |
| `cfg_aliases` | 0.2.2 | MIT | <https://github.com/katharostech/cfg_aliases> |
| `cgl` | 0.3.2 | Apache-2.0 OR MIT | <https://github.com/servo/cgl-rs> |
| `chrono` | 0.4.45 | Apache-2.0 OR MIT | <https://github.com/chronotope/chrono> |
| `clang-sys` | 1.9.1 | Apache-2.0 | <https://github.com/KyleMayes/clang-sys> |
| `clipboard-win` | 5.4.1 | BSL-1.0 | <https://github.com/DoumanAsh/clipboard-win> |
| `codespan-reporting` | 0.13.1 | Apache-2.0 | <https://github.com/brendanzab/codespan> |
| `color` | 0.3.3 | Apache-2.0 OR MIT | <https://github.com/linebender/color> |
| `colored` | 2.2.0 | MPL-2.0 | <https://github.com/mackwic/colored> |
| `combine` | 4.6.9 | MIT | <https://github.com/Marwes/combine> |
| `concurrent-queue` | 2.5.0 | Apache-2.0 OR MIT | <https://github.com/smol-rs/concurrent-queue> |
| `core-foundation` | 0.9.4 | Apache-2.0 OR MIT | <https://github.com/servo/core-foundation-rs> |
| `core-foundation-sys` | 0.8.7 | Apache-2.0 OR MIT | <https://github.com/servo/core-foundation-rs> |
| `core-graphics` | 0.23.2 | Apache-2.0 OR MIT | <https://github.com/servo/core-foundation-rs> |
| `core-graphics-types` | 0.1.3 | Apache-2.0 OR MIT | <https://github.com/servo/core-foundation-rs> |
| `crc32fast` | 1.5.2 | Apache-2.0 OR MIT | <https://github.com/srijs/rust-crc32fast> |
| `crossbeam-channel` | 0.5.17 | Apache-2.0 OR MIT | <https://github.com/crossbeam-rs/crossbeam> |
| `crossbeam-deque` | 0.8.8 | Apache-2.0 OR MIT | <https://github.com/crossbeam-rs/crossbeam> |
| `crossbeam-epoch` | 0.9.21 | Apache-2.0 OR MIT | <https://github.com/crossbeam-rs/crossbeam> |
| `crossbeam-utils` | 0.8.23 | Apache-2.0 OR MIT | <https://github.com/crossbeam-rs/crossbeam> |
| `crunchy` | 0.2.4 | MIT | <https://github.com/eira-fransham/crunchy> |
| `cursor-icon` | 1.2.0 | Apache-2.0 OR MIT OR Zlib | <https://github.com/rust-windowing/cursor-icon> |
| `dary_heap` | 0.3.9 | Apache-2.0 OR MIT | <https://github.com/hanmertens/dary_heap> |
| `dify` | 0.8.0 | MIT | <https://github.com/jihchi/dify.git> |
| `dispatch` | 0.2.0 | MIT | <http://github.com/SSheldon/rust-dispatch> |
| `dispatch2` | 0.3.1 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `dlib` | 0.5.3 | MIT | <https://github.com/elinorbgr/dlib> |
| `document-features` | 0.2.12 | Apache-2.0 OR MIT | <https://github.com/slint-ui/document-features> |
| `downcast-rs` | 1.2.1 | Apache-2.0 OR MIT | <https://github.com/marcianx/downcast-rs> |
| `dpi` | 0.1.2 | Apache-2.0 AND MIT | <https://github.com/rust-windowing/winit> |
| `ecolor` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui> |
| `eframe` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui/tree/main/crates/eframe> |
| `egui` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui> |
| `egui-wgpu` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui/tree/main/crates/egui-wgpu> |
| `egui-winit` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui/tree/main/crates/egui-winit> |
| `egui_glow` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui/tree/main/crates/egui_glow> |
| `egui_kittest` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui> |
| `either` | 1.19.0 | Apache-2.0 OR MIT | <https://github.com/rayon-rs/either> |
| `emath` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui/tree/main/crates/emath> |
| `enumn` | 0.1.14 | Apache-2.0 OR MIT | <https://github.com/dtolnay/enumn> |
| `epaint` | 0.37.0 | Apache-2.0 OR MIT | <https://github.com/emilk/egui/tree/main/crates/epaint> |
| `epaint_default_fonts` | 0.37.0 | (Apache-2.0 OR MIT) AND OFL-1.1 AND Ubuntu-font-1.0 | <https://github.com/emilk/egui/tree/main/crates/epaint_default_fonts> |
| `equivalent` | 1.0.3 | Apache-2.0 OR MIT | <https://github.com/indexmap-rs/equivalent> |
| `errno` | 0.3.14 | Apache-2.0 OR MIT | <https://github.com/lambda-fairy/rust-errno> |
| `error-code` | 3.4.0 | BSL-1.0 | <https://github.com/DoumanAsh/error-code> |
| `euclid` | 0.22.14 | Apache-2.0 OR MIT | <https://github.com/servo/euclid> |
| `fallible-iterator` | 0.3.0 | Apache-2.0 OR MIT | <https://github.com/sfackler/rust-fallible-iterator> |
| `fallible-streaming-iterator` | 0.1.9 | Apache-2.0 OR MIT | <https://github.com/sfackler/fallible-streaming-iterator> |
| `fastrand` | 2.5.0 | Apache-2.0 OR MIT | <https://github.com/smol-rs/fastrand> |
| `fax` | 0.2.7 | MIT | <https://github.com/pdf-rs/fax> |
| `fdeflate` | 0.3.7 | Apache-2.0 OR MIT | <https://github.com/image-rs/fdeflate> |
| `fearless_simd` | 0.4.1 | Apache-2.0 OR MIT | <https://github.com/linebender/fearless_simd> |
| `file-id` | 0.2.3 | Apache-2.0 OR MIT | <https://github.com/notify-rs/notify.git> |
| `find-msvc-tools` | 0.1.15 | Apache-2.0 OR MIT | <https://github.com/rust-lang/cc-rs> |
| `fixedbitset` | 0.5.7 | Apache-2.0 OR MIT | <https://github.com/petgraph/fixedbitset> |
| `flate2` | 1.1.10 | Apache-2.0 OR MIT | <https://github.com/rust-lang/flate2-rs> |
| `foldhash` | 0.1.5 | Zlib | <https://github.com/orlp/foldhash> |
| `foldhash` | 0.2.0 | Zlib | <https://github.com/orlp/foldhash> |
| `font-types` | 0.12.7 | Apache-2.0 OR MIT | <https://github.com/googlefonts/fontations> |
| `foreign-types` | 0.5.0 | Apache-2.0 OR MIT | <https://github.com/sfackler/foreign-types> |
| `foreign-types-macros` | 0.2.4 | Apache-2.0 OR MIT | <https://github.com/sfackler/foreign-types> |
| `foreign-types-shared` | 0.3.1 | Apache-2.0 OR MIT | <https://github.com/sfackler/foreign-types> |
| `fs4` | 1.1.0 | Apache-2.0 OR MIT | <https://github.com/al8n/fs4> |
| `fsevent-sys` | 4.1.0 | MIT | <https://github.com/octplane/fsevent-rust/tree/master/fsevent-sys> |
| `futures-core` | 0.3.34 | Apache-2.0 OR MIT | <https://github.com/rust-lang/futures-rs> |
| `futures-task` | 0.3.34 | Apache-2.0 OR MIT | <https://github.com/rust-lang/futures-rs> |
| `futures-util` | 0.3.34 | Apache-2.0 OR MIT | <https://github.com/rust-lang/futures-rs> |
| `gethostname` | 1.1.0 | Apache-2.0 | <https://codeberg.org/swsnr/gethostname.rs.git> |
| `getopts` | 0.2.24 | Apache-2.0 OR MIT | <https://github.com/rust-lang/getopts> |
| `getrandom` | 0.3.4 | Apache-2.0 OR MIT | <https://github.com/rust-random/getrandom> |
| `getrandom` | 0.4.3 | Apache-2.0 OR MIT | <https://github.com/rust-random/getrandom> |
| `gimli` | 0.32.3 | Apache-2.0 OR MIT | <https://github.com/gimli-rs/gimli> |
| `gl_generator` | 0.14.0 | Apache-2.0 | <https://github.com/brendanzab/gl-rs/> |
| `glifo` | 0.3.0 | Apache-2.0 OR MIT | <https://github.com/linebender/vello> |
| `glob` | 0.3.4 | Apache-2.0 OR MIT | <https://github.com/rust-lang/glob> |
| `glow` | 0.17.0 | Apache-2.0 OR MIT OR Zlib | <https://github.com/grovesNL/glow> |
| `glutin` | 0.32.3 | Apache-2.0 | <https://github.com/rust-windowing/glutin> |
| `glutin-winit` | 0.5.0 | MIT | <https://github.com/rust-windowing/glutin> |
| `glutin_egl_sys` | 0.7.1 | Apache-2.0 | <https://github.com/rust-windowing/glutin> |
| `glutin_glx_sys` | 0.6.1 | Apache-2.0 | <https://github.com/rust-windowing/glutin> |
| `glutin_wgl_sys` | 0.6.1 | Apache-2.0 | <https://github.com/rust-windowing/glutin> |
| `gpu-allocator` | 0.28.0 | Apache-2.0 OR MIT | <https://github.com/Traverse-Research/gpu-allocator> |
| `guillotiere` | 0.7.0 | Apache-2.0 OR MIT | <https://github.com/nical/guillotiere> |
| `half` | 2.7.1 | Apache-2.0 OR MIT | <https://github.com/VoidStarKat/half-rs> |
| `harfrust` | 0.12.0 | MIT | <https://github.com/harfbuzz/harfrust> |
| `hashbrown` | 0.15.5 | Apache-2.0 OR MIT | <https://github.com/rust-lang/hashbrown> |
| `hashbrown` | 0.16.1 | Apache-2.0 OR MIT | <https://github.com/rust-lang/hashbrown> |
| `hashbrown` | 0.17.1 | Apache-2.0 OR MIT | <https://github.com/rust-lang/hashbrown> |
| `hashlink` | 0.11.1 | Apache-2.0 OR MIT | <https://github.com/djc/hashlink> |
| `hermit-abi` | 0.5.3 | Apache-2.0 OR MIT | <https://github.com/hermit-os/hermit-rs> |
| `hex` | 0.4.3 | Apache-2.0 OR MIT | <https://github.com/KokaKiwi/rust-hex> |
| `iana-time-zone` | 0.1.65 | Apache-2.0 OR MIT | <https://github.com/strawlab/iana-time-zone> |
| `iana-time-zone-haiku` | 0.1.2 | Apache-2.0 OR MIT | <https://github.com/strawlab/iana-time-zone> |
| `image` | 0.25.10 | Apache-2.0 OR MIT | <https://github.com/image-rs/image> |
| `indexmap` | 2.14.2 | Apache-2.0 OR MIT | <https://github.com/indexmap-rs/indexmap> |
| `inotify` | 0.11.5 | ISC | <https://github.com/hannobraun/inotify-rs> |
| `inotify-sys` | 0.1.8 | ISC | <https://github.com/hannobraun/inotify-sys> |
| `is-docker` | 0.2.0 | MIT | <https://github.com/TheLarkInn/is-docker> |
| `is-wsl` | 0.4.0 | MIT | <https://github.com/TheLarkInn/is-wsl> |
| `itertools` | 0.13.0 | Apache-2.0 OR MIT | <https://github.com/rust-itertools/itertools> |
| `itertools` | 0.14.0 | Apache-2.0 OR MIT | <https://github.com/rust-itertools/itertools> |
| `itertools` | 0.15.0 | Apache-2.0 OR MIT | <https://github.com/rust-itertools/itertools> |
| `itoa` | 1.0.18 | Apache-2.0 OR MIT | <https://github.com/dtolnay/itoa> |
| `jni` | 0.22.4 | Apache-2.0 OR MIT | <https://github.com/jni-rs/jni-rs> |
| `jni-macros` | 0.22.4 | Apache-2.0 OR MIT | <https://github.com/jni-rs/jni-rs> |
| `jni-sys` | 0.3.1 | Apache-2.0 OR MIT | <https://github.com/jni-rs/jni-sys> |
| `jni-sys` | 0.4.1 | Apache-2.0 OR MIT | <https://github.com/jni-rs/jni-sys> |
| `jni-sys-macros` | 0.4.1 | Apache-2.0 OR MIT | <https://github.com/jni-rs/jni-sys> |
| `jobserver` | 0.1.35 | Apache-2.0 OR MIT | <https://github.com/rust-lang/jobserver-rs> |
| `js-sys` | 0.3.106 | Apache-2.0 OR MIT | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/js-sys> |
| `jxl-bitstream` | 1.1.0 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-coding` | 1.0.1 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-color` | 0.11.0 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-frame` | 0.13.3 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-grid` | 0.6.2 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-image` | 0.13.0 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-jbr` | 0.2.1 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-modular` | 0.11.3 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-oxide` | 0.12.6 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-oxide-common` | 1.0.0 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-render` | 0.12.4 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-threadpool` | 1.0.0 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `jxl-vardct` | 0.11.1 | Apache-2.0 OR MIT | <https://github.com/tirr-c/jxl-oxide.git> |
| `keyboard-types` | 0.8.3 | Apache-2.0 OR MIT | <https://github.com/rust-windowing/keyboard-types> |
| `khronos-egl` | 6.0.0 | Apache-2.0 OR MIT | <https://github.com/timothee-haudebourg/khronos-egl> |
| `khronos_api` | 3.1.0 | Apache-2.0 | <https://github.com/brendanzab/gl-rs/> |
| `kittest` | 0.5.0 | Apache-2.0 OR MIT | <https://github.com/rerun-io/kittest> |
| `kqueue` | 1.2.1 | MIT | <https://gitlab.com/rust-kqueue/rust-kqueue> |
| `kqueue-sys` | 1.1.2 | MIT | <https://gitlab.com/rust-kqueue/rust-kqueue-sys> |
| `kurbo` | 0.13.1 | Apache-2.0 OR MIT | <https://github.com/linebender/kurbo> |
| `lazy_static` | 1.5.1 | Apache-2.0 OR MIT | <https://github.com/rust-lang-nursery/lazy-static.rs> |
| `libc` | 0.2.191 | Apache-2.0 OR MIT | <https://github.com/rust-lang/libc> |
| `libflate` | 2.3.2 | MIT | <https://github.com/sile/libflate> |
| `libflate_lz77` | 2.3.0 | MIT | <https://github.com/sile/libflate> |
| `libloading` | 0.8.9 | ISC | <https://github.com/nagisa/rust_libloading/> |
| `libm` | 0.2.16 | MIT | <https://github.com/rust-lang/compiler-builtins> |
| `libredox` | 0.1.25 | MIT | <https://gitlab.redox-os.org/redox-os/libredox.git> |
| `libsqlite3-sys` | 0.36.0 | MIT | <https://github.com/rusqlite/rusqlite> |
| `linebender_resource_handle` | 0.1.1 | Apache-2.0 OR MIT | <https://github.com/linebender/raw_resource_handle> |
| `linux-raw-sys` | 0.12.1 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT | <https://github.com/sunfishcode/linux-raw-sys> |
| `linux-raw-sys` | 0.4.15 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT | <https://github.com/sunfishcode/linux-raw-sys> |
| `litrs` | 1.0.1 | Apache-2.0 OR MIT | <https://github.com/LukasKalbertodt/litrs> |
| `lock_api` | 0.4.14 | Apache-2.0 OR MIT | <https://github.com/Amanieu/parking_lot> |
| `log` | 0.4.34 | Apache-2.0 OR MIT | <https://github.com/rust-lang/log> |
| `md5` | 0.8.1 | Apache-2.0 OR MIT | <https://github.com/stainless-steel/md5> |
| `memchr` | 2.8.3 | MIT OR Unlicense | <https://github.com/BurntSushi/memchr> |
| `memmap2` | 0.9.11 | Apache-2.0 OR MIT | <https://github.com/RazrFalcon/memmap2-rs> |
| `minimal-lexical` | 0.2.1 | Apache-2.0 OR MIT | <https://github.com/Alexhuszagh/minimal-lexical> |
| `miniz_oxide` | 0.8.9 | Apache-2.0 OR MIT OR Zlib | <https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide> |
| `miniz_oxide` | 0.9.1 | Apache-2.0 OR MIT OR Zlib | <https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide> |
| `mio` | 1.2.4 | MIT | <https://github.com/tokio-rs/mio> |
| `moxcms` | 0.8.1 | Apache-2.0 OR BSD-3-Clause | <https://github.com/awxkee/moxcms.git> |
| `muda` | 0.22.3 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/muda> |
| `multiversion` | 0.8.1 | Apache-2.0 OR MIT | <https://github.com/calebzulawski/multiversion> |
| `multiversion-macros` | 0.8.1 | Apache-2.0 OR MIT | <https://github.com/calebzulawski/multiversion> |
| `naga` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `naga-types` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `ndk` | 0.9.0 | Apache-2.0 OR MIT | <https://github.com/rust-mobile/ndk> |
| `ndk-context` | 0.1.1 | Apache-2.0 OR MIT | <https://github.com/rust-windowing/android-ndk-rs> |
| `ndk-sys` | 0.6.0+11769913 | Apache-2.0 OR MIT | <https://github.com/rust-mobile/ndk> |
| `nix` | 0.30.1 | MIT | <https://github.com/nix-rust/nix> |
| `no_std_io2` | 0.9.4 | Apache-2.0 OR MIT | <https://github.com/wcampbell0x2a/no-std-io2> |
| `nohash-hasher` | 0.2.0 | Apache-2.0 OR MIT | <https://github.com/paritytech/nohash-hasher> |
| `nom` | 7.1.3 | MIT | <https://github.com/Geal/nom> |
| `nom` | 8.0.0 | MIT | <https://github.com/rust-bakery/nom> |
| `notify` | 8.2.0 | CC0-1.0 | <https://github.com/notify-rs/notify.git> |
| `notify-types` | 2.1.0 | Apache-2.0 OR MIT | <https://github.com/notify-rs/notify.git> |
| `ntapi` | 0.4.3 | Apache-2.0 OR MIT | <https://github.com/MSxDOS/ntapi> |
| `num` | 0.4.3 | Apache-2.0 OR MIT | <https://github.com/rust-num/num> |
| `num-bigint` | 0.4.8 | Apache-2.0 OR MIT | <https://github.com/rust-num/num-bigint> |
| `num-complex` | 0.4.6 | Apache-2.0 OR MIT | <https://github.com/rust-num/num-complex> |
| `num-integer` | 0.1.47 | Apache-2.0 OR MIT | <https://github.com/rust-num/num-integer> |
| `num-iter` | 0.1.46 | Apache-2.0 OR MIT | <https://github.com/rust-num/num-iter> |
| `num-rational` | 0.4.2 | Apache-2.0 OR MIT | <https://github.com/rust-num/num-rational> |
| `num-traits` | 0.2.19 | Apache-2.0 OR MIT | <https://github.com/rust-num/num-traits> |
| `num_enum` | 0.7.6 | Apache-2.0 OR BSD-3-Clause OR MIT | <https://github.com/illicitonion/num_enum> |
| `num_enum_derive` | 0.7.6 | Apache-2.0 OR BSD-3-Clause OR MIT | <https://github.com/illicitonion/num_enum> |
| `objc-sys` | 0.3.5 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2` | 0.5.3 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2` | 0.6.5 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-app-kit` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-app-kit` | 0.3.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `objc2-cloud-kit` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-contacts` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-core-data` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-core-foundation` | 0.3.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `objc2-core-graphics` | 0.3.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `objc2-core-image` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-core-location` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-encode` | 4.1.0 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-foundation` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-foundation` | 0.3.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-io-kit` | 0.3.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `objc2-io-surface` | 0.3.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `objc2-link-presentation` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-metal` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-metal` | 0.3.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `objc2-quartz-core` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-quartz-core` | 0.3.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `objc2-symbols` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-ui-kit` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-ui-kit` | 0.3.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/madsmtm/objc2> |
| `objc2-uniform-type-identifiers` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `objc2-user-notifications` | 0.2.2 | MIT | <https://github.com/madsmtm/objc2> |
| `object` | 0.37.3 | Apache-2.0 OR MIT | <https://github.com/gimli-rs/object> |
| `once_cell` | 1.21.4 | Apache-2.0 OR MIT | <https://github.com/matklad/once_cell> |
| `open` | 5.4.4 | MIT | <https://github.com/Byron/open-rs> |
| `orbclient` | 0.3.55 | MIT | <https://gitlab.redox-os.org/redox-os/orbclient> |
| `ordered-float` | 5.5.0 | MIT | <https://github.com/reem/rust-ordered-float> |
| `os_pipe` | 1.2.3 | MIT | <https://github.com/oconnor663/os_pipe.rs> |
| `parking_lot` | 0.12.5 | Apache-2.0 OR MIT | <https://github.com/Amanieu/parking_lot> |
| `parking_lot_core` | 0.9.12 | Apache-2.0 OR MIT | <https://github.com/Amanieu/parking_lot> |
| `peniko` | 0.6.1 | Apache-2.0 OR MIT | <https://github.com/linebender/peniko> |
| `percent-encoding` | 2.3.2 | Apache-2.0 OR MIT | <https://github.com/servo/rust-url/> |
| `petgraph` | 0.8.3 | Apache-2.0 OR MIT | <https://github.com/petgraph/petgraph> |
| `pin-project` | 1.1.13 | Apache-2.0 OR MIT | <https://github.com/taiki-e/pin-project> |
| `pin-project-internal` | 1.1.13 | Apache-2.0 OR MIT | <https://github.com/taiki-e/pin-project> |
| `pin-project-lite` | 0.2.17 | Apache-2.0 OR MIT | <https://github.com/taiki-e/pin-project-lite> |
| `pkg-config` | 0.3.34 | Apache-2.0 OR MIT | <https://github.com/rust-lang/pkg-config-rs> |
| `plain` | 0.2.3 | Apache-2.0 OR MIT | <https://github.com/randomites/plain> |
| `png` | 0.18.1 | Apache-2.0 OR MIT | <https://github.com/image-rs/image-png> |
| `polling` | 3.11.0 | Apache-2.0 OR MIT | <https://github.com/smol-rs/polling> |
| `pollster` | 0.4.0 | Apache-2.0 OR MIT | <https://github.com/zesterer/pollster> |
| `pollster` | 1.0.1 | Apache-2.0 OR MIT | <https://github.com/zesterer/pollster> |
| `polycool` | 0.4.0 | Apache-2.0 OR MIT | <https://github.com/linebender/kurbo> |
| `portable-atomic` | 1.15.0 | Apache-2.0 OR MIT | <https://github.com/taiki-e/portable-atomic> |
| `portable-atomic-util` | 0.2.8 | Apache-2.0 OR MIT | <https://github.com/taiki-e/portable-atomic-util> |
| `presser` | 0.3.1 | Apache-2.0 OR MIT | <https://github.com/EmbarkStudios/presser> |
| `proc-macro-crate` | 3.5.0 | Apache-2.0 OR MIT | <https://github.com/bkchr/proc-macro-crate> |
| `proc-macro2` | 1.0.107 | Apache-2.0 OR MIT | <https://github.com/dtolnay/proc-macro2> |
| `profiling` | 1.0.18 | Apache-2.0 OR MIT | <https://github.com/aclysma/profiling> |
| `pxfm` | 0.1.30 | Apache-2.0 OR BSD-3-Clause | <https://github.com/awxkee/pxfm> |
| `quick-error` | 2.0.1 | Apache-2.0 OR MIT | <http://github.com/tailhook/quick-error> |
| `quick-xml` | 0.41.0 | MIT | <https://github.com/tafia/quick-xml> |
| `quote` | 1.0.47 | Apache-2.0 OR MIT | <https://github.com/dtolnay/quote> |
| `r-efi` | 5.3.0 | Apache-2.0 OR LGPL-2.1-or-later OR MIT | <https://github.com/r-efi/r-efi> |
| `r-efi` | 6.0.0 | Apache-2.0 OR LGPL-2.1-or-later OR MIT | <https://github.com/r-efi/r-efi> |
| `range-alloc` | 0.1.5 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/range-alloc> |
| `raw-window-handle` | 0.6.2 | Apache-2.0 OR MIT OR Zlib | <https://github.com/rust-windowing/raw-window-handle> |
| `raw-window-metal` | 1.1.0 | Apache-2.0 OR MIT | <https://github.com/rust-windowing/raw-window-metal> |
| `rawler` | 0.8.0 | LGPL-2.1 | <https://github.com/dnglab/dnglab> |
| `rayon` | 1.12.0 | Apache-2.0 OR MIT | <https://github.com/rayon-rs/rayon> |
| `rayon-core` | 1.13.0 | Apache-2.0 OR MIT | <https://github.com/rayon-rs/rayon> |
| `read-fonts` | 0.41.0 | Apache-2.0 OR MIT | <https://github.com/googlefonts/fontations> |
| `redox_syscall` | 0.4.1 | MIT | <https://gitlab.redox-os.org/redox-os/syscall> |
| `redox_syscall` | 0.5.18 | MIT | <https://gitlab.redox-os.org/redox-os/syscall> |
| `redox_syscall` | 0.9.5 | MIT | <https://gitlab.redox-os.org/redox-os/kernel> |
| `regex` | 1.13.1 | Apache-2.0 OR MIT | <https://github.com/rust-lang/regex> |
| `regex-automata` | 0.4.18 | Apache-2.0 OR MIT | <https://github.com/rust-lang/regex> |
| `regex-syntax` | 0.8.11 | Apache-2.0 OR MIT | <https://github.com/rust-lang/regex> |
| `renderdoc-sys` | 1.1.0 | Apache-2.0 OR MIT | <https://github.com/ebkalderon/renderdoc-rs> |
| `rfd` | 0.17.2 | MIT | <https://github.com/PolyMeilex/rfd> |
| `rle-decode-fast` | 1.0.3 | Apache-2.0 OR MIT | <https://github.com/WanzenBug/rle-decode-helper> |
| `rsqlite-vfs` | 0.1.1 | MIT | <https://crates.io/crates/rsqlite-vfs> |
| `rsraw` | 0.1.1 | MIT | <https://github.com/hexilee/rsraw> |
| `rsraw-sys` | 0.1.1 | MIT | <https://github.com/hexilee/rsraw> |
| `rusqlite` | 0.38.0 | MIT | <https://github.com/rusqlite/rusqlite> |
| `rustc-demangle` | 0.1.28 | Apache-2.0 OR MIT | <https://github.com/rust-lang/rustc-demangle> |
| `rustc-hash` | 1.1.0 | Apache-2.0 OR MIT | <https://github.com/rust-lang-nursery/rustc-hash> |
| `rustc-hash` | 2.1.3 | Apache-2.0 OR MIT | <https://github.com/rust-lang/rustc-hash> |
| `rustc_version` | 0.4.1 | Apache-2.0 OR MIT | <https://github.com/djc/rustc-version-rs> |
| `rustix` | 0.38.44 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT | <https://github.com/bytecodealliance/rustix> |
| `rustix` | 1.1.5 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT | <https://github.com/bytecodealliance/rustix> |
| `rustversion` | 1.0.23 | Apache-2.0 OR MIT | <https://github.com/dtolnay/rustversion> |
| `same-file` | 1.0.6 | MIT OR Unlicense | <https://github.com/BurntSushi/same-file> |
| `scoped-tls` | 1.0.1 | Apache-2.0 OR MIT | <https://github.com/alexcrichton/scoped-tls> |
| `scopeguard` | 1.2.0 | Apache-2.0 OR MIT | <https://github.com/bluss/scopeguard> |
| `self_cell` | 1.3.0 | Apache-2.0 OR GPL-2.0 | <https://github.com/Voultapher/self_cell> |
| `semver` | 1.0.28 | Apache-2.0 OR MIT | <https://github.com/dtolnay/semver> |
| `send_wrapper` | 0.6.0 | Apache-2.0 OR MIT | <https://github.com/thk1/send_wrapper> |
| `serde` | 1.0.229 | Apache-2.0 OR MIT | <https://github.com/serde-rs/serde> |
| `serde_core` | 1.0.229 | Apache-2.0 OR MIT | <https://github.com/serde-rs/serde> |
| `serde_derive` | 1.0.229 | Apache-2.0 OR MIT | <https://github.com/serde-rs/serde> |
| `serde_json` | 1.0.154 | Apache-2.0 OR MIT | <https://github.com/serde-rs/json> |
| `serde_spanned` | 0.6.9 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `serde_spanned` | 1.1.2 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `shlex` | 1.3.0 | Apache-2.0 OR MIT | <https://github.com/comex/rust-shlex> |
| `shlex` | 2.0.1 | Apache-2.0 OR MIT | <https://github.com/comex/rust-shlex> |
| `simd-adler32` | 0.3.10 | MIT | <https://github.com/mcountryman/simd-adler32> |
| `simd_cesu8` | 1.2.0 | Apache-2.0 OR MIT | <https://github.com/seancroach/simd_cesu8> |
| `simdutf8` | 0.1.5 | Apache-2.0 OR MIT | <https://github.com/rusticstuff/simdutf8> |
| `skrifa` | 0.44.0 | Apache-2.0 OR MIT | <https://github.com/googlefonts/fontations> |
| `slab` | 0.4.12 | MIT | <https://github.com/tokio-rs/slab> |
| `slotmap` | 1.1.1 | Zlib | <https://github.com/orlp/slotmap> |
| `smallvec` | 1.16.3 | Apache-2.0 OR MIT | <https://github.com/servo/rust-smallvec> |
| `smithay-client-toolkit` | 0.19.2 | MIT | <https://github.com/smithay/client-toolkit> |
| `smol_str` | 0.2.2 | Apache-2.0 OR MIT | <https://github.com/rust-analyzer/smol_str> |
| `spirv` | 0.4.0+sdk-1.4.341.0 | Apache-2.0 | <https://github.com/gfx-rs/rspirv> |
| `sqlite-wasm-rs` | 0.5.5 | MIT | <https://github.com/Spxg/sqlite-wasm-rs> |
| `static_assertions` | 1.1.0 | Apache-2.0 OR MIT | <https://github.com/nvzqz/static-assertions-rs> |
| `syn` | 2.0.119 | Apache-2.0 OR MIT | <https://github.com/dtolnay/syn> |
| `syn` | 3.0.9 | Apache-2.0 OR MIT | <https://github.com/dtolnay/syn> |
| `sysinfo` | 0.40.5 | MIT | <https://github.com/GuillaumeGomez/sysinfo> |
| `target-features` | 0.1.6 | Apache-2.0 OR MIT | <https://github.com/calebzulawski/target-features> |
| `tempfile` | 3.27.0 | Apache-2.0 OR MIT | <https://github.com/Stebalien/tempfile> |
| `termcolor` | 1.4.1 | MIT OR Unlicense | <https://github.com/BurntSushi/termcolor> |
| `thiserror` | 1.0.69 | Apache-2.0 OR MIT | <https://github.com/dtolnay/thiserror> |
| `thiserror` | 2.0.21 | Apache-2.0 OR MIT | <https://github.com/dtolnay/thiserror> |
| `thiserror-impl` | 1.0.69 | Apache-2.0 OR MIT | <https://github.com/dtolnay/thiserror> |
| `thiserror-impl` | 2.0.21 | Apache-2.0 OR MIT | <https://github.com/dtolnay/thiserror> |
| `tiff` | 0.11.3 | MIT | <https://github.com/image-rs/image-tiff> |
| `tokio` | 1.53.3 | MIT | <https://github.com/tokio-rs/tokio> |
| `toml` | 0.8.23 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `toml` | 1.1.8+spec-1.1.0 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `toml_datetime` | 0.6.11 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `toml_datetime` | 1.1.2+spec-1.1.0 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `toml_edit` | 0.22.27 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `toml_edit` | 0.25.17+spec-1.1.0 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `toml_parser` | 1.1.5+spec-1.1.0 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `toml_write` | 0.1.2 | Apache-2.0 OR MIT | <https://github.com/toml-rs/toml> |
| `tracing` | 0.1.44 | MIT | <https://github.com/tokio-rs/tracing> |
| `tracing-attributes` | 0.1.31 | MIT | <https://github.com/tokio-rs/tracing> |
| `tracing-core` | 0.1.36 | MIT | <https://github.com/tokio-rs/tracing> |
| `trash` | 5.2.9 | MIT | <https://github.com/ArturKovacs/trash> |
| `tree_magic_mini` | 3.2.2 | MIT | <https://github.com/mbrubeck/tree_magic/> |
| `type-map` | 0.5.1 | Apache-2.0 OR MIT | <https://github.com/kardeiz/type-map> |
| `unicode-general-category` | 1.1.0 | Apache-2.0 | <https://github.com/yeslogic/unicode-general-category> |
| `unicode-ident` | 1.0.27 | (Apache-2.0 OR MIT) AND Unicode-3.0 | <https://github.com/dtolnay/unicode-ident> |
| `unicode-properties` | 0.1.4 | Apache-2.0 OR MIT | <https://github.com/unicode-rs/unicode-properties> |
| `unicode-segmentation` | 1.13.3 | Apache-2.0 OR MIT | <https://github.com/unicode-rs/unicode-segmentation> |
| `unicode-width` | 0.2.2 | Apache-2.0 OR MIT | <https://github.com/unicode-rs/unicode-width> |
| `urlencoding` | 2.1.3 | MIT | <https://github.com/kornelski/rust_urlencoding> |
| `uuid` | 1.28.0 | Apache-2.0 OR MIT | <https://github.com/uuid-rs/uuid> |
| `vcpkg` | 0.2.15 | Apache-2.0 OR MIT | <https://github.com/mcgoo/vcpkg-rs> |
| `vello_common` | 0.2.0 | Apache-2.0 OR MIT | <https://github.com/linebender/vello> |
| `vello_cpu` | 0.2.0 | Apache-2.0 OR MIT | <https://github.com/linebender/vello> |
| `version_check` | 0.9.5 | Apache-2.0 OR MIT | <https://github.com/SergioBenitez/version_check> |
| `walkdir` | 2.5.0 | MIT OR Unlicense | <https://github.com/BurntSushi/walkdir> |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT | <https://github.com/bytecodealliance/wasi> |
| `wasip2` | 1.0.4+wasi-0.2.12 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT | <https://github.com/bytecodealliance/wasi-rs> |
| `wasm-bindgen` | 0.2.129 | Apache-2.0 OR MIT | <https://github.com/wasm-bindgen/wasm-bindgen> |
| `wasm-bindgen-futures` | 0.4.79 | Apache-2.0 OR MIT | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/futures> |
| `wasm-bindgen-macro` | 0.2.129 | Apache-2.0 OR MIT | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/macro> |
| `wasm-bindgen-macro-support` | 0.2.129 | Apache-2.0 OR MIT | <https://github.com/wasm-bindgen/wasm-bindgen/tree/main/crates/macro-support> |
| `wasm-bindgen-shared` | 0.2.129 | Apache-2.0 OR MIT | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/shared> |
| `wayland-backend` | 0.3.17 | MIT | <https://github.com/smithay/wayland-rs> |
| `wayland-client` | 0.31.15 | MIT | <https://github.com/smithay/wayland-rs> |
| `wayland-csd-frame` | 0.3.0 | MIT | <https://github.com/rust-windowing/wayland-csd-frame> |
| `wayland-cursor` | 0.31.14 | MIT | <https://github.com/smithay/wayland-rs> |
| `wayland-protocols` | 0.32.13 | MIT | <https://github.com/smithay/wayland-rs> |
| `wayland-protocols-plasma` | 0.3.12 | MIT | <https://github.com/smithay/wayland-rs> |
| `wayland-protocols-wlr` | 0.3.12 | MIT | <https://github.com/smithay/wayland-rs> |
| `wayland-scanner` | 0.31.11 | MIT | <https://github.com/smithay/wayland-rs> |
| `wayland-sys` | 0.31.11 | MIT | <https://github.com/smithay/wayland-rs> |
| `web-sys` | 0.3.106 | Apache-2.0 OR MIT | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/web-sys> |
| `web-time` | 1.1.0 | Apache-2.0 OR MIT | <https://github.com/daxpedda/web-time> |
| `weezl` | 0.1.12 | Apache-2.0 OR MIT | <https://github.com/image-rs/weezl> |
| `wgpu` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core-deps-apple` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core-deps-emscripten` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core-deps-wasm` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core-deps-windows-linux-android` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `wgpu-hal` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `wgpu-naga-bridge` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `wgpu-types` | 30.0.1 | Apache-2.0 OR MIT | <https://github.com/gfx-rs/wgpu> |
| `winapi` | 0.3.9 | Apache-2.0 OR MIT | <https://github.com/retep998/winapi-rs> |
| `winapi-i686-pc-windows-gnu` | 0.4.0 | Apache-2.0 OR MIT | <https://github.com/retep998/winapi-rs> |
| `winapi-util` | 0.1.11 | MIT OR Unlicense | <https://github.com/BurntSushi/winapi-util> |
| `winapi-x86_64-pc-windows-gnu` | 0.4.0 | Apache-2.0 OR MIT | <https://github.com/retep998/winapi-rs> |
| `windows` | 0.62.2 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-collections` | 0.3.2 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-core` | 0.62.2 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-future` | 0.3.2 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-implement` | 0.60.2 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-interface` | 0.59.3 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-link` | 0.2.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-numerics` | 0.3.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-result` | 0.4.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-strings` | 0.5.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | 0.52.0 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | 0.59.0 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | 0.60.2 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | 0.61.2 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-targets` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-targets` | 0.53.5 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows-threading` | 0.2.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_gnullvm` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_gnullvm` | 0.53.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_msvc` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_msvc` | 0.53.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnu` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnu` | 0.53.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnullvm` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnullvm` | 0.53.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_i686_msvc` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_i686_msvc` | 0.53.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnu` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnu` | 0.53.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnullvm` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnullvm` | 0.53.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_msvc` | 0.52.6 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_msvc` | 0.53.1 | Apache-2.0 OR MIT | <https://github.com/microsoft/windows-rs> |
| `winit` | 0.30.13 | Apache-2.0 | <https://github.com/rust-windowing/winit> |
| `winnow` | 0.7.15 | MIT | <https://github.com/winnow-rs/winnow> |
| `winnow` | 1.0.4 | MIT | <https://github.com/winnow-rs/winnow> |
| `wit-bindgen` | 0.57.1 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT | <https://github.com/bytecodealliance/wit-bindgen> |
| `wl-clipboard-rs` | 0.9.4 | Apache-2.0 OR MIT | <https://github.com/YaLTeR/wl-clipboard-rs> |
| `x11-dl` | 2.21.0 | MIT | <https://github.com/AltF02/x11-rs.git> |
| `x11rb` | 0.13.2 | Apache-2.0 OR MIT | <https://github.com/psychon/x11rb> |
| `x11rb-protocol` | 0.13.2 | Apache-2.0 OR MIT | <https://github.com/psychon/x11rb> |
| `xcursor` | 0.3.11 | MIT | <https://github.com/esposm03/xcursor-rs> |
| `xkbcommon-dl` | 0.4.2 | MIT | <https://github.com/rust-windowing/xkbcommon-dl> |
| `xkeysym` | 0.2.1 | Apache-2.0 OR MIT OR Zlib | <https://github.com/notgull/xkeysym> |
| `xml-rs` | 0.8.29 | MIT | <https://github.com/kornelski/xml-rs> |
| `zerocopy` | 0.8.63 | Apache-2.0 OR BSD-2-Clause OR MIT | <https://github.com/google/zerocopy> |
| `zerocopy-derive` | 0.8.63 | Apache-2.0 OR BSD-2-Clause OR MIT | <https://github.com/google/zerocopy> |
| `zlib-rs` | 0.6.8 | Zlib | <https://github.com/trifectatechfoundation/zlib-rs> |
| `zmij` | 1.0.23 | MIT | <https://github.com/dtolnay/zmij> |
| `zune-core` | 0.5.3 | Apache-2.0 OR MIT OR Zlib | <https://github.com/etemesi254/zune-image> |
| `zune-jpeg` | 0.5.15 | Apache-2.0 OR MIT OR Zlib | <https://github.com/etemesi254/zune-image/tree/dev/crates/zune-jpeg> |
