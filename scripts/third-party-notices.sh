#!/bin/sh
# Writes THIRD-PARTY-NOTICES.md: every crate that a build of the app can link, on any of the three
# systems. Needs `cargo install cargo-license`. Run it before each release.
set -eu
cd "$(dirname "$0")/.."
cargo license --avoid-dev-deps --json --manifest-path apps/firstcut/Cargo.toml | python3 -c '
import json, sys

crates = [c for c in json.load(sys.stdin) if not c["name"].startswith("firstcut")]
missing = [c["name"] for c in crates if not c["license"]]
if missing:
    sys.exit("no license given for: " + ", ".join(missing))
print("""# Third-party notices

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
| --- | --- | --- | --- |""")
for c in sorted(crates, key=lambda c: (c["name"], c["version"])):
    source = c["repository"] or "https://crates.io/crates/" + c["name"]
    print("| `%s` | %s | %s | <%s> |" % (c["name"], c["version"], c["license"], source))
' > THIRD-PARTY-NOTICES.md.new
mv THIRD-PARTY-NOTICES.md.new THIRD-PARTY-NOTICES.md
