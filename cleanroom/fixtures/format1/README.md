# The format-1 fixture (made 24 Nov 2026) - NEVER REGENERATE

The storage step's acceptance database (`shared/storage-step.md` 8: *"a format-1 fixture made by the archived old build and committed
as binary, never regenerated"*).  Made once by `verifier/make-format1-fixture.py` with a release build of commit **38557ea**
(`git archive 38557ea`, built apart from the live tree), into an empty directory: 79 steps, 0 failed (`MANIFEST.json` lists each).

- `data/` - the three databases (`system`, `main`, `blocker`) as format 1 left them: data, key, audit, archive and lock files.
- `master.hex` - a **made-up test master key**, for this fixture only; it protects nothing real.
- `dump-*.txt`, `catalog-main.json` - `tfmd dump` / `catalog show` output taken at the end: the independent record of what is
  stored, to compare with after the move.
- The fixture's own made-up passwords are in the maker script.

What `main` holds: an encrypted field, a sensitive encrypted file, an alias, a group, a multivalued field outside a group, an index
left building, a computed field, dates / times / datetimes with millisecond fractions, invalid values (record O5), an NFD id on an
encrypted record and on a ref, a decrypt grant by position, two deployments (one live, one candidate), a trusted program (definer
rights), an app audience, a bulk undo and a pending bulk plan, two tokens, a pending agent approval, per-database
switches, a time zone; the system database: a locked-out user, TOTP steps, an admin password, a user named `format`, a system
setting, a job with one run.  `blocker` holds what must **refuse** the move: a multi2 field outside any group, and a time with six
fraction digits.

**Not in it** (found when the S2 check was written, 24 Nov 2026): a stored saved list - the maker's `SELECT ... TO open.list SAVE`
step answered 200, but on this build such a list is held for the session and expires (`tfmd lists main list`: "no saved lists");
permanent lists were not built.  `MANIFEST.json` still marks that step ok, as it was answered.

To use it, copy the whole directory to a scratch place first - opening it changes it.  SHA-256 of every file at the time it was made:

```
baf3a43bc80995f7...  catalog-main.json        899c124d22fb5952...  data/main.tfmd
55052497e7e281a6...  data/system.tfmd         f8f9c9cdafe225a5...  data/blocker.tfmd
22757f00fcaa2d15...  data/main.wal-archive    5cafc8ec308bcb8d...  data/system.wal-archive
2256591947e10ca2...  data/main.audit          e3fd05c93f73c1a4...  data/system.audit
f776678cd75d7c7a...  MANIFEST.json            73e56b1cacb8b400...  master.hex
```
(The full list: `SHA256SUMS` beside this file.)
