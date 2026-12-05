# Haku

Read before writing or reviewing code:

- [CODING_STANDARDS.md](CODING_STANDARDS.md): the rules every change follows, with the [TypeScript](docs/typescript.md) and [Rust](docs/rust.md) detail.
- [GLOSSARY.md](GLOSSARY.md): the terms code must use.
- [docs/architecture.md](docs/architecture.md) and [docs/adr/](docs/adr/): how the services behave, and the decisions behind them.
- [CONTRIBUTING.md](CONTRIBUTING.md): commit, branch, pull request and documentation conventions.

Read [docs/roadmap.md](docs/roadmap.md) before deferring work or leaving a decision open: it is the one list of what comes later.

## Git

- Commit, push, open a pull request or merge only when asked.
- Before the first commit on `main`, switch to a branch named as [CONTRIBUTING.md](CONTRIBUTING.md#branches) describes.
- Add the human's `Signed-off-by` (`git commit -s`) only when that human asked for the commit. Sign off only in a human's name, and add no attribution trailers.
- Write pull request descriptions with the `pr` skill, following the [template](.github/pull_request_template.md).
