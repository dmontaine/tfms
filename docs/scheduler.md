<!--
tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
-->

# The scheduler

A **job** runs a deployed BASIC program inside the server - by hand, or on a schedule - as the person who defined it, with that
person's grants as they stand when it runs. Every run is kept with its output and audited. No job exists until someone makes one.
This page covers schedules and what happens when a run goes wrong. Examples were run on the built `tfmd` against a database whose
time zone is `Europe/Paris`.

## Schedules

A schedule is one line of text, checked when it is saved. A bad one is refused with the reason, and nothing is saved.

| Form | Meaning |
|---|---|
| `every N minutes` / `every N hours` | N minutes (1-1440) or hours (1-168) of elapsed time between runs |
| `hourly at :MM` | every hour at minute MM |
| `daily HH:MM` | every day |
| `weekdays HH:MM` | Monday to Friday |
| `weekly mon[,wed,...] HH:MM` | on the named days (`mon tue wed thu fri sat sun`, or the full names) |
| `monthly D HH:MM` | on day D of each month, 1 to 28, or `last` for the last day (28, 29, 30 or 31) |
| `once YYYY-MM-DD HH:MM` | one time; a time already past is refused |
| ... `between HH:MM and HH:MM` | **a window** on any repeating form: runs only inside it, both ends included |

Times are the **database's time zone** (`tfmd catalog timezone`). Case and extra spaces do not matter; `tfmd job list` shows each
schedule in its plain form. Days 29-31 are not offered for `monthly` because they would skip months: use `last`.

**Windows.** `every 15 minutes between 08:00 and 09:00` runs at 08:00, 08:15, 08:30, 08:45 and 09:00 each day: the runs are laid out
from the window's start. A window may cross midnight (`hourly at :15 between 22:00 and 02:00`). `daily`, `weekdays`, `weekly` and
`monthly` accept a window only when their time is inside it (otherwise the refusal says it would never run); `once` takes none.

### Summer time

- A time that **does not exist** that day (the clock jumps over it) runs at the first valid minute after the jump.
- A time that **happens twice** (the clock goes back) runs **once**, at its first occurrence.
- `every N minutes|hours` without a window counts elapsed time, so a clock change does not move it.

```
$ tfmd job next --schedule "daily 02:30" --from "2026-03-28 12:00" --count 3 --db main
2026-03-29 03:00 +02:00          (02:30 did not exist on 29 March: the clock went 02:00 -> 03:00)
2026-03-30 02:30 +02:00
2026-03-31 02:30 +02:00
$ tfmd job next --schedule "daily 02:30" --from "2026-10-24 12:00" --count 3 --db main
2026-10-25 02:30 +02:00          (02:30 happened twice on 25 October: once, the first)
2026-10-26 02:30 +01:00
2026-10-27 02:30 +01:00
```

## The command line

```
tfmd job schedule ID PROGRAM --db DB --user USER [--schedule "TEXT" | --every SECONDS | --daily HH:MM]
        [--arg TEXT]... [--time-seconds N] [--output-bytes N] [--missed skip|run-once] [--retries N] [--retry-wait SECONDS]
tfmd job next [ID] --db DB [--schedule "TEXT"] [--count N] [--from "YYYY-MM-DD HH:MM"]
```

`--every SECONDS` and `--daily HH:MM` still work. Give one of the three.

**`job schedule` shows the next five run times before it saves:**

```
$ tfmd job schedule nightly report --db main --user alice --schedule "weekdays 06:30" --retries 2 --retry-wait 30 --missed run-once --time-seconds 60
schedule: weekdays 06:30  (time zone Europe/Paris)
the next run times:
  2026-11-25 06:30 +01:00
  2026-11-26 06:30 +01:00
  2026-11-27 06:30 +01:00
  2026-11-30 06:30 +01:00
  2026-12-01 06:30 +01:00
job nightly defined: report as alice
```

A refusal prints the reason and saves nothing (exit status 1):

```
$ tfmd job schedule bad report --db main --user alice --schedule "daily 25:00"
tfmd job: the schedule is refused: "25:00" is not a time: write HH:MM, 00:00 to 23:59
$ tfmd job schedule backup report --db main --user alice --schedule "once 2020-01-01 00:00"
tfmd job: the schedule is refused: that time has already passed, so it would never run
$ tfmd job next --db main --schedule "monthly 31 09:00"
tfmd job: the schedule is refused: "31" is not a day of the month: monthly takes 1 to 28, or `last` (29 to 31 would skip months)
$ tfmd job next --db main --schedule "daily 09:00 between 10:00 and 18:00"
tfmd job: the schedule is refused: 09:00 is outside the window 10:00 to 18:00: it would never run
$ tfmd job next --db main --schedule "every 5 days"
tfmd job: the schedule is refused: every 5 days: the unit is minutes or hours, not "days"
```

**`job next`** prints run times, one per line, as `YYYY-MM-DD HH:MM +HH:MM` in the database's time zone (the offset is the zone's
at that moment, so summer time shows). It takes either a job id or `--schedule "TEXT"` to preview a schedule before defining
it (never both). `--count N` (1-100, default 5) says how many; `--from "YYYY-MM-DD HH:MM"` is a moment in the database's time
zone (default: now), which lets you check a schedule on a fixed date such as a clock-change day. The times are strictly after the
moment. A moment that happens twice is its first occurrence.

```
$ tfmd job next --db main --schedule "monthly last 23:30" --from "2028-02-01 00:00" --count 3
2028-02-29 23:30 +01:00
2028-03-31 23:30 +02:00
2028-04-30 23:30 +02:00
$ tfmd job next --db main --schedule "every 15 minutes between 08:00 and 09:00" --from "2026-06-10 08:50" --count 4
2026-06-10 09:00 +02:00
2026-06-11 08:00 +02:00
2026-06-11 08:15 +02:00
2026-06-11 08:30 +02:00
$ tfmd job next --db main --schedule "hourly at :15 between 22:00 and 02:00" --from "2026-06-10 21:00"
2026-06-10 22:15 +02:00
2026-06-10 23:15 +02:00
2026-06-11 00:15 +02:00
2026-06-11 01:15 +02:00
2026-06-11 22:15 +02:00
$ tfmd job next --db main --schedule "weekly mon,fri 09:30" --from "2026-06-12 10:00" --count 3
2026-06-15 09:30 +02:00
2026-06-19 09:30 +02:00
2026-06-22 09:30 +02:00
$ tfmd job next nightly --db main --count 3 --from "2026-03-27 07:00"
2026-03-30 06:30 +02:00
2026-03-31 06:30 +02:00
2026-04-01 06:30 +02:00
```

`tfmd job list` shows each job's schedule, next run time and failure rules:

```
hb	report	alice	every 90 s	next 2026-11-24 10:05 +01:00	missed skip, retries 0
nightly	report	alice	weekdays 06:30	next 2026-11-25 06:30 +01:00	missed run once, retries 2
```

`tfmd job runs ID` also lists skipped and retried runs (below). The job routes of the API accept a schedule as text too
(`"schedule": "weekdays 06:30"`), as well as the older `{"every_seconds": N}` and `{"daily": "HH:MM"}` forms ([below](#through-the-api)).

## When things go wrong

Each is a stated rule, chosen per job, and each leaves a record: a run record in the job's history and an audit entry, like a run.

| Case | Rule |
|---|---|
| **Overlap** | A run still going when the next time comes is **not** started again. A `skipped` record (`job.skipped.overlap`) is made and the job moves on to its next time. |
| **Missed runs** (the server was down) | `--missed skip` (the default): the run is skipped and recorded (`job.skipped.missed`). `--missed run-once`: **one** run on start. Never a burst of catch-up runs, however many times were missed. A time less than two minutes late is not "missed": it is a late tick and simply runs. |
| **Retries** | None by default. `--retries N` (0-10) tries a failed or timed-out **scheduled** run again after `--retry-wait` seconds (default 60), doubling each time (never above a day): 60 s, 120 s, 240 s, ... If the next scheduled time comes first, that one takes over and the count starts again. A success clears the count. A run started by hand is never retried. Each retry is a run record with its try number (`retry 1`, `retry 2` in `tfmd job runs`) and the audit entry of the failing run names the retry coming and its time. |
| **Time limit** | `--time-seconds N` per run (fractions allowed; default 300, 5 minutes). A run over it is stopped and recorded with status `timeout` (error code `sys.limit.time`); a timeout counts as a failure for retries. |

A run record's `status` is `ok`, `error`, `timeout` or `skipped`.

**Where it runs.** The running server's scheduler looks at every database once a second and applies all four rules: an overlapping time or a
missed one is recorded as a `skipped` run, a run started by the scheduler has the trigger `schedule` (`schedule (missed)` for the one run of
`run once`), and only a run with that trigger is retried. The time limit holds in every run (the scheduler's, `tfmd job run`, the API's run route).

## Through the API

The same jobs are defined, changed and read over HTTP ([api.md](api.md#jobs)): `POST /dbs/{db}/jobs` takes the schedule as text
(`"schedule": "weekdays 06:30"`) and `missed`, `retries` and `retry_wait_seconds`; `PATCH /dbs/{db}/jobs/{id}` changes them (defining a job that exists is `409 job.exists`); a job reads back
with `schedule_text`, its `policy` (including `attempt`, the retries made for the failure now being retried), the database's `timezone` and
`next_runs`; `GET /dbs/{db}/jobs/{id}/next?count=5&from=2026-11-27T12:00:00Z` lists the next times (`from` is an RFC 3339 instant; the answer is
`{"items": [...]}`, each as `{"at": "2026-11-30T05:30:00.000Z", "local": "2026-11-30 06:30"}`: `at` in UTC, `local` on the database's clock).
A run record shows `attempt` and the statuses `timeout` and `skipped`, with `started_at` and `finished_at`. A job's time limit is
`time_seconds` (fractions allowed) and a job's times are `created_at`, `next_at` and `last_run_at`.

```
POST /api/v1/dbs/main/jobs  {"id":"nightly","program":"report","schedule":"weekdays 06:30","missed":"run once","retries":2,"retry_wait_seconds":30}
-> 201 {"id":"nightly", ..., "schedule_text":"weekdays 06:30", "policy":{"missed":"run once","retries":2,"retry_wait_seconds":30,"attempt":0},
        "next_at":"2026-11-30T05:30:00.000Z",
        "next_runs":[{"at":"2026-11-30T05:30:00.000Z","local":"2026-11-30 06:30"}, ...]}
```

A job reads and writes exactly the files its owner's grants reach, read when it runs: once the owner's grant names any file, a file it
does not name (or names with no rights, `--file ORDERS=`) is refused inside the job (`File ORDERS: bob may not read it`, the run is
`error`), and a right the grant leaves out (a write on a file narrowed to `read`) is refused the same way ([security.md](security.md)).

A job changed over the API runs as the person who changed it, and the person who defined it first is no longer its owner: a job never runs
with more rights than the last person to touch its definition.

Not in this stage: chains, notices, the studio's Jobs page, system jobs, scheduling in a grid.
