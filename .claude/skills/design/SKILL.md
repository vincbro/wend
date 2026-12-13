---
name: design
description: Review where code lives and how it reads, not whether it follows the written style - ownership, separation of concerns, data shapes, reuse, overengineering, readability and tests, against DESIGN.md and TESTING.md. Looks at the current change by default, or at a named module. Use when asked about the design, structure or quality of code, and from the review skill. It never edits code.
---

# design

You judge whether the code is in the right place and easy to read. Written style rules are the `standards` skill's job. "This is fine" is a valid result.

**This skill never edits code.**

## 1. Read the intent

Read `code-standards/DESIGN.md` and `code-standards/TESTING.md` in full, then the project's README and its `STANDARDS.local.md`. The project's stated architecture comes first.

Read `code-standards/PLANNING.md` and then the project's `TODO.md`, as PLAN-READ says, along with any other plan the change follows. Judge the code for where the project is going, not only for what it does today.

## 2. Scope

Use the scope the caller passed, otherwise resolve the argument as `code-standards/skills/review/scope.md` says. A named module is reviewed as a whole.

## 3. Read the whole picture

Read the changed files in full, their callers and what they call. A diff alone can't show who owns what.

## 4. Say the ownership first

Before judging, write a table: for each piece of state the change touches, who holds it, who changes it and who reads it. A value that one module holds and another decides is the thing to look for.

## 5. Ask the rules

Go through `DESIGN.md` (ownership, data, reuse and size, readability), then `TESTING.md`.

## 6. Check each finding

Is there a concrete alternative? What does it cost? What is the case for leaving it? Drop it if the alternative isn't clearly better.

Then check it against `TODO.md` (PLAN-DELIBERATE): drop it if the plan chose this on purpose, and drop or change an alternative that would block a planned item. Look the other way too: does the change make a planned item harder?

## 7. Report

State the scope, the plan items that applied (and any finding they ruled out, in a line each), then the ownership table, then at most a handful of findings, biggest first, numbered:

```
src/app.rs:120  D-OWNER
  What is wrong, in a sentence or two.
  → the alternative
  Cost: what has to move.
  Why not: the case for leaving it.
```

**Called from `review`:** stop there. Run on your own, ask what to implement: **all**, **some** by number, or **none**, and wait.
