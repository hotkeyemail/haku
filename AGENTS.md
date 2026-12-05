# Haku

Read before writing or reviewing code:

- [CODING_STANDARDS.md](CODING_STANDARDS.md): the rules every change follows, with the [TypeScript](docs/typescript.md) and [Rust](docs/rust.md) detail.
- [GLOSSARY.md](GLOSSARY.md): the terms code must use.
- [docs/architecture.md](docs/architecture.md) and [docs/adr/](docs/adr/): how the services behave, and the decisions behind them.
- [CONTRIBUTING.md](CONTRIBUTING.md): commit, branch and pull request conventions.

## Git

- Commit, push, open a pull request or merge only when asked.
- Never commit to `main`. Work on a `<type>/<short-kebab-description>` branch.
- Follow the commit format in [CONTRIBUTING.md](CONTRIBUTING.md). Add the human's `Signed-off-by` (`git commit -s`) only when that human asked for the commit; never sign off in an agent's name, and add no attribution trailers.
- Write pull request descriptions with the `pr` skill, following the [template](.github/pull_request_template.md).
