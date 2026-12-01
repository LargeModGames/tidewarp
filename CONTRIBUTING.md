# Contributing to tidewarp

Thanks for your interest in tidewarp! You do not need to write code to help: bug reports, presets, docs and testing on your setup all count.

- [Ways to help](#ways-to-help)
- [Report a bug](#report-a-bug)
- [Set up](#set-up)
- [Where things live](#where-things-live)
- [Before you open a PR](#before-you-open-a-pr)
- [Presets and other engines](#presets-and-other-engines)
- [After you open a PR](#after-you-open-a-pr)
- [Using AI Tools](#using-ai-tools)
- [Questions](#questions)

## Ways to help

- **Report a bug** or ask for a feature in the [issues](https://github.com/LargeModGames/tidewarp/issues).
- **Write a preset.** Presets you write yourself can ship with tidewarp under CC0.
- **Test on your setup.** Try tidewarp on your OS, GPU or terminal and tell us what breaks.
- **Write code.** Open an issue first for a new feature or a large refactor.

## Report a bug

Tell us the tidewarp version, your OS, and the host program you use tidewarp in.

When a preset renders wrong or fails to load, name the preset and paste the error. Attach the `.milk` file only when you may share it: most preset packs have no licence.

## Set up

1. Install Rust with [rustup](https://rustup.rs). The minimum version is the `rust-version` in `Cargo.toml`.
2. Fork the repo, clone your fork, and make a branch from `main`.

## Where things live

| Path | What it is |
|---|---|
| `crates/tidewarp/` | The engine: preset parser, expression language, audio analysis, renderer |
| `.github/workflows/` | CI |

## Before you open a PR

Run the local gate. CI runs the same commands:

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo clippy --workspace --all-targets --features gpu -- -D warnings
cargo test --workspace --features gpu
```

The GPU tests skip themselves with a note when the machine has no GPU adapter.

Also run any cargo command after you edit a `Cargo.toml`, so `Cargo.lock` updates. CI builds with `--locked` and fails on a stale lock.

CI then runs clippy and the tests on Linux, Windows and macOS, runs them with the `gpu` feature on Linux, and checks that the minimum Rust version still builds with and without that feature ([`ci.yml`](.github/workflows/ci.yml)).

A `v*` tag that names the workspace version publishes `tidewarp` and `tidewarp-term` to crates.io ([`release.yml`](.github/workflows/release.yml)).

Add or update tests when you change behavior, and add a line under `Unreleased` in [`CHANGELOG.md`](CHANGELOG.md) for a change users notice.

## Presets and other engines

- Commit only presets that you wrote yourself, under CC0. Never commit a third-party preset, texture or preset pack, also not as a test fixture.
- tidewarp is its own implementation. Do not copy code from other MilkDrop engines (projectM, butterchurn, lactea, MilkDrop 3 and others). Work from the MilkDrop preset authoring guide, the EEL2 documentation and how presets behave.

## After you open a PR

- **Title:** `type(scope): subject`, with a type in use here (`feat`, `fix`, `perf`, `refactor`, `docs`, `chore`, `ci`, `test`), for example `fix(eel): divide by zero returns zero`.
- **Description:** what changed and why, and the commands you ran under Testing.
- **`Fixes #N`:** only when the PR fixes the whole issue, because the issue closes on merge. For part of an issue, write `Part of #N`.
- A maintainer reviews and squash-merges the PR.

### Using AI Tools

AI tools are welcome. How you wrote the code matters less than whether you checked it. You are the author of your PR, whatever wrote the first draft:

- Read your whole diff before you open the PR, and be ready to explain any line of it.
- Run the checks yourself and paste their output under Testing. Do not claim a check you did not run.
- Change only what the issue is about. No unrelated rewrites or deletions.
- Write the description yourself: what changed and why. A copy of the issue text or generic filler tells a reviewer nothing.

PRs that ignore the issue, delete unrelated content, or claim checks that were never run are closed without a detailed review.

## Questions

Ask in [Discussions](https://github.com/LargeModGames/tidewarp/discussions), or open an [issue](https://github.com/LargeModGames/tidewarp/issues) for a bug. We are happy to help.
