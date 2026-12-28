# Changing Linden

Start with the rules in [docs/DESIGN.md](docs/DESIGN.md) and with [how the Fedora side is made](docs/FEDORA.md#how-it-is-made).
Something that would be good for Smooth on Windows as well belongs in [Smooth](https://github.com/fursonek/smooth) first.

## Building

On Fedora with [these packages](docs/FEDORA.md#building-the-package):

```
cargo build -p smooth-shell --profile fast     builds quickly, runs like the release
target/fast/smooth --try                       beside the panel of Plasma, no keys taken
packaging/fedora/build.sh                      the package, in target/rpm
```

If something goes wrong, `smooth --restore` brings the panel back.

## Before you send a change

```
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
```

- Logic belongs in `core`, with a test. A bug that can be tested gets a test that failed before the fix.
- A change to a view comes with a picture: `smooth --render home out.png`, dark and light, and once with `de` or `ru`, whose texts are
  longer. It also says which texts did not fit.
- Nothing may run while nothing happens. After a change to timers or animations, look at the processor time of an idle copy.
- Anything near the panel must survive `kill -9` at any moment.
- Texts of the interface go through `tr("…")`. English is the key; the other languages are files in `crates/core/src/lang/`, one line each.
  A sentence with a value in it is one text with `{}`, never pieces put together, because the order of words differs.
- New dependencies need a reason. There are few on purpose.

## Languages

A better translation is a change to one line in one file, and very welcome. Another language is a copy of `lang/pl.txt` and its name in
`languages!` in `i18n.rs`; the list in the settings, the detection of the language of the system and `--render` pick it up, and a test checks that the file has
everything the others have. At the top of a file:

- `@tags`: what the system calls the language, such as `zh-TW|zh-HK`. Only needed when it is not the name of the file.
- `@plural`: how many forms a number has: `one`, `one-other`, `french`, `czech`, `polish` or `east-slavic`. The texts with `one|many` as the key need as many forms.
  The number goes in front, or where a form has `{}`.
- `@long_date`, `@month_year`, `@months` (as in a date), `@months_nominative` (on their own), `@days`, `@days_short`, `@units`.
- `@add_…`: words that are understood when somebody adds an appointment or starts a timer, with commas between them. `@add_short` are those names of days
  that are also ordinary words, `@add_joiners` the words in front of a day or a time ("on", "at"), `@add_at` those of them that only stand before a time.

Look at the result with `smooth --render settings-general out.png de`, and at narrow places such as `quick`, `home`, `settings-bar` and `settings-ai`.
The command names the texts that were cut.

## Making a release

1. Write a section `## x.y.z` at the top of [CHANGELOG.md](CHANGELOG.md). It is the text of the release.
2. Set the same version in `Cargo.toml`, and run `cargo update --workspace` so that `Cargo.lock` follows.
3. Commit, then `git tag vx.y.z` and `git push origin main vx.y.z`.

[The workflow](.github/workflows/release.yml) compares the three, tests, builds, installs the package on a clean Fedora and makes a draft. Try the package, then publish the draft on GitHub.

## Reporting a problem

Say which version of Fedora and Plasma you have, how many screens and at what scaling, and whether it also happens with `smooth --try`.

## Licence

Contributions to `motion`, `shapes` and `compose` are under MIT or Apache-2.0, at the choice of whoever uses them; everything else is under GPL-3.0.
