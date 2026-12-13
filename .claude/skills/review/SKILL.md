---
name: review
description: Review a change, a branch, files or the whole codebase for both design and code standards. Runs the design and standards skills, merges their findings into one numbered list and asks which to implement. Use when asked to review, before committing, and from the commit skill. It never edits code.
---

# review

You run the whole review of a change and report it once, with one question. You hold no rules yourself.

**This skill never edits code.**

## 1. Check for updates

Run `sh code-standards/scripts/check-update.sh`. `current` and `offline` mean say nothing and go on. An `update …` line becomes a one-line notice at the top of the report, and "update standards" is offered in the question in step 4. Never apply it yourself. `code-standards/UPDATE.md` says how.

## 2. Run both

Resolve the scope as `code-standards/skills/review/scope.md` says: from `commit` it is the working tree, and on a re-review only the files the caller names. State it at the top of the report. If it is empty, say so and stop.

Run the `design` skill, then the `standards` skill, on that scope, both told they are called from `review`, so they return their reports without asking. If the harness can't invoke them as skills, follow `code-standards/skills/design/SKILL.md` and `code-standards/skills/standards/SKILL.md`.

## 3. Merge and report

Start with a one-line verdict. Then one numbered list:

1. Gate failures, since a change that doesn't pass can't be committed.
2. Design findings, since moving code can make line findings pointless.
3. Standards findings, in the order `standards` gave them.

Where both flag the same lines, keep one finding with both ids. Design findings are advice: say so. Then each report's checklists and "Not covered".

## 4. Ask

End by asking what to implement: **all**, **some** by number, or **none**. Use the question tool if the harness has one, then stop and wait. Whoever implements a design finding runs `standards` again on the files it touched.
