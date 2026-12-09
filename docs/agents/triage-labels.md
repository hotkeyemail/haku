# Triage labels

The labels on `hotkeyemail/haku` issues. Each triaged issue carries exactly one category label and one state label. When a skill names a triage role, apply the label in the same row.

## Category

| Role | Label | Meaning |
| --- | --- | --- |
| `bug` | `bug` | Something is broken |
| `enhancement` | `enhancement` | A new feature or an improvement |

## State

| Role | Label | Meaning |
| --- | --- | --- |
| `needs-triage` | `needs-triage` | The maintainer needs to evaluate it |
| `needs-info` | `needs-info` | Waiting on the reporter for more information |
| `ready-for-agent` | `ready-for-agent` | Fully specified, ready for an agent to implement |
| `ready-for-human` | `ready-for-human` | Needs a human to implement or decide |
| `wontfix` | `wontfix` | Will not be acted on |

A new issue starts as `needs-triage`. A label not in these tables is not part of triage.

`deferred` is not a triage label. An issue labelled `deferred` carries a category but no state, and triage leaves it alone until the label is removed ([deferred work](issue-tracker.md#deferred-work-and-milestones)).
