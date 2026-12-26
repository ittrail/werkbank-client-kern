# Werkbank client core

What the apps of [Werkbank](https://github.com/ittrail/werkbank) for
[iPhone and iPad](https://github.com/ittrail/werkbank-ios) and for
[Android](https://github.com/ittrail/werkbank-android) have in common: the connection protocol in Rust with bindings for
Swift and Kotlin, the texts and the design. It is not an application of its own.

**Website:** <https://werkbank.ittrail.at> · **Deutsch:** [README.de.md](README.de.md) ·
[Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md)

## What it does

- Signs the phone in at the proxy and opens a TLS 1.3 connection to the computer through it. Each side checks the
  key of the other itself, so the proxy cannot read or change anything.
- Pairs with an invitation link and six digits that both people compare.
- Keeps the state of all connected computers: projects, sessions, terminals, files. It also shows the last state when a computer
  is offline.
- Writes into terminals and submits tasks only when it is sure that they arrive in the right place.
- Serves media and web apps from the computer to the app on 127.0.0.1, one address for each, behind a key that is made up
  anew each time.
- Has a demo with made-up data that runs without any connection.

The private key stays in the keychain of the phone and never enters the core. The app signs when the core asks.

| Folder | Content |
|---|---|
| `leitung/` | The protocol: signing in at the proxy, tunnel, pairing, state, terminals, files |
| `kern/` | The interface for the apps (UniFFI), cache, media and web apps on 127.0.0.1, demo data |
| `pruefung/`, `kern/tests/` | Cross-checks with the real proxy and a real Werkbank, all on 127.0.0.1 |
| `probe/` | Test programs in Swift and Kotlin that use the generated bindings |
| `texte/` | Every sentence of both apps, in German and English |
| `gestaltung/` | Colours, symbols, sizes, fonts, patterns |
| `demo/` | The source of the demo data |
| `bau/` | The build scripts |

[docs/SCHNITTSTELLE.md](docs/SCHNITTSTELLE.md) describes structure, security and the interface for the apps,
[docs/GESTALTUNG.md](docs/GESTALTUNG.md) how the apps look and behave. Both are in German, as are the comments in the code.

## The public proxy

The default is the public proxy run by IT-Trail GmbH (`werkbank-proxy.ittrail.cloud`). It stays online until further notice
but can go offline at any time. There is no service guarantee. If you want to be independent, run your own with
[werkbank-proxy](https://github.com/ittrail/werkbank-proxy). The access code in `leitung/src/ident.rs` (`Standard`) belongs to this
public proxy and is not a secret.

## Building

You need a Mac with Xcode 27, [Rust](https://rustup.rs) 1.95 or newer and Node.js 22.12 or newer. For Android you also need a
JDK 21, `kotlinc` and the Android SDK with NDK 28 or newer. `bau/android.sh` looks for them where Homebrew puts them, otherwise set
`ANDROID_HOME`, `ANDROID_NDK_HOME` and `JAVA_HOME`. Building needs no other repository, only the checks do.

```sh
git clone https://github.com/ittrail/werkbank-client-kern.git
cd werkbank-client-kern
rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
bau/ios.sh        # ausgabe/ios: Swift package WerkbankKern, iOS 18, device and simulator (arm64)
bau/android.sh    # ausgabe/werkbank-kern.aar: arm64-v8a, armeabi-v7a, x86_64, from API 29, 16 KB pages
```

An Android app also needs `net.java.dev.jna:jna:5.19.1@aar` and
`org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0`, and calls `Kern.init(context)` in `Application.onCreate`.

Both scripts put the licence texts of all Rust packages in the library next to it, with a list (`liste.tsv`), and stop if a text
is missing.

`bau/android.sh` downloads the Android half of rustls-platform-verifier from the project's own repository and stops
unless its SHA-256 is the one in `bau/verifier.sha256`.

## Checking

The checks need `werkbank` and `werkbank-proxy` next to this repository, both after `npm ci`.

```sh
node pruefung/bauen.mjs                                   # the other side: a real proxy and a real Werkbank
export PW_ORDNER=<folder with playwright in node_modules>  # only for web_app_im_browser
pruefung/test.sh -- --include-ignored && cargo clippy --all-targets -- -D warnings && cargo deny check
probe/swift.sh && probe/kotlin.sh
probe/android.sh                                          # the core's tests on an emulator of its own
```

The test `vergleich_mit_typescript` only compares something if `WB_VERGLEICH` is set, see [CONTRIBUTING.md](CONTRIBUTING.md#checks).

`node probe/gegenstelle.mjs` starts a proxy with a made-up access code and a Werkbank with example content on 127.0.0.1, so that you can
connect a finished app to them. [README.de.md](README.de.md) has the details.

## The repositories

| Repository | What it is |
|---|---|
| [werkbank](https://github.com/ittrail/werkbank) | The program with a window. Its `docs/VERBINDUNGEN.md` describes the protocol |
| [werkbank-headless](https://github.com/ittrail/werkbank-headless) | The service without a window for Windows, macOS and Linux |
| [werkbank-proxy](https://github.com/ittrail/werkbank-proxy) | The relay through which the devices find each other |
| **werkbank-client-kern** (this one) | The shared Rust core of the two apps |
| [werkbank-ios](https://github.com/ittrail/werkbank-ios) | The app for iPhone and iPad |
| [werkbank-android](https://github.com/ittrail/werkbank-android) | The app for Android |

Werkbank is an independent project. It is not affiliated with or endorsed by Anthropic.

## Licence

[MIT](LICENSE). Fonts and libraries by others have their own licences: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
