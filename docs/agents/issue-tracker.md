# Issue tracker: GitHub

Issues and specs for this repo live as GitHub issues. Use the `gh` CLI for all operations.

## Conventions

- **Create an issue**: `gh issue create --title "..." --body "..."`. Use a heredoc for multi-line bodies.
- **Read an issue**: `gh issue view <number> --json number,title,body,labels,comments`.
- **List issues**: `gh issue list --state open --json number,title,body,labels,comments --jq '[.[] | {number, title, body, labels: [.labels[].name], comments: [.comments[].body]}]'` with appropriate `--label` and `--state` filters.
- **Make an issue a sub-issue of a parent**: `gh issue create --parent <parent> ...`, or `gh issue edit <parent> --add-sub-issue <child>` afterwards (`gh` 2.94+). Older `gh`: `gh api --method POST repos/<owner>/<repo>/issues/<parent>/sub_issues -F sub_issue_id=<child-db-id>` (database id, as in **Blocking** below). Without sub-issues, put `Part of #<parent>` at the top of the child body.
- **Blocking**: GitHub's **native issue dependencies**, the canonical, UI-visible representation. Add an edge with `gh issue create --blocked-by <n>,<n> ...` or `gh issue edit <child> --add-blocked-by <blocker>` (`gh` 2.94+). Older `gh`: `gh api --method POST repos/<owner>/<repo>/issues/<child>/dependencies/blocked_by -F issue_id=<blocker-db-id>`, where `<blocker-db-id>` is the blocker's numeric **database id** (`gh api repos/<owner>/<repo>/issues/<n> --jq .id`, _not_ the `#number` or `node_id`). Where dependencies aren't available, fall back to a `Blocked by: #<n>, #<n>` line at the top of the child body. A ticket is unblocked when every blocker is closed.
- **Count open blockers**: `gh api repos/<owner>/<repo>/issues/<n> --jq .issue_dependencies_summary.blocked_by` (open blockers only; 0 means startable). `gh issue view <n> --json blockedBy` also lists closed blockers, so filter it: `--jq '[.blockedBy.nodes[] | select(.state == "OPEN")] | length'`.
- **Comment on an issue**: `gh issue comment <number> --body "..."`
- **Apply / remove labels**: `gh issue edit <number> --add-label "..."` / `--remove-label "..."`
- **Close**: post the explanation with `gh issue comment <number> --body "..."`, then `gh issue close <number>`. On an already-closed issue, `gh issue close --comment` drops the comment and still exits 0.

Infer the repo from `git remote -v`; `gh` does this automatically when run inside a clone.

File issues only into `hotkeyemail/haku`. Before the first `gh issue create` of a session, check the target with `gh repo view --json nameWithOwner`; if it is anything else, stop and ask the user.

## Deferred work and milestones

Issues and milestones are the one list of what comes later. Documents link to the issue (`[#123](https://github.com/hotkeyemail/haku/issues/123)`) instead of keeping their own list.

- **Planned work** goes in its milestone: `gh issue create --milestone "<title>" ...`. List them with `gh api repos/hotkeyemail/haku/milestones --jq '.[] | {number, title, open_issues}'`. A milestone's description holds its scope and what **done** means.
- **Work left until a user, a client or a measurement asks for it** carries the `deferred` label and no milestone. Triage skips it. When the need appears, remove `deferred`, add `needs-triage` and, if it is planned, a milestone.
- **Settling one:** the pull request that records the outcome in the document that owns it closes the issue with `Closes #<n>`.
- **Outside changes that could reopen a decision** are noted in a **Watching** section of the research file they concern, not as issues.

## Wayfinding operations

The `wayfinder` skill keeps its map and tickets here:

- **Map**: an issue labelled `wayfinder:map`.
- **Tickets**: sub-issues of the map (`gh issue create --parent <map>`), each with one `wayfinder:<type>` label: `research`, `prototype`, `grilling` or `task`. They never carry triage labels.
- **Blocking**: native issue dependencies, as in **Blocking** above.
- **Claim**: assign the ticket to the dev driving the map before any work.
- **Frontier**: the map's open sub-issues with no open blockers and no assignee: `gh api repos/hotkeyemail/haku/issues/<map>/sub_issues --jq '.[] | select(.state == "open" and (.assignees | length) == 0 and .issue_dependencies_summary.blocked_by == 0) | {number, title}'`.
- **Resolve**: post the answer as a comment, close the ticket, and add a one-line pointer to the map's **Decisions so far**.

## Pull requests as a triage surface

**PRs as a request surface: no.** _(Set to `yes` if this repo treats external PRs as feature requests; `/triage` reads this flag.)_

When set to `yes`, PRs run through the same labels and states as issues, using the `gh pr` equivalents:

- **Read a PR**: `gh pr view <number>`, then `gh pr view <number> --comments` (off a TTY, `--comments` prints only the comments, not the body), and `gh pr diff <number>` for the diff.
- **List external PRs for triage**: `gh api --paginate 'repos/{owner}/{repo}/pulls?state=open' --jq '.[] | select(.author_association | IN("OWNER","MEMBER","COLLABORATOR") | not) | {number, title, author: .user.login, author_association, labels: [.labels[].name]}'`.
- **Comment / label / close**: `gh pr comment`, `gh pr edit --add-label`/`--remove-label`, `gh pr close`.

GitHub shares one number space across issues and PRs, so a bare `#42` may be either: resolve with `gh pr view 42` and fall back to `gh issue view 42`.

## When a skill says "publish to the issue tracker"

Create a GitHub issue.

## When a skill says "fetch the relevant ticket"

Read it as in **Read an issue** above.
