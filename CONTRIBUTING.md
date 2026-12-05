# haku. / contributing

**How a change gets from a branch into `main`.**

---

## Purpose

This document holds the conventions for commits, branches and pull requests in Haku. The rules for the code itself are in the [coding standards](CODING_STANDARDS.md). Each convention below is checked by a local git hook and checked again in CI, so skipping the hook with `--no-verify` only moves the failure to the pull request.

## Setup

Run `bun install` once after cloning. It installs the development tools and, through the `prepare` script, the git hooks defined in [`lefthook.yml`](lefthook.yml).

## Sign-off

Haku accepts contributions under the [Developer Certificate of Origin](https://developercertificate.org/), not a contributor license agreement ([ADR 0003](docs/adr/0003-agpl-with-apache-sdk.md)). Every commit carries a `Signed-off-by` line with the name and email of its author, which `git commit -s` adds. By signing off, you certify that you have the right to submit the change under the project's license. The sign-off is always made by the human responsible for the change, including when a tool or agent wrote it.

Enforced by: the commit-msg hook and the `conventions` workflow, which check every commit in a pull request.

## Commits

Every commit, including work-in-progress commits inside a pull request, follows [Conventional Commits](https://www.conventionalcommits.org/):

```text
<type>(<scope>): <subject>

<body: why the change is made, wrapped at 72 characters>

Signed-off-by: Name <email>
```

- **Type** is one of `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore` or `revert`.
- **Scope** is optional. When used, it is one of the workspace names (`core`, `protocol`, `storage`, `delivery`, `jobs`, `contract`, `auth`, `edge`, `compute`, `worker`, `api`, `console`, `cli`, `sdk`, `ui`, `www`, `deploy`) or `adr` or `research` for those docs. A change that spans several areas has no scope.
- **Subject** is in the imperative mood ("add", not "added"), starts in lowercase, has no full stop, and keeps the whole first line within 72 characters.
- **Body** explains why the change is made, not what the diff already shows. It can be left out for a trivial change.
- **Breaking changes** add `!` after the type or scope and a `BREAKING CHANGE:` footer saying what breaks and what to do instead. A change is breaking when it breaks the public API, the SDK, the CLI, a protocol behavior clients rely on, or data already stored.

```text
feat(edge): accept STARTTLS on the submission port

Mail clients refuse to send credentials over plain text, so submission
was unusable without it.

Signed-off-by: Name <email>
```

Enforced by: commitlint, configured in [`.commitlintrc.json`](.commitlintrc.json), in the commit-msg hook and the `conventions` workflow.

## Branches

Work happens on a branch named `<type>/<short-kebab-description>`, using the commit types, such as `feat/imap-idle` or `docs/coding-standards`. Nothing is committed to `main` directly.

Enforced by: the pre-commit hook and the `conventions` workflow, and branch protection on `main` once the GitHub repository exists.

## Checks

CI runs on every pull request. Besides the conventions in this document, it runs these checks as each workspace is added:

- `rustfmt`, Clippy and Cargo tests.
- The `wasm32-unknown-unknown` build of `crates/core` and `crates/protocol`.
- oxfmt, oxlint and the TypeScript type check.
- The Drizzle migrations, with the Rust services' PostgreSQL queries checked against the migrated schema.
- Dependency licenses against an allowlist.
- End-to-end tests against Docker Compose, once the services exist.

A failing check blocks the merge. The rules behind the lints are in the [coding standards](CODING_STANDARDS.md).

## Pull requests

### What a pull request contains

- **One concern.** A pull request that does two unrelated things is two pull requests.
- **Its documentation.** A change that alters a decision updates the ADR, architecture or stack document in the same pull request. A new term used in code is added to the [glossary](GLOSSARY.md) in the same pull request. Work or a decision left for later is added to the [roadmap](docs/roadmap.md), and one the change settles is removed from it.
- **A size someone can review in one sitting.** There is no line limit, but a change too large to hold in your head is split into pull requests that each leave `main` working.

Enforced by: review.

### Title and description

The title is a Conventional Commit subject, such as `fix(compute): keep UIDs increasing after expunge`, because it becomes the squash commit's subject. The description follows the [template](.github/pull_request_template.md): a Summary that shows the change in the smallest useful view, Evidence that it works, and its Merge Danger. A pull request that resolves an issue links it with `Closes #<number>`.

Enforced by: the `conventions` workflow for the title, and review for the description.

### Review and merging

- Every change reaches `main` through a pull request whose checks pass.
- While Haku has one maintainer, the maintainer may merge their own pull requests. Once there is a second, every pull request needs an approval from someone other than its author, and a `CODEOWNERS` file assigns reviewers.
- Pull requests are squash-merged, so `main` has one commit per pull request and a linear history. The squash commit is written by whoever merges:
  - the pull request's title as its subject,
  - a short body saying why, taken from the Summary,
  - the `Signed-off-by` line of everyone who committed to the pull request.

Enforced by: branch protection once the GitHub repository exists, and the merger for the squash message.

---

**haku.** · Open source. Isolated by design. On demand.
