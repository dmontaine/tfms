Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Introduction to WebMV

A tutorial book for **WebMV - Web Multi-value Database**. It teaches WebMV from nothing, in order, by building one real
application. It stands beside the reference documentation ([docs](../README.md)), which says what each part does; this book says
what to do first, and why.

**State, 1 December 2026.** Chapters 1-7, 11, 14-18, 20 and 21 are written; the rest are marked *coming* below and are written
after the features they teach are settled. Coming from another multivalue system? Read [chapter 18](18-coming-from-multivalue.md),
which points to the one document for you, [WebMV for Multi-value Programmers](../webmv-for-multivalue-programmers.md) (a reference, the
steps of a conversion and a worked example), and keep [Appendix B](appendix-b-new-to-mv.md) at hand.

## Who it is for

- A person who knows a little programming, or none, and has to keep a small business's data in something sturdier than a
  spreadsheet.
- An experienced multivalue programmer coming from SD, QM or Pick. Each chapter that has something to tell you has a **Coming from
  MV** box: what changed, and why.

## The running example: a bicycle shop

One small business grows through the book into a working application: **customers**, **bikes and parts**, **orders with their
lines**, and **repairs**; later a form to take an order, a report that prints an invoice, a terminal screen and an AI helper. Every
chapter ends with the shop in a known state, so you can start at any chapter. The data is made up.

## How to read it

- In order the first time. Each chapter needs the ones before it, and says so at the top.
- **Do the "Try it" at the end of each section.** It takes a minute and is the point of the section.
- **Every example was run.** Each command and program in the book was run on the built `wmv`, and the output shown is the output it
  gave; a test runs them again, and a chapter whose examples fail is not published. The rules are in [STYLE.md](STYLE.md).
- **Every program is a file.** The programs are in [examples_bp](examples_bp/README.md), one file for each listing, so you can
  load and run them instead of typing. The ones that are meant to fail are in `examples_bp_errors`.
- The book describes only what is built. A feature that is not built is marked as such.

## The chapters

| | Chapter | State |
|---|---|---|
| 1 | [Why WebMV](01-why-webmv.md) | written |
| 2 | [Installing and your first database](02-installing.md) | outline only (needs a real machine to test) |
| 3 | [Records and files](03-records-and-files.md) | written |
| 4 | [Describing your data](04-describing-your-data.md) | written |
| 5 | [Asking questions](05-asking-questions.md) | written |
| 6 | [BASIC from the beginning](06-basic-from-the-beginning.md) | written (the language; chapter 7 is the half that uses records) |
| 7 | [BASIC with data](07-basic-with-data.md) | written |
| 8 | Forms and apps | coming |
| 9 | Code on events | coming (not yet built) |
| 10 | The table | coming (not yet built) |
| 11 | [Reports](11-reports.md) | written |
| 12 | Formulas | coming |
| 13 | The terminal | coming (not yet built) |
| 14 | [Working with AI](14-working-with-ai.md) | written |
| 15 | [Projects and deployment](15-projects-and-deployment.md) | written |
| 16 | [Security in practice](16-security-in-practice.md) | written |
| 17 | [Jobs and the scheduler](17-jobs-and-the-scheduler.md) | written |
| 18 | [Coming from multivalue](18-coming-from-multivalue.md) (a pointer to [WebMV for Multi-value Programmers](../webmv-for-multivalue-programmers.md)) | written |
| 19 | Running it | coming |
| 20 | [The web, JSON and the API](20-the-web-json-and-the-api.md) | written |
| 21 | [Testing your programs](21-testing-your-programs.md) | written |

Appendices: [A. Answers to the exercises](appendix-a-answers.md) (the written chapters); [B. New to a multivalue
developer](appendix-b-new-to-mv.md); a BASIC quick reference generated from `wmv basic describe`; the query language on one page;
the error codes. The last three are coming.

Example folders: [examples_bp](examples_bp/README.md) (every listing), `examples_bp_errors` (programs meant to fail),
`examples_bp_tests` (the test programs of chapters 18 and 21, run with `--project examples_bp`), `examples_mv` (the old SD files and
programs chapter 18 converts).

## Licence

The book is licensed CC BY-SA 4.0, like the reference documentation. WebMV itself is licensed separately.
