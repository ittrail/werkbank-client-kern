# Contributing

Thank you for contributing. Issues and pull requests in English or German are welcome. For a
larger change, open an issue first, so that we can agree on the direction before you put work into it.

## Set up

You need a Mac with Xcode, Rust, Node.js and, for Android, the Android SDK with its NDK. The
[README](README.md#building) has versions and commands. For the checks, clone
[werkbank](https://github.com/ittrail/werkbank) and [werkbank-proxy](https://github.com/ittrail/werkbank-proxy) next to this
repository and run `npm ci` in both.

## Checks

Run these before you open a pull request:

```sh
node pruefung/bauen.mjs
pruefung/test.sh -- --include-ignored
cargo clippy --all-targets -- -D warnings
cargo deny check
node bau/texte.mjs
node bau/gestaltung.mjs --pruefen
```

If you change `leitung/`, also compare it with the TypeScript code on random input. Without `WB_VERGLEICH` the test
`vergleich_mit_typescript` passes without comparing anything.

```sh
mkdir -p target/angriff
node pruefung/angriff/vergleich.mjs 1 20000 > target/angriff/faelle.jsonl   # start value and number of rounds
WB_VERGLEICH="$PWD/target/angriff/faelle.jsonl" cargo test -p werkbank-leitung vergleich_mit_typescript -- --nocapture
```

If you change the interface, also run `probe/swift.sh` and `probe/kotlin.sh`, and build both apps with the new core.
Everything stays on 127.0.0.1.

This repository has no build pipeline. The maintainers run the checks and build the releases on
their own machines.

## Rules

- The TypeScript code in `werkbank/src/remote` decides how the protocol works. The core follows it, and test values
  from there check that it does. When it changes, write them again after `node pruefung/bauen.mjs`:
  `node target/vektoren.mjs > leitung/pruefwerte.json`. This also makes up a new invitation, and gitleaks takes its secret for a
  real one. So put the new `talk.secret` from that file into the exception in `.gitleaks.toml`, and leave the exception as narrow
  as it is: this file and exactly this value.
- What comes from the proxy or the computer is foreign: check length and form before using it. Whoever reads bytes
  adds tests with random and broken input.
- Links, digits, terminal content, paths and names never go into a log.
- A library needs a licence without a duty to publish the apps' source code. `cargo deny` checks that.
- Every sentence of the apps is in `texte/`, in German and English. The German one is written with "du", the English one in
  British spelling, both short and without advertising.
- Comments in the code and the documents in `docs/` are in German; names in the code are mostly
  English. Keep to what the file around your change does. If you write no German, comment in English.
- No values of real installations: no names, addresses, paths, invitation links, access codes or
  keys in code, tests, documents or pictures. Examples are made up.
- A new dependency needs a licence that fits the MIT licence. Add it to
  [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) if it ships with the product.
- Commit messages start with a prefix such as `feat:`, `fix:`, `docs:` or `test:` and say what
  changes for the person using it.

## Security and licence

Report a suspected vulnerability privately, see [SECURITY.md](SECURITY.md).

By contributing, you agree that your contribution is under the project's [MIT licence](LICENSE).
