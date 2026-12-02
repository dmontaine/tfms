Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# How the book is written

Rules for everyone who writes or changes a chapter of "Introduction to tfmd" ([plan](../../cleanroom/shared/book-design.md)). The
reference pages in `docs/` say what each part does; the book teaches, in order, by building one shop.

## The reader and the voice

- The reader knows a little programming or none. Write for that person; an experienced multivalue programmer gets a "Coming from MV"
  box (below), not a different book.
- **Plain international English.** Short sentences, one idea in each. No idioms, no jokes that need a country, no phrasal verbs where a
  plain verb exists (write "start", not "kick off"). Use the same word for the same thing throughout: *file*, *record*, *field*,
  *value*; never *table* for a file or *row* for a record in a chapter before the table control. The book may be translated: every
  sentence should survive a translation tool.
- **The product is WebMV - exactly that mixed case - whenever the text names it** ("WebMV stores dates as digits"); **the command is
  `wmv`, lower case, where it is typed or printed** - a command (`wmv basic run`), a path, a file name, code, an output block.  (Owner,
  2 Dec 2026: the project is renamed WebMV, the command `wmv`; the rename of the existing text is its own round.)
- Dates are written `2026-11-24`, money `12.50`, as TFMD writes them. Spell one way throughout a chapter, and write *program* for software. Numbers in the text are digits for quantities and
  words below ten for counts of things.
- Say what a thing does before what it is called. Give each new word once in **bold**, where it is first explained.
- The running example is the bicycle shop (customers, bikes and parts, orders with lines, repairs). Names, prices and passwords in
  the book are made up.
- Describe only what is built. A feature that is not built appears as a plain line: "Not yet built." Never a promise of a date.

## A chapter has this shape

```
# Chapter N. Title

**Goal.** One or two sentences: what you can do at the end.
**What you need.** The state to start from (a folder to download, the previous chapter's database).

## N.1 First section
(an idea, an example, what to notice)
**Try it.** One short thing to do and what to expect.

## N.2 ...

## Coming from MV            (when the chapter has anything to say; see below)

## Summary
(a short list)

## Exercises
(three or four; answers in appendix A)
```

- One idea to a section. A section ends with **Try it**, which the reader does in under a minute.
- Every chapter ends with the shop in a known state: a folder in the book's examples (`examples_bp` for programs; later a project
  folder), so a reader can start at any chapter.
- A chapter says which earlier chapters it needs, and links them.

## The "Coming from MV" box

A block quote, bold lead-in, then bullets. One bullet is one change: **what** changed, and **why**, in one or two sentences. Every
claim in a box is checked against the program (or `docs/basic.md`, `docs/queries.md`) before it is printed.

```
> **Coming from MV: what changed in this chapter, and why.**
>
> - **No `GOSUB`.** A block you entered with `GOSUB` is a `subroutine` you `call`. The old form is a compile error that names the
>   new one.
```

## Code blocks: how a test extracts and runs them

Every command and every program in the book is run on the built binary by a test, and the output printed is the output it gave. So a
block carries a tag that says how to run it. The tags are the first word after the three backticks.

| Block | Meaning |
|---|---|
| `tfmd-run` | one or more commands, one per line, run in order with `tfmd` on the path, in a scratch directory, with standard error joined to standard output. A shell is used, so a pipe works. |
| `tfmd-basic file=NAME.bas` | a **whole program**. It is also a file of the book's `examples_bp` project, named `NAME.bas` (`ch06_hello.bas`). The test checks that the block and the file are identical, writes the file to `programs/NAME.bas` in the scratch directory, and **runs it** when an `output` block follows. Without an `output` block it is only written (a program used by a later `tfmd-run` block). |
| `output` | the exact output of the block just above it (a `tfmd-run` or a `tfmd-basic`). Trailing blank lines are not compared; everything else is, character for character. |
| `output exit=N` | the same, and the command must end with exit status `N` (the default is 0). Used when a program is meant to fail. |
| any other tag (`json`, `text`, none) | not run: a listing, a picture of a screen, a made-up file. |

Rules for writers:

1. **Programs are whole.** No fragments of a program in a `tfmd-basic` block, and no `...`. A fragment is shown inside prose, in
   backticks, never in a fence.
2. **A program shown is a file.** It lives in `examples_bp/programs/chNN_short_name.bas` (lower case, digits, underscore; `chNN` is
   the chapter). Its first line is a comment that names the chapter and the section (`* Chapter 6, section 6.1: Your first program`).
   Programs that are **meant to fail** live in `examples_bp_errors/programs/`, so that a `tfmd project check` of the example programs stays clean. The last
   line of a program that runs is `end`.
3. **Real output, not edited output.** Run the block, paste what came out. A secret that must appear (a one-time password, a token) is
   not in the book: use a made-up value in a command, and show a line that holds none. Where something varies from run to run (a
   time, a process number), arrange the example so that it does not appear, or filter it in the command (`| grep`, `| head`).
4. **Made-up data, a fresh database.** Each chapter's `tfmd-run` blocks start from the state the chapter says, in a scratch
   directory the test makes and removes. No block reads the reader's real data.
5. **Where it could not be run** (a thing that needs a real machine, such as an install), say so in the text; use a plain fence and
   no tag.
6. **Screen texts** come from the message catalogs, as the program prints them. Do not retype one from memory.
7. **Where the blocks run.** A `tfmd-run` block runs as one shell script (a variable or a server started in one line is there for
   the next), and every block of the chapters given to the test runs in ONE scratch directory, in order: a chapter that builds on an
   earlier one says so at its start. The scratch directory holds copies of the book's example folders - `examples_bp/`,
   `examples_bp_errors/`, `examples_bp_tests/`, `examples_mv/` - and, at its root, `examples_bp`'s own `programs/`, `queries/`,
   `reports/`, `forms/`, `apps/` and `trees/`. So a block may name `examples_mv/...` or `queries/ch11_x.query.json`. A server in a
   block listens on a Unix socket in the scratch directory (`tfmd serve --socket s.sock`, `curl --unix-socket s.sock`), never on a
   fixed TCP port, and the block stops it before it ends. Nothing is written outside the scratch directory.

The extracting test is small: split the chapter into fenced blocks, keep a `tfmd-basic` block's file, run what the tag says, compare
with the `output` block that follows. It can be a script in the verifier's suite or a `tfmd book test` subcommand later.

## Checking before you hand a chapter in

1. Every block runs and every `output` matches.
2. `tfmd project check` of a folder that holds a copy of `examples_bp/programs` as `programs` prints `0 error(s), 0 warning(s)` (the
   whole of `examples_bp` also holds the two small projects of chapter 15, which the check of the whole folder reports as misplaced).
3. Every statement about behaviour can be found in a reference page or was seen in a run. Do not infer.
4. Read it aloud once. A sentence that needs two readings is two sentences.
