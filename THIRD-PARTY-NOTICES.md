# Third-party notices

The core itself is under the [MIT licence](LICENSE).

## Rust packages

`Cargo.lock` names every package and version. Both build scripts put the licence text of every package that ends up in the
library next to it (`ausgabe/ios/lizenzen`, `ausgabe/lizenzen`), with a list in `liste.tsv`, and stop if one is missing.
The apps show these texts. `cargo deny check` only allows MIT, Apache-2.0, BSD-3-Clause, ISC, MPL-2.0, Zlib and Unicode-3.0.

The larger parts:

| Part | Licence | Source |
|---|---|---|
| Rust standard library | MIT or Apache-2.0 | <https://github.com/rust-lang/rust> |
| tokio, tokio-rustls, tokio-tungstenite, h2, http | MIT, partly or Apache-2.0 | <https://github.com/tokio-rs> |
| rustls, rustls-platform-verifier | MIT, Apache-2.0 or ISC | <https://github.com/rustls> |
| ring | Apache-2.0 and ISC | <https://github.com/briansmith/ring> |
| serde, serde_json | MIT or Apache-2.0 | <https://github.com/serde-rs> |
| **UniFFI** (uniffi, uniffi_core, uniffi_pipeline) | **MPL-2.0** | <https://github.com/mozilla/uniffi-rs> |

UniFFI is used unchanged. Its source is available at the address above and on crates.io, in the version from `Cargo.lock`.

## Android half of rustls-platform-verifier

`bau/android.sh` packs `org.rustls:rustls-platform-verifier` (MIT or Apache-2.0) into the library for Android. Source, version and
SHA-256 are in [README.de.md](README.de.md).

## Fonts and pictures

| File | Licence | Source |
|---|---|---|
| D-DIN (Datto Inc.) | SIL Open Font License 1.1, [text](gestaltung/schriften/D-DIN-OFL.txt) | <https://github.com/amcchord/datto-d-din> |
| Cascadia Mono (Microsoft) | SIL Open Font License 1.1, [text](gestaltung/schriften/CascadiaMono-OFL.txt) | <https://github.com/microsoft/cascadia-code> |

Both are included unchanged. [gestaltung/README.md](gestaltung/README.md) has the exact versions and checksums.
The patterns and the pictures of the demo are our own.
