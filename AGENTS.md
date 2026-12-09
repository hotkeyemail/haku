# Haku

Haku is open-source email infrastructure: organizations create isolated email instances and manage domains, mail accounts and mail inside them. The product, its principles and its scope are in [README.md](README.md).

## Where each answer lives

Reach for the document that owns the question in front of you. The full map, and which document a change must update, is in [CONTRIBUTING.md](CONTRIBUTING.md#documentation).

- **Writing or reviewing code:** [CODING_STANDARDS.md](CODING_STANDARDS.md), with the [TypeScript](docs/typescript.md) and [Rust](docs/rust.md) detail.
- **Naming** a type, function, column, API field or concept: [GLOSSARY.md](GLOSSARY.md).
- **Service behavior, data or deployment:** [docs/architecture.md](docs/architecture.md), and [docs/adr/](docs/adr/) for why. When work would contradict an ADR, say so and propose a new ADR rather than overriding it.
- **Building or styling an interface:** [docs/design.md](docs/design.md), and `packages/ui` (`@haku/ui`).
- **Adding or upgrading a dependency:** [docs/stack.md](docs/stack.md), for its status and constraints.
- **Deferring work or leaving a decision open:** open an issue, as [docs/agents/issue-tracker.md](docs/agents/issue-tracker.md#deferred-work-and-milestones) describes. Issues and milestones are the one list of what comes later; documents link to the issue instead of keeping their own list.
- **Committing, branching or opening a pull request:** [CONTRIBUTING.md](CONTRIBUTING.md).

[docs/research/](docs/research/) is dated evidence. Where it disagrees with the documents above, they win.

## Agent skills

The project's skills live in `.agents/skills/`. The conventions rely on three:

- `pr` writes every pull request description.
- `domain-modeling` formats glossary entries and ADRs.
- `research` writes new findings to `docs/research/`.

### Issue tracker

Issues and specs live in GitHub Issues on `hotkeyemail/haku`. **Creating, reading, labelling or closing an issue:** [docs/agents/issue-tracker.md](docs/agents/issue-tracker.md).

### Triage labels

Each triaged issue carries one category label and one state label, named after the triage roles. **Applying a label:** [docs/agents/triage-labels.md](docs/agents/triage-labels.md).

## Git

- Commit, push, open a pull request or merge only when asked.
- Before the first commit on `main`, switch to a branch named as [CONTRIBUTING.md](CONTRIBUTING.md#branches) describes.
- Add the human's `Signed-off-by` (`git commit -s`) only when that human asked for the commit. Sign off only in a human's name, and add no attribution trailers.
