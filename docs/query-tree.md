Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# The query tree: a query as data

Every query sentence ([queries.md](queries.md)) is turned into one JSON **query tree** before it runs. The sentence is a view of
the tree: a sentence read into a tree and written out again gives the same tree. **Programs and AI assistants may send the tree
directly**, which avoids building sentences out of text. This page describes the tree.

How to get and send one:

- Every API answer to a sentence (`POST /dbs/{db}/query`, or `POST /dbs/{db}/query/explain`) carries the `tree` the program built. Run
  your sentence once, copy the tree, change the parts you need.
- Send a tree instead of a sentence: `POST /dbs/{db}/query` with `{"tree": {...}, "params": {...}, "format": "json"}`.
- From the command line (server stopped): `tfmd query main --tree FILE` where `FILE` holds the tree.

```
cat open.json
```

```
{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["AMOUNT"]}}],"where":{"test":{"quant":"any","expr":{"path":["STATUS"]},"op":"=","value":{"string":"PAID"}}}}
```

```
tfmd query main --tree open.json
```

```
ID    AMOUNT
----  ------
O2    250.50
1 record(s) listed
```

Members you leave out take their empty value, as above. A tree carries no character positions, so an error about a tree does not
say "at character 12": it names the word (`query.unknown_word: NOPE is not a field or relationship of ORDERS`, with nothing
to point at), and text that is not JSON is refused before anything runs (`the tree is not valid JSON: ... at byte 14`, exit 2).

Names in a tree are exactly what a sentence would hold: a field name of the base file, `ID`, a relationship name (forward:
the ref field; reverse: the reverse name), or a position (`F3`, `F3.2`, `F3.2.1`). A name is looked up in the base file only; each
step of a path after the first is looked up in the file the previous step arrived at.

## The query

```
{
  "verb":     "list" | "sort" | "count" | "count_distinct" | "sum" | "average" | "min" | "max" | "select",
  "file":     "ORDERS",
  "ids":      ["o001", ...] | null,     // record ids to visit, in this order; absent or null = no restriction (all records); [] = no records
  "using":    "open.orders" | null,     // a select list of this user, for this file
  "to":       "name" | null,            // select only: the list to make
  "columns":  [ Column, ... ],
  "where":    Condition | null,         // WHERE
  "when":     [ Condition, ... ],       // WHEN: filters the values of a group, never chooses records
  "sort":     [ { "expr": Expr, "desc": false, "explode": false }, ... ],   // BY / BY ... DESC / BY ... EXPLODE
                                                                            // + "natural": true  = BY ... NATURAL (text only; written only when true)
  "per":      [ { "expr": Expr, "explode": false }, ... ],                  // PER / PER ... EXPLODE
  "break_on": [ Expr, ... ],
  "det_supp": false, "id_supp": false,
  "sample":   n | null,                 // the first n in the requested order (the answer says "sample")
  "limit":    n | null,                 // the first n (the answer says "limited" when it cut)
  "heading":  "text" | null, "footing": "text" | null
}
```

`ids` is the only member where an empty list and a missing one differ: `"ids": []` names no records and the answer is empty - it is
never read as "all" (an agent that passes on an empty selection gets nothing, not the whole file). A list that is not strings is
refused. Selection clauses (`where`, `using`) still apply to the records `ids` names.

With no `columns`, `list` and `sort` give the id and every defined field in position order (for a file with no description: the id).
The id is the first column unless `id_supp` is set. An aggregate verb (`count`, `sum`, ...) gives one row, or one row per distinct
`per` key, ordered by the keys. `count_distinct` takes exactly one column; `sum` and `average` need numeric columns.

Example: the sentence `LIST ORDERS CUSTOMER.NAME AMOUNT WHERE STATUS = "OPEN" AND AMOUNT > 80 BY AMOUNT DESC LIMIT 5` becomes

```
{"verb":"list","file":"ORDERS","ids":null,"using":null,"to":null,
 "columns":[{"expr":{"path":["CUSTOMER","NAME"]}},{"expr":{"path":["AMOUNT"]}}],
 "where":{"and":[{"test":{"quant":"any","expr":{"path":["STATUS"]},"op":"=","value":{"string":"OPEN"}}},
                 {"test":{"quant":"any","expr":{"path":["AMOUNT"]},"op":">","value":{"number":"80"}}}]},
 "when":[],"sort":[{"expr":{"path":["AMOUNT"]},"desc":true,"explode":false}],"per":[],"break_on":[],
 "det_supp":false,"id_supp":false,"sample":null,"limit":5,"heading":null,"footing":null}
```

## A column

```
{ "expr": Expr, "as": "Name", "accum": ["sum","average","min","max"], "percent": true }
```

`as`, `accum` and `percent` may be left out. `accum` is the sentence's `TOTAL`, `AVERAGE`, `MIN` or `MAX` before a column; the results
appear on the total line and at each break. `percent` replaces each value by its percent of the column's total.

## An expression

```
{ "id": true }                                              the record id
{ "path": ["CUSTOMER", "NAME"] }                            CUSTOMER.NAME
{ "agg": "sum", "path": ["ORDERS_PLACED", "AMOUNT"] }       count | sum | average | min | max, per base record
{ "bucket": "month", "path": ["ORDER_DATE"] }               day | week (Monday) | month (2026-04) | quarter (2026-Q2) | year
```

The sentence `SUM ORDERS AMOUNT PER MONTH(ORDER_DATE)` has `"per":[{"expr":{"bucket":"month","path":["ORDER_DATE"]},"explode":false}]`.

**The fan-out rule.** An aggregate over a path that can give several values is computed **per record of the base file**. `count`
counts non-empty values (a target that does not exist is not a value); `sum` and `average` skip invalid values. A path with several
values gives a nested cell in the answer, never extra rows. Grouping (`per`) by such a path is the error `query.fan_out` unless you
ask for `"explode": true` (`PER ... EXPLODE`), which counts a record once per value.

## A condition

```
{ "and": [Condition, ...] }  |  { "or": [Condition, ...] }  |  { "not": Condition }
{ "group": { "path": ["ORDERS_PLACED"], "cond": Condition } }          ONE related record must satisfy the whole condition
{ "test": { "quant": "any" | "every" | "no", "expr": Expr, "op": Operator, "value": Value }   (or "values": [Value, ...])
```

**Another field instead of a value.** For `=` `<>` `<` `<=` `>` `>=`, a test names a field of the same record in `field_right` (its name,
or a path joined by the dot, `"CUSTOMER.CREDIT_LIMIT"`) and sends no `value`: a test sends one or the other. `quant` says which values of the left
field are meant, as above, and `quant_right` (`any`, `every`, `no`) which values of the right one.  Either word left out on a field that
holds several values is a bare list: read as `any` in a tree sent to the query API, refused naming `ANY` in a stored condition (a form's
`where`, `where_fixed`, a bulk plan, an MCP condition), as a bare list in a sentence is:

```
{"test": {"quant": "any", "expr": {"path": ["SHIPPED_QTY"]}, "op": "<", "field_right": "ORDERED_QTY"}}
{"field": "SHIPPED_QTY", "op": "<", "field_right": "ORDERED_QTY"}                       (the short form of the same test)
```

The sentence `WHERE SHIPPED_QTY < ORDERED_QTY` becomes the first. The short form also takes `value`, `values` and `quant`; it is read as the
same test. A condition stored from a sentence marks a right-hand list written with no word as `"bare_right": true`
([queries.md](queries.md#a-field-compared-with-another-field-of-the-same-record)).

A tree with an `and` inside an `or` is explicit about its grouping; the sentence has to use parentheses to say the same
(`query.mixed_and_or`). The sentence `WHERE ORDERS_PLACED.(AMOUNT > 100 AND STATUS = "PAID")` becomes a `group`; `WHERE NO CUSTOMER.STATE
= "NY"` becomes a `test` with `"quant":"no"`.

**Operators** (`op`): `=` `<>` `<` `<=` `>` `>=` (one `value`), `between` (two `values`, inclusive), `in` (`values`), `in_period` (a
`period`, below), `like` (`%` any run, `_` one character, `\` escapes), `regex` (unanchored), `is_true` (no operand: a boolean field's
value is true; any other field is `query.bare_field`) and `is_empty`, `is_missing`, `is_invalid` (no operand). `not_empty` is still read,
as `{"not": <the same test with is_empty>}` (with `"quant":"no"` it reads as `is_empty`), so a tree sent before keeps its meaning.
A test may carry `"natural": true`: its comparison takes the text of a text field in natural numeric order (digit runs by value,
[queries.md](queries.md#how-text-is-ordered-and-compared)) though the field is not itself `natural`; it never uses the field's
index, and on a field that is not text it is `query.natural_not_text`. The table source's paging uses it for a naturally sorted column.

**Several values.** `any` (the default) is true when any value satisfies the test; `every` is true when there is at least one value and
all satisfy it, **and false when there are none** (the tree for "or none" is an `or` with an `is_empty` test); `no` is true when none
does, and when there are none. The op `<>` with `any` is "some value differs" (false when there is no value). The sentence `f <> x` (with no
`ANY`, `EVERY` or `NO`) is **not** that: it is the tree `{"not": {"test": {"quant":"any", "expr": f, "op":"=", "value": x}}}`, true when no
value equals x (and when there are none), and the sentence `ANY f <> x` is the `<>` test with `"quant":"any"`. A comparison involving a
missing target or an invalid value is false, so `not` over it is true; `is_missing` and `is_invalid` find them. `is_empty` is true when
the path gives no value: nothing stored, or (through a relationship) a related record that is not there; an invalid value is a value.
The truth tables are in [queries.md](queries.md#several-values-any-default-every-no).

**A period.** `{"op":"in_period", "period": P}` tests a date or datetime field against a named period, in the database's time zone;
the sentence is `IN THIS MONTH` and the like ([queries.md](queries.md#dates-arithmetic-and-named-periods)). `P` is one of

```
{ "this": "week" | "month" | "quarter" | "year" }            the one that holds today (weeks start on Monday)
{ "last": "week" | "month" | "quarter" | "year" }            the one before it
{ "last": 30, "unit": "day" | "week" | "month" | "quarter" | "year" }   the n units that end today, today included
{ "month": { "string": "2026-04" } }                          a calendar month: the year is required ({ "param": "m" } too)
{ "year": { "number": "2026" } }                              a calendar year ({ "param": "y" } too)
```

The period is the range `first day` to `last day`, both included: the same test as `between` over those days (for a datetime, from
the start of the first local day to the last second of the last). `"last": 3` (a number) needs `unit`; `"last": "month"` (a name) is the
previous calendar month, and `"last": 1, "unit": "month"` the month that ends today.

## A value

```
{ "string": "text" }  |  { "number": "12.50" }  |  { "bool": true }  |  { "param": "name" }
{ "today": -30 }  (TODAY - 30, in the database's time zone)  |  { "now": true }
{ "today": -1, "unit": "month" }  (TODAY - 1 MONTH; unit is day | week | month | year)
```

`today` with a `unit` is date arithmetic: `"unit"` is `day` (the default), `week` (7 days), `month` or `year` (12 months), and a sentence's
`TODAY - 2 WEEKS` is `{"today": -14}`, `TODAY - 1 YEAR` is `{"today": -12, "unit": "month"}`. A month keeps its day of the month, or the last
day of a shorter month. `today` is a value for a date or datetime field only.

A value is typed by the field it meets: a string must be a valid value of the field's type (dates and times as ISO text, or as the stored digits `YYYYMMDD`, `HHMMSSCC`, `YYYYMMDDHHMMSSCC`, which mean the same; a date given
to a datetime field means the start of that day in UTC). A number or text that does not fit is an error naming the field. A `param`
takes its value from `params` and is never part of the text, so it cannot change the query.

## The answer

```
{ "columns": [ { "name", "heading", "type", "many" } ],   // JSON uses names, never headings
  "rows": [ [cell, ...], ... ],
  "row_count": n, "rows_held": n, "offset": n,
  "totals": [ { "column", "function", "value" } ],
  "subtotals": [ { "after_row", "key", "values": [...] } ],
  "warnings": [ "text", ... ],
  "heading", "footing", "sample", "limited", "selected": { "list", "file", "count" },
  "tree": { ... }, "plan": { "strategy" }, "result_id", "expires_at", "next" }
```

Over the API a decimal is a string at its column's scale (`"100.00"`; the command line prints the number), an `integer` is a JSON number, a boolean is `true` or `false`, empty is `null`, several values are an
array (subvalues a nested array), everything else a string. `warnings` appears when the query ran but probably is not what you meant
(for example `= "Z*"`). A sorted, grouped or large answer is held by the server for 15 minutes (`expires_at`) and paged: `next` is the cursor of the next
page (asked for with `GET /dbs/{db}/results/{result_id}?cursor=NEXT`), or `null` at the end.

## Errors

`{ "code", "message", "position": {"offset","length"}, "suggestions": [...] }` - over HTTP the same members come back in a
`problem+json` document. `position` is absent for a tree. The codes are listed in [queries.md](queries.md); the ones a tree meets
most are `query.tree` (the tree itself is malformed), `query.unknown_word`, `query.path`, `query.type`, `query.fan_out` and
`query.param_missing`.

## The plan (`--explain`)

`tfmd query run 'sentence' --explain --db DB` and `POST /dbs/{db}/query/explain` give the plan instead of running the query:

```
{"file":"ORDERS","strategy":"index","candidates":[{"kind":"equality","field":"STATUS","probe":2,"probe_capped":false,"chosen":true,"note":""}],"base_file_probe":5,"base_file_probe_capped":false,"every_candidate_rechecked":true,"materialised_sort":false,"notes":["equality on STATUS gave 2 candidate(s)"]}
```

`strategy` is `ids`, `index`, `relationship index` or `scan`. A `probe` is a count of candidate records, stopped at 5000 so it never
costs more than that.

## Changing the catalog is also data

The catalog accepts one change at a time as a small JSON document - `POST /dbs/{db}/catalog/changes`, the same operations
`tfmd catalog` runs ([catalog.md](catalog.md), [api.md](api.md)): `create_file`, `describe_file`, `define_field`, `alter_field`,
`retype_field`, `drop_field`, `set_checked`, `index`, `build_index`, `rename_id`, `timezone`. Each is one
audited transaction. Administrators only: `set_checked`, `drop_field`, `rename_id`, `timezone`, `retype_field` with
`apply`, and `index` with `on: false`.

(Computed fields and saved lists, when they arrive, will add members to the tree; they are **planned** and not part of it today.)
