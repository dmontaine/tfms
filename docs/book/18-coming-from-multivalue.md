Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Chapter 18. Coming from multivalue

**Goal.** By the end of this chapter you have taken one small old multivalue application - two files, their dictionaries and three
BASIC programs - and moved it to tfmd, step by step. You know what each tool did for you, what it left for a person to decide, and
what it never does.

**What you need.** The tfmd program on your path, and a terminal in the folder `docs/book` of the book. The old application is in
[examples_mv](examples_mv/make_sd_files.py) (the data, made by a script) and `examples_mv/BP` (the programs). Chapters 3 to 6 help
(records, the catalog, queries, BASIC), and the reference guide [coming from multivalue](../coming-from-multivalue.md) holds the same
steps as a list for any multivalue system. Every command below runs from the folder `docs/book`. The commands write to a folder
`work`; remove it when you have finished.

## 18.1 The application to convert

The bicycle shop kept its data in an SD system, in the style of Pick, UniVerse or QM. It has two files and, for each, a **dictionary**
(the old description of the fields):

| File | Fields (position) |
|---|---|
| `CUSTOMER` | `NAME` (1), `STATE` (2), `SINCE` (3, a date), `PHONE` (4, many values), `CREDIT.LIMIT` (5, money), `TAX.ID` (6) |
| `ORDERS` | `CUSTOMER` (1), `ORDER.DATE` (2, a date), `STATUS` (3), and the order lines: `LINE.SKU`, `LINE.QTY`, `LINE.PRICE` (4, 5 and 6, many values each, kept together by the association `LINES`) |

Two of the dictionary items are calculated: `NAME.UP` and `SHORT.NAME` in `CUSTOMER`. The old forms are in the data too:

- a date is a **day number**, the count of days since 31 December 1967 (`21276` is 1 April 2026);
- money is a **scaled integer**: `449.99` is stored as `44999`, and the dictionary says so with the conversion `MD2`;
- the order lines are three lists of values that line up by position.

There are three programs in `examples_mv/BP`. `order.total.bas` prints one order and its total, `open.orders.bas` lists the open
orders and `credit.check.bas` is a subroutine that takes an amount from a customer's credit. Each section below shows the one it
converts.

An SD file is a directory of binary files, so it cannot be printed in a book. If you have an SD system, use your own files. For the
book, a script writes small ones.

```tfmd-run
python3 examples_mv/make_sd_files.py work/sd
```

```output
wrote CUSTOMER, ORDERS and their dictionaries (and the two .IMPORT.DIC copies) in work/sd
```

The script made `CUSTOMER`, `ORDERS` and their dictionaries `CUSTOMER.DIC` and `ORDERS.DIC`. It also made two copies of a dictionary
with one item left out; section 18.4 says why. The data holds two mistakes of the kind every old file collects: order `O5` has the
text `soon` where a date should be, and it names a customer, `C9999`, who does not exist.

**Try it.** Look at the two dictionaries' idea of a field: in a dictionary, the item `ORDER.DATE` says "position 2, conversion `D4/`,
heading `Date`". Find the words that tell tfmd the same in section 18.3.

## 18.2 Look before you import

`tfmd dump --sd` reads an SD file and prints it as tfmd would store it, without writing anything. It is the safe first look.

```tfmd-run
tfmd dump --sd work/sd/CUSTOMER
tfmd dump --sd work/sd/ORDERS
```

```output
{"id":"C1001","fields":[[["Zürich Bikes"]],[["CA"]],[["21200"]],[["555-0101"],["555-0102"]],[["500000"]],[["12-3456789"]]]}
{"id":"C1002","fields":[[["Acme Tools"]],[["NY"]],[["21236"]],[["555-0201"]],[["150000"]],[["98-7654321"]]]}
{"id":"C1003","fields":[[["Blue Fox"]],[["CA"]],[["21246"]],[["555-0301"],["555-0302"],["555-0303"]],[["250050"]],[["45-1234567"]]]}
{"id":"C1004","fields":[[["Rapid Wheels"]],[["WA"]],[["21262"]],[[""]],[["0"]],[[""]]]}
{"id":"O1","fields":[[["C1001"]],[["21276"]],[["OPEN"]],[["BIKE-R56"],["HELMET-L"]],[["1"],["2"]],[["44999"],["3500"]]]}
{"id":"O2","fields":[[["C1001"]],[["21284"]],[["PAID"]],[["LOCK-U"]],[["3"]],[["1995"]]]}
{"id":"O3","fields":[[["C1003"]],[["21285"]],[["OPEN"]],[["TYRE-700"],["TUBE-700"]],[["2"],["4"]],[["2850"],["625"]]]}
{"id":"O4","fields":[[["C1002"]],[["21287"]],[["PAID"]],[["PUMP-F"]],[["1"]],[["2400"]]]}
{"id":"O5","fields":[[["C9999"]],[["soon"]],[["open"]],[["BELL-1"]],[["12"]],[["450"]]]}
```

The separators of the old file (the bytes 254, 253 and 252) are now the three nested lists of a tfmd record: fields, values,
subvalues. The text is UTF-8: `Zürich` came through whole. The date `21200` and the money `500000` are still the old forms. Importing
the data alone would keep them as they are.

**Try it.** Find the three phone numbers of `C1003` in the output, and say which list they are in.

## 18.3 Look at what the dictionary would become

Give `conv` the dictionary with `--dict` and add `--dry-run`, and it reports what it would make, writing nothing.

```tfmd-run
tfmd conv --dict work/sd/CUSTOMER.DIC --dry-run work/sd/CUSTOMER
```

```output
dictionary import of CUSTOMER from work/sd/CUSTOMER.DIC (dry run: nothing was written)
data: read 4, written 4, skipped 0
summary: 6 field(s), 0 group(s), 2 computed field(s) needing review (0 of them views of a field), 0 item(s) not created, 0 ref suggestion(s)
fields that would be created (described, none enforced):
  NAME pos 1 text single from NAME: no conversion and not right-justified: text
  STATE pos 2 text single from STATE: no conversion and not right-justified: text
  SINCE pos 3 date single from SINCE: D4/: day numbers become dates (stored as YYYYMMDD); display pattern legacy conversion: D4/; 4 converted, 0 kept as is
  PHONE pos 4 text multi from PHONE: no conversion and not right-justified: text
  CREDIT_LIMIT pos 5 number(2) single from CREDIT.LIMIT: MD2: stored integers become decimals with 2 place(s); 4 converted, 0 kept as is
  TAX_ID pos 6 text single from TAX.ID: no conversion and not right-justified: text
computed fields (all marked needs review):
  NAME_UP text from NAME.UP: I-type: no conversion = UPCASE(@RECORD<1>); compiles
  SHORT_NAME text from SHORT.NAME: I-type: no conversion = @RECORD<1>[1,10]; does not compile (B0191: the substring s[...] is removed: write left(s, n) or mid(s, start, n); `tfmd basic convert` rewrites it (in: @RECORD<1>[1,10])); kept with its error
notes:
  @ID (position 0) is the id column's heading ("Cust#"): the id is headed ID
review (5 item(s) need a person):
  CREDIT.LIMIT was renamed CREDIT_LIMIT: the dot means only "a member of", so names hold none (letters, digits and '_')
  TAX.ID was renamed TAX_ID: the dot means only "a member of", so names hold none (letters, digits and '_')
  SINCE: the conversion "D4/" has no direct equivalent: kept as a `legacy conversion` display pattern
  NAME.UP was renamed NAME_UP: the dot means only "a member of", so names hold none (letters, digits and '_')
  SHORT.NAME was renamed SHORT_NAME: the dot means only "a member of", so names hold none (letters, digits and '_')
catalog check would report 0 value(s) that do not fit their field's type (counted from the converted values)
next steps:
  tfmd catalog check CUSTOMER --db DB   (every value that does not fit its field, by field)
  tfmd catalog checked CUSTOMER NAME on --db DB   (turn enforcement on for a field that reports no violation; imported fields arrive unchecked)
  read the review items, the computed fields marked needs review, and the ref suggestions above; none of them was applied for you
```

Read it as a list of decisions that were made for you, each with its reason.

- **Each `D` item became one field**, with a **type** in place of a conversion code. `MD2` became `number(2)`, a number with exactly two
  decimals, and the stored `500000` will be `5000.00`. `D4/` became `date`, and a day number will be stored as `YYYYMMDD` (`20260115`).
  A value with no conversion is `text`.
- **A name holds no dot**, so `CREDIT.LIMIT` is `CREDIT_LIMIT`. Each rename is listed, so that you can find the places that use the old
  name.
- **A calculated item (`I` type) became a computed field**, marked `needs review`. `SHORT_NAME` uses `[1,10]`, which tfmd's language
  does not have; the import kept it with its error and did not drop it.
- **Nothing is enforced.** Every field arrives unchecked, because an import never refuses data.

The same for the orders:

```tfmd-run
tfmd conv --dict work/sd/ORDERS.DIC --dry-run work/sd/ORDERS
```

```output
dictionary import of ORDERS from work/sd/ORDERS.DIC (dry run: nothing was written)
data: read 5, written 5, skipped 0
summary: 6 field(s), 1 group(s), 0 computed field(s) needing review (0 of them views of a field), 0 item(s) not created, 0 ref suggestion(s)
fields that would be created (described, none enforced):
  CUSTOMER pos 1 text single from CUSTOMER: no conversion and not right-justified: text
  ORDER_DATE pos 2 date single from ORDER.DATE: D4/: day numbers become dates (stored as YYYYMMDD); display pattern legacy conversion: D4/; 4 converted, 1 kept as is, 1 not valid for date
  STATUS pos 3 text single from STATUS: no conversion and not right-justified: text
  LINE_SKU pos 4 text multi group LINES from LINE.SKU: no conversion and not right-justified: text
  LINE_QTY pos 5 integer multi group LINES from LINE.QTY: MD0: whole numbers; 7 converted, 0 kept as is
  LINE_PRICE pos 6 number(2) multi group LINES from LINE.PRICE: MD2: stored integers become decimals with 2 place(s); 7 converted, 0 kept as is
groups (associations, and one for each field with subvalues in none):
  LINES: LINE_SKU, LINE_QTY, LINE_PRICE
notes:
  @ID (position 0) is the id column's heading ("Order#"): the id is headed ID
review (6 item(s) need a person):
  ORDER.DATE was renamed ORDER_DATE: the dot means only "a member of", so names hold none (letters, digits and '_')
  LINE.SKU was renamed LINE_SKU: the dot means only "a member of", so names hold none (letters, digits and '_')
  LINE.QTY was renamed LINE_QTY: the dot means only "a member of", so names hold none (letters, digits and '_')
  LINE.PRICE was renamed LINE_PRICE: the dot means only "a member of", so names hold none (letters, digits and '_')
  ORDER_DATE: the conversion "D4/" has no direct equivalent: kept as a `legacy conversion` display pattern
  ORDER_DATE: 1 value(s) did not convert and were left as they were (e.g. O5: "soon"): they are invalid until fixed
catalog check would report 1 value(s) that do not fit their field's type (counted from the converted values)
next steps:
  tfmd catalog check ORDERS --db DB   (every value that does not fit its field, by field)
  tfmd catalog checked ORDERS CUSTOMER on --db DB   (turn enforcement on for a field that reports no violation; imported fields arrive unchecked)
  read the review items, the computed fields marked needs review, and the ref suggestions above; none of them was applied for you
```

- **The association `LINES` became a group**: the three fields that were kept together by an association name are kept together
  here, so that the first quantity still belongs to the first price.
- **The date `soon` was not converted.** It stays as it was, and the report counts it. It is data, and tfmd never throws data away or
  guesses what it meant. Section 18.5 finds it again.
- **`CUSTOMER` is plain text.** The import describes position 1 as a text field, although its values are the ids of customers. The
  import does not make references. It is your decision, and section 18.4 takes it.

**Try it.** Run the same two commands for the other files, and find the line that counts converted and kept values for `LINE_PRICE`.

## 18.4 Import the data and the dictionaries

Two things in these dictionaries are better described by you than by the import:

- `CUSTOMER` in `ORDERS` should be a **reference** to the customer file, so that a query can follow it. The import can only make a
  text field there. `tfmd catalog drop FILE FIELD --db DB` removes a described field, but a position is never given to a second field, so
  the position cannot become a reference afterwards.
- `TAX.ID` in `CUSTOMER` should be an **encrypted** field. The import does not encrypt, and a field that is already described stays as
  it is.

So the import is given a copy of each dictionary with that one item left out, and you describe those two positions yourself. (In an
SD system you would copy the dictionary file and delete the item.) The copies are the files `CUSTOMER.IMPORT.DIC` and
`ORDERS.IMPORT.DIC` that the script made.

First make an empty database. The folder holds secrets, so it is private to you.

```tfmd-run
mkdir -m 700 work/data
tfmd db create shop --data-dir work/data
```

```output
made master key file work/data/system.master (a development convenience: keep it apart from the data)
created database shop
```

Then import. `--into shop` puts the file in that database, and the file keeps the name of the source:

```tfmd-run
tfmd conv --key-file work/data/system.master --data-dir work/data --dict work/sd/CUSTOMER.IMPORT.DIC work/sd/CUSTOMER --into shop
```

```output
dictionary import of CUSTOMER from work/sd/CUSTOMER.IMPORT.DIC
data: read 4, written 4, skipped 0
summary: 5 field(s), 0 group(s), 2 computed field(s) needing review (0 of them views of a field), 0 item(s) not created, 0 ref suggestion(s)
fields created (described, none enforced):
  NAME pos 1 text single from NAME: no conversion and not right-justified: text
  STATE pos 2 text single from STATE: no conversion and not right-justified: text
  SINCE pos 3 date single from SINCE: D4/: day numbers become dates (stored as YYYYMMDD); display pattern legacy conversion: D4/; 4 converted, 0 kept as is
  PHONE pos 4 text multi from PHONE: no conversion and not right-justified: text
  CREDIT_LIMIT pos 5 number(2) single from CREDIT.LIMIT: MD2: stored integers become decimals with 2 place(s); 4 converted, 0 kept as is
computed fields (all marked needs review):
  NAME_UP text from NAME.UP: I-type: no conversion = UPCASE(@RECORD<1>); compiles
  SHORT_NAME text from SHORT.NAME: I-type: no conversion = @RECORD<1>[1,10]; does not compile (B0191: the substring s[...] is removed: write left(s, n) or mid(s, start, n); `tfmd basic convert` rewrites it (in: @RECORD<1>[1,10])); kept with its error
notes:
  @ID (position 0) is the id column's heading ("Cust#"): the id is headed ID
review (4 item(s) need a person):
  CREDIT.LIMIT was renamed CREDIT_LIMIT: the dot means only "a member of", so names hold none (letters, digits and '_')
  SINCE: the conversion "D4/" has no direct equivalent: kept as a `legacy conversion` display pattern
  NAME.UP was renamed NAME_UP: the dot means only "a member of", so names hold none (letters, digits and '_')
  SHORT.NAME was renamed SHORT_NAME: the dot means only "a member of", so names hold none (letters, digits and '_')
catalog check: 4 record(s), 0 value(s) that do not fit their field's type
next steps:
  tfmd catalog check CUSTOMER --db shop   (every value that does not fit its field, by field)
  tfmd catalog checked CUSTOMER NAME on --db shop   (turn enforcement on for a field that reports no violation; imported fields arrive unchecked)
  read the review items, the computed fields marked needs review, and the ref suggestions above; none of them was applied for you
```

```tfmd-run
tfmd conv --key-file work/data/system.master --data-dir work/data --dict work/sd/ORDERS.IMPORT.DIC work/sd/ORDERS --into shop
```

```output
dictionary import of ORDERS from work/sd/ORDERS.IMPORT.DIC
data: read 5, written 5, skipped 0
summary: 5 field(s), 1 group(s), 0 computed field(s) needing review (0 of them views of a field), 0 item(s) not created, 0 ref suggestion(s)
fields created (described, none enforced):
  ORDER_DATE pos 2 date single from ORDER.DATE: D4/: day numbers become dates (stored as YYYYMMDD); display pattern legacy conversion: D4/; 4 converted, 1 kept as is, 1 not valid for date
  STATUS pos 3 text single from STATUS: no conversion and not right-justified: text
  LINE_SKU pos 4 text multi group LINES from LINE.SKU: no conversion and not right-justified: text
  LINE_QTY pos 5 integer multi group LINES from LINE.QTY: MD0: whole numbers; 7 converted, 0 kept as is
  LINE_PRICE pos 6 number(2) multi group LINES from LINE.PRICE: MD2: stored integers become decimals with 2 place(s); 7 converted, 0 kept as is
groups (associations, and one for each field with subvalues in none):
  LINES: LINE_SKU, LINE_QTY, LINE_PRICE
notes:
  @ID (position 0) is the id column's heading ("Order#"): the id is headed ID
review (6 item(s) need a person):
  ORDER.DATE was renamed ORDER_DATE: the dot means only "a member of", so names hold none (letters, digits and '_')
  LINE.SKU was renamed LINE_SKU: the dot means only "a member of", so names hold none (letters, digits and '_')
  LINE.QTY was renamed LINE_QTY: the dot means only "a member of", so names hold none (letters, digits and '_')
  LINE.PRICE was renamed LINE_PRICE: the dot means only "a member of", so names hold none (letters, digits and '_')
  ORDER_DATE: the conversion "D4/" has no direct equivalent: kept as a `legacy conversion` display pattern
  ORDER_DATE: 1 value(s) did not convert and were left as they were (e.g. O5: "soon"): they are invalid until fixed
catalog check: 5 record(s), 1 value(s) that do not fit their field's type
  e.g. ORDERS O5: ORDER_DATE holds 'soon', which is not a valid date
next steps:
  tfmd catalog check ORDERS --db shop   (every value that does not fit its field, by field)
  tfmd catalog checked ORDERS STATUS on --db shop   (turn enforcement on for a field that reports no violation; imported fields arrive unchecked)
  read the review items, the computed fields marked needs review, and the ref suggestions above; none of them was applied for you
```

The old file was **not changed**: the import opens it read-only. The data is now in `shop`, with the dates and money converted.

```tfmd-run
tfmd query run 'LIST ORDERS' --data-dir work/data --key-file work/data/system.master --db shop
```

```output
ID    Date        Status  Item                 Qty          Price
----  ----------  ------  ------------------  ----  -------------
O1    2026-04-01  OPEN    BIKE-R56, HELMET-L  1, 2  449.99, 35.00
O2    2026-04-09  PAID    LOCK-U                 3          19.95
O3    2026-04-10  OPEN    TYRE-700, TUBE-700  2, 4    28.50, 6.25
O4    2026-04-12  PAID    PUMP-F                 1          24.00
O5    soon        open    BELL-1                12           4.50
5 record(s) listed
```

The dates are dates, `449.99` is money, and `O5` still says `soon`. Nothing in the column `CUSTOMER` shows yet, because that position is not
described: you do it in the next section.

**Try it.** Run `tfmd dump --catalog --key-file work/data/system.master work/data/shop` and find the record of the file `ORDERS`.

## 18.5 Settle what the import left for you

The import's review said what needs a person. Work through it in the order that follows.

**A reference.** The orders' `CUSTOMER` holds a customer id. Describe position 1 of `ORDERS` as a reference to `CUSTOMER`, with a
name for the way back (`ORDERS_PLACED`, seen from a customer). Then a query follows it with the dot, which replaces `TRANS` and a join:

```tfmd-run
tfmd catalog ref ORDERS CUSTOMER CUSTOMER --reverse ORDERS_PLACED --pos 1 --data-dir work/data --key-file work/data/system.master --db shop
tfmd query run 'LIST ORDERS CUSTOMER.NAME ORDER_DATE STATUS' --data-dir work/data --key-file work/data/system.master --db shop
```

```output
{"file":"ORDERS","field":"CUSTOMER","id":6,"pos":1}
ID    Name          Date        Status
----  ------------  ----------  ------
O1    Zürich Bikes  2026-04-01  OPEN
O2    Zürich Bikes  2026-04-09  PAID
O3    Blue Fox      2026-04-10  OPEN
O4    Acme Tools    2026-04-12  PAID
O5                  soon        open
5 record(s) listed
```

`O5` has no name, because there is no customer `C9999`. In the old system that was an empty cell, and nobody knew. Ask the catalog
for every value that does not fit, and look at the other direction of the reference:

```tfmd-run
tfmd query run 'LIST CUSTOMER NAME ORDERS_PLACED.ORDER_DATE' --data-dir work/data --key-file work/data/system.master --db shop
tfmd catalog check ORDERS --data-dir work/data --key-file work/data/system.master --db shop
```

```output exit=1
ID     Name          Date
-----  ------------  ----------------------
C1001  Zürich Bikes  2026-04-01, 2026-04-09
C1002  Acme Tools    2026-04-12
C1003  Blue Fox      2026-04-10
C1004  Rapid Wheels
4 record(s) listed
catalog check ORDERS: 5 record(s), 2 violation(s)
  CUSTOMER: 1 missing_ref
  ORDER_DATE: 1 invalid
  e.g. ORDERS O5: CUSTOMER refers to 'C9999', which is not in CUSTOMER
  e.g. ORDERS O5: ORDER_DATE holds 'soon', which is not a valid date
```

`catalog check` ends with exit status 1 when anything is wrong, so a script can test it. You can find the bad date by itself with
`IS INVALID`. Then turn **enforcement** on for a field that reports no violation. A field that does report one is refused, and the
message names the record:

```tfmd-run
tfmd query run 'LIST ORDERS ORDER_DATE WHERE ORDER_DATE IS INVALID' --data-dir work/data --key-file work/data/system.master --db shop
tfmd catalog checked ORDERS ORDER_DATE on --data-dir work/data --key-file work/data/system.master --db shop
tfmd catalog checked ORDERS STATUS on --data-dir work/data --key-file work/data/system.master --db shop
```

```output
ID    Date
----  ----
O5    soon
1 record(s) listed
tfmd catalog: ORDERS ORDER_DATE cannot be checked yet: 1 violation(s), e.g. ORDERS O5: ORDER_DATE holds 'soon', which is not a valid date
{"file":"ORDERS","field":"STATUS","checked":true}
```

`STATUS` is checked now: from here on a commit that breaks a rule of a checked field is refused. `ORDER_DATE` waits until `O5` is
corrected. tfmd did not correct it for you, and it never will.

**The calculated items.** `SHORT_NAME` has an old substring in it, and a query that names it says so:

```tfmd-run
tfmd query run 'LIST CUSTOMER NAME SHORT_NAME' --data-dir work/data --key-file work/data/system.master --db shop
```

```output exit=1
query.computed: computed field SHORT_NAME does not compile yet (B0191: the substring s[...] is removed: write left(s, n) or mid(s, start, n); `tfmd basic convert` rewrites it (in: @RECORD<1>[1,10])): fix it with the catalog's computed change
```

A formula that cannot work does not stop you changing anything else in the catalog; it only fails when it is used. Rewrite both
formulas so that they name the fields they read (`name`, not `@RECORD<1>`), which does not depend on where a field sits, and then
describe `TAX_ID` as **encrypted**:

```tfmd-run
tfmd catalog computed CUSTOMER NAME_UP --formula 'upcase(name)' --approve --data-dir work/data --key-file work/data/system.master --db shop
tfmd catalog computed CUSTOMER SHORT_NAME --formula 'left(name, 10)' --approve --data-dir work/data --key-file work/data/system.master --db shop
tfmd catalog field CUSTOMER TAX_ID --pos 6 --type text --encrypted --data-dir work/data --key-file work/data/system.master --db shop
tfmd query run 'LIST CUSTOMER NAME TAX_ID NAME_UP SHORT_NAME' --data-dir work/data --key-file work/data/system.master --db shop
```

```output
{"file":"CUSTOMER","field":"NAME_UP"}
{"file":"CUSTOMER","field":"SHORT_NAME"}
{"file":"CUSTOMER","field":"TAX_ID","id":8,"pos":6}
ID     Name          TAX_ID  Name in capitals  Short name
-----  ------------  ------  ----------------  ----------
C1001  Zürich Bikes  ***     ZÜRICH BIKES      Zürich Bik
C1002  Acme Tools    ***     ACME TOOLS        Acme Tools
C1003  Blue Fox      ***     BLUE FOX          Blue Fox
C1004  Rapid Wheels          RAPID WHEELS      Rapid Whee
4 record(s) listed
```

`--approve` says that a person has read the formula. The tax ids that were already in the file are sealed in the same change, and
everyone who has not been given the right to decrypt them sees `***`, an administrator included. In the stored record (the sealed text
is cut off, because it is different every time):

```tfmd-run
tfmd dump --key-file work/data/system.master work/data/shop --file CUSTOMER | sed 's/\\u0001e2:[^"]*/(sealed)/'
```

```output
{"id":"C1001","fields":[[["Zürich Bikes"]],[["CA"]],[["20260115"]],[["555-0101"],["555-0102"]],[["5000.00"]],[["(sealed)"]]]}
{"id":"C1002","fields":[[["Acme Tools"]],[["NY"]],[["20260220"]],[["555-0201"]],[["1500.00"]],[["(sealed)"]]]}
{"id":"C1003","fields":[[["Blue Fox"]],[["CA"]],[["20260302"]],[["555-0301"],["555-0302"],["555-0303"]],[["2500.50"]],[["(sealed)"]]]}
{"id":"C1004","fields":[[["Rapid Wheels"]],[["WA"]],[["20260318"]],[[""]],[["0.00"]],[[""]]]}
```

The date is stored as `20260115` and the money as `5000.00`: the **stored forms**. A program that reads them sees these forms, not day
numbers. Section 18.7 returns to that, because it decides what your old programs need.

**Try it.** Run `LIST CUSTOMER NAME PHONE`. Customer `C1004` has no phone number: what does the column show, and is that a mistake?

## 18.6 Convert the sentences

The old system ran sentences from the terminal: `LIST ORDERS ...`. Some of their words changed in tfmd (the condition word is `WHERE`,
and `BY.DSND key` is `BY key DESC`), three of their meanings changed, and the dot in a name is gone. Run an old sentence as it was
written. It lists the orders that are not paid, the newest first:

```tfmd-run
tfmd query run 'LIST ORDERS ORDER.DATE WITH STATUS <> "PAID" BY.DSND ORDER.DATE' --data-dir work/data --key-file work/data/system.master --db shop
```

```output exit=1
query.removed_keyword: WITH was retired: write WHERE The same sentence in the new words: LIST ORDERS ORDER.DATE WHERE STATUS <> "PAID" BY ORDER.DATE DESC
  LIST ORDERS ORDER.DATE WITH STATUS <> "PAID" BY.DSND ORDER.DATE
                         ^^^^
  suggestion: WHERE
  suggestion: LIST ORDERS ORDER.DATE WHERE STATUS <> "PAID" BY ORDER.DATE DESC
```

It stops at the first old word, and the message holds the whole sentence in the new words, ready to run. The dotted name is still
in it. Run that sentence:

```tfmd-run
tfmd query run 'LIST ORDERS ORDER.DATE WHERE STATUS <> "PAID" BY ORDER.DATE DESC' --data-dir work/data --key-file work/data/system.master --db shop
```

```output exit=1
query.unknown_word: ORDER is not a field or relationship of ORDERS
  LIST ORDERS ORDER.DATE WHERE STATUS <> "PAID" BY ORDER.DATE DESC
              ^^^^^
  suggestion: ORDER_DATE
```

It stops again, and it says what to write: a name holds no dot, so write the name with `_`. A column that belongs to a group is written
with the name of the group in front, as chapter 4 showed: the quantity of a line is `LINES.LINE_QTY`. The converter does both the
words and the group names. It needs the database to know which names are columns of a group, so give it `--db`. Take a sentence with
`EVERY`, because in an old system `EVERY LINE.QTY > 1` was also true for an order that had no quantity at all:

```tfmd-run
tfmd query convert 'LIST ORDERS ORDER_DATE WITH STATUS <> "PAID" AND EVERY LINE_QTY > 1 BY.DSND ORDER_DATE' --data-dir work/data --key-file work/data/system.master --db shop
tfmd query run 'LIST ORDERS ORDER_DATE WHERE STATUS <> "PAID" AND EVERY LINES.LINE_QTY > 1 BY ORDER_DATE DESC' --data-dir work/data --key-file work/data/system.master --db shop
```

```output
LIST ORDERS ORDER_DATE WHERE STATUS <> "PAID" AND EVERY LINES.LINE_QTY > 1 BY ORDER_DATE DESC
note: at character 24: `WITH` is now `WHERE`
note: at character 69: `BY.DSND` is now `BY`
note: at character 87: added `DESC`
note: at character 56: added `LINES.`
ID    Date
----  ----------
O5    soon
O3    2026-04-10
2 record(s) listed
```

`tfmd query convert` writes the sentence in the new words, which gives the same records, and prints a note for each change. It does
not rename a dotted name: that, you do yourself (the query told you the new name). It does not change what a plain `<>` or `EVERY`
means either, and the meaning is the new one: `EVERY LINES.LINE_QTY > 1` needs at least one value, so an order with no lines is not in
the answer; add `OR LINES.LINE_QTY IS EMPTY` to include it. `STATUS <> "PAID"` means that no value of `STATUS` is `PAID`; write
`ANY STATUS <> "PAID"` for "some value is not `PAID`". Mixing `AND` and `OR` without parentheses, which an old system grouped from left
to right, is refused outright, and you choose the grouping:

```tfmd-run
tfmd query run 'LIST ORDERS ORDER_DATE WHERE STATUS = "OPEN" OR LINES.LINE_QTY > 2 AND CUSTOMER = "C1001"' --data-dir work/data --key-file work/data/system.master --db shop
```

```output exit=1
query.mixed_and_or: AND and OR are mixed without parentheses: tfmd will not choose an order for you
  LIST ORDERS ORDER_DATE WHERE STATUS = "OPEN" OR LINES.LINE_QTY > 2 AND CUSTOMER = "C1001"
                                                                     ^^^
  suggestion: (a AND b) OR c
  suggestion: a AND (b OR c)
```

**Try it.** Write the three-condition sentence with the parentheses you would have wanted, and run it.

## 18.7 Convert a program: `ORDER.TOTAL`

This is the first old program. It reads an order and its customer, prints the date, and adds up the lines.

```text
* ORDER.TOTAL - print one order and its total
* Chapter 18: an old program, as it was written for an SD / QM / Pick system.
EQUATE LINE.WIDTH TO 12
OPEN 'ORDERS' TO ORDERS.F ELSE STOP 'NO ORDERS FILE'
OPEN 'CUSTOMER' TO CUST.F ELSE STOP 'NO CUSTOMER FILE'
INPUT ORDER.ID
READ ORDER FROM ORDERS.F, ORDER.ID ELSE
   CRT 'NO SUCH ORDER ':ORDER.ID
   STOP
END
READ CUST FROM CUST.F, ORDER<1> ELSE CUST = 'UNKNOWN CUSTOMER'
CRT 'ORDER ':ORDER.ID:' OF ':CUST<1>
CRT 'DATE   ':OCONV(ORDER<2>, 'D4/')
TOTAL = 0
FOR I = 1 TO DCOUNT(ORDER<4>, @VM)
   GOSUB LINE.AMOUNT
   TOTAL = TOTAL + AMOUNT
NEXT I
CRT 'TOTAL  ':OCONV(TOTAL, 'MD2')
STOP
LINE.AMOUNT:
   AMOUNT = ORDER<5,I> * ORDER<6,I>
   CRT '  ':ORDER<4,I> 'L#12':ORDER<5,I> 'R#4':OCONV(AMOUNT, 'MD2') 'R#10'
   RETURN
END
```

`tfmd basic convert` rewrites the old forms to the current language. Work on a copy. Without `--write` it shows the edits and writes nothing; the
last lines are its count by kind, and the lines it leaves for a person (`not rewritten`) are kept apart here with `grep`:

```tfmd-run
cp -r examples_mv/BP work/bp
tfmd basic convert work/bp | tail -15
tfmd basic convert work/bp | grep 'not rewritten'
```

```output
  CRT / DISPLAY            rewritten    11   left     0
  EQUATE                   rewritten     1   left     0
  GOSUB                    rewritten     1   left     0
  OCONV / ICONV            rewritten     6   left     2
  PRECISION                rewritten     0   left     1
  bare end                 rewritten     2   left     1
  collection / list form   rewritten     2   left     0
  comment form             rewritten     6   left     0
  dotted name              rewritten    12   left     0
  file statement           rewritten     6   left     0
  format after a value     rewritten     6   left     0
  local routine            rewritten     1   left     0
  lock / transaction       rewritten     0   left     2
  matrix (DIM / MAT)       rewritten     0   left     2
  name spelling            rewritten     3   left     0
work/bp/credit.check.bas:6:4: not rewritten [B0260] lock / transaction: the LOCKED clause names a lock held by someone else, which `transaction` does not wait on: it needs a person
work/bp/credit.check.bas:12:4: not rewritten [B0240] bare end: the statement it closes is left for a person: its closer stays with it
work/bp/credit.check.bas:18:4: not rewritten [B0260] lock / transaction: a lock held over other work needs a person: put the work that must not be interrupted inside `transaction` ... `end transaction`
work/bp/open.orders.bas:3:1: not rewritten [precision] PRECISION: PRECISION sets only how many places a computed number SHOWS; arithmetic keeps the full decimal and no longer rounds each step: write round(x, n) where the program relied on the rounding
work/bp/open.orders.bas:4:1: not rewritten [B0202] COMMON: COMMON needs a person: which program owns each variable, and for how long it lives, decides the module
work/bp/open.orders.bas:6:1: not rewritten [B0201] matrix (DIM / MAT): DIM needs a person: the shape of the data decides the list, collection or record value that replaces it
work/bp/open.orders.bas:12:4: not rewritten [B0201] matrix (DIM / MAT): MATREAD needs a person: the shape of the data decides the list, collection or record value that replaces it
work/bp/order.total.bas:19:17: not rewritten [B0198] OCONV / ICONV: the money code MD2 needs to know the form of the value: a stored number (a decimal) is written format(x, decimals = 2) with no division, a scaled integer the program made (cents) is written format(x / 100, decimals = 2); the converter cannot tell which this value is, so write it by hand
work/bp/order.total.bas:23:116: not rewritten [B0198] OCONV / ICONV: the money code MD2 needs to know the form of the value: a stored number (a decimal) is written format(x, decimals = 2) with no division, a scaled integer the program made (cents) is written format(x / 100, decimals = 2); the converter cannot tell which this value is, so write it by hand
```

The first line of the full output counts 61 edits and 9 items left for a person (the tail above starts below it). `order.total.bas` took the dotted names, `CRT`, `EQUATE`, the two `OPEN`s (dropped: a file is named where it is used), the `READ ... ELSE` lines (now `has` and `read`), `DCOUNT` (now `count`), the `GOSUB` block (now a `subroutine` that is called, with a `shared` line for the variables it uses), the
`@VM` and the masks. The comments changed too: a line that starts with `*` is the older form, which tfmd still reads, and the converter writes `//`. It left two `OCONV(..., 'MD2')` for a person, and the note says why: the converter cannot know whether the value
is a stored decimal (`format(x, decimals = 2)`, no division) or a scaled integer that the program made (`x / 100`). That depends on your
data, so it asks. Write the edits, and let `tfmd basic fmt` set the layout and the lower case:

```tfmd-run
tfmd basic convert --write work/bp | tail -1
tfmd basic fmt --write work/bp/order.total.bas work/bp/open.orders.bas work/bp/credit.check.bas
cat work/bp/order.total.bas
```

```output
  name spelling            rewritten     3   left     0
// ORDER.TOTAL - print one order and its total
// Chapter 18: an old program, as it was written for an SD / QM / Pick system.
const line_width = 12
input order_id
if not has(orders, order_id) then
   print 'NO SUCH ORDER ' : order_id
   stop
end if
order = read(orders, order_id)
if has(customer, order<1>) then cust = read(customer, order<1>) else cust = 'UNKNOWN CUSTOMER'
print 'ORDER ' : order_id : ' OF ' : cust<1>
print 'DATE   ' : format(iso_date(order<2>), 'date.short')
total = 0
for i = 1 to count(order<4>, vm)
   call line_amount
   total = total + amount
next i
print 'TOTAL  ' : oconv(total, 'MD2')
stop
subroutine line_amount
   shared amount, i, order
   amount = order<5, i> * order<6, i>
   print '  ' : format(order<4, i>, width = 12, align = 'left') : format(order<5, i>, width = 4, align = 'right') : format(oconv(amount, 'MD2'), width = 10, align = 'right')
   return
end subroutine
end
```

Two lines are still waiting for you. Run the program against the imported data, for order `O1`. `INPUT` takes its line from `--input`.
A program with an error is not run. There are two kinds of error: the two lines the converter listed, and every place that reads a
field of an order by its position. `tfmd basic run --db` knows the shop's catalog, and in a described file a field is read by its
name (chapter 4, section 4.6), so `order<2>` is refused and the message names the field to write, `order.ORDER_DATE`. The converter
does not turn a position into a name. The command below shows only the lines that start an error:

```tfmd-run
tfmd basic run work/bp/order.total.bas --db shop --data-dir work/data --key-file work/data/system.master --input O1 2>&1 | grep '^error'
```

```output
error[B0222]: order<1> reads CUSTOMER by position, and ORDERS is described: write order.CUSTOMER
error[B0222]: order<1> reads CUSTOMER by position, and ORDERS is described: write order.CUSTOMER
error[B0222]: order<2> reads ORDER_DATE by position, and ORDERS is described: write order.ORDER_DATE
error[B0222]: order<4> reads LINE_SKU by position, and ORDERS is described: write order.LINE_SKU
error[B0198]: OCONV() is removed: write format(value, 'date.short') and the other named formats, or upcase / downcase / field; `tfmd basic convert` rewrites the common codes
error[B0222]: order<5> reads LINE_QTY by position, and ORDERS is described: write order.LINE_QTY
error[B0222]: order<6> reads LINE_PRICE by position, and ORDERS is described: write order.LINE_PRICE
error[B0222]: order<4> reads LINE_SKU by position, and ORDERS is described: write order.LINE_SKU
error[B0222]: order<5> reads LINE_QTY by position, and ORDERS is described: write order.LINE_QTY
error[B0198]: OCONV() is removed: write format(value, 'date.short') and the other named formats, or upcase / downcase / field; `tfmd basic convert` rewrites the common codes
```

The `B0222` lines are the positions: each one says which field the position holds and what to write. The `B0198` lines are the two
money codes the converter left. Each message also shows the line of the program and a `help:` line, which the command leaves out.

This is the most important thing in the chapter. **The data's meaning changed at the import, and only you know which form each line
sees.** The converter does not guess for money, and it says so. For a date it did rewrite `OCONV(ORDER<2>, 'D4/')` to
`format(iso_date(order<2>), 'date.short')`, which is right for a day number, and `order<2>` is no longer a day number: it is a date,
stored as `20260401`. tfmd refuses day-number arithmetic on a date at once, with a message that names the functions to use. So you
have to write for the stored forms, and there is no switch that keeps the old ones: a date is a date, money is a decimal. Only where
the program itself makes a scaled integer is `x / 100` right. This is shorter, and it is the answer that lasts.

Here is the program written for the stored forms. Compared with the converter's result, it has no `iso_date` and no `oconv`, it
reads every field by its name (`order.order_date` goes straight to `format`), and the lines of the order are the rows of the group
`LINES`:

```tfmd-basic file=ch18_order_total.bas
// Chapter 18, section 18.7: ORDER.TOTAL, converted
input order_id
if not has(ORDERS, order_id) then
   print 'no such order ':order_id
   stop
end if
order = read(ORDERS, order_id)
if has(CUSTOMER, order.customer) then
   cust = read(CUSTOMER, order.customer)
   cust_name = cust.name
else
   cust_name = 'unknown customer'
end if
print 'order ':order_id:' of ':cust_name
print 'date   ':format(order.order_date, 'date.short')
total = 0
for i = 1 to order.lines..count
   call line_amount
   total = total + amount
next i
print 'total  ':format(total, decimals = 2)
stop

subroutine line_amount
   shared amount, i, order
   amount = order.lines[i].line_qty * order.lines[i].line_price
   print '  ':format(order.lines[i].line_sku, width = 12, align = 'left'):format(order.lines[i].line_qty, width = 4, align = 'right'):format(amount, decimals = 2, width = 10)
end subroutine

end
```

```tfmd-run
tfmd basic run programs/ch18_order_total.bas --db shop --data-dir work/data --key-file work/data/system.master --input O1
tfmd basic run programs/ch18_order_total.bas --db shop --data-dir work/data --key-file work/data/system.master --input O5
tfmd basic run programs/ch18_order_total.bas --db shop --data-dir work/data --key-file work/data/system.master --input O9
```

```output
?order O1 of Zürich Bikes
date   04/01/2026
  BIKE-R56       1    449.99
  HELMET-L       2     70.00
total  519.99
?order O5 of unknown customer
date   <invalid: soon>
  BELL-1        12     54.00
total  54.00
invalid values: 1 read, 0 made, 0 written
?no such order O9
```

The total is exact (`449.99 + 70.00`). Order `O5` shows the other change: the bad date is not hidden and does not stop the program. It is an **Invalid
value**, it prints as `<invalid: soon>`, and the run ends with a count of the invalid values it met. Bad data gives Invalid; bad code stops.

**Try it.** Change `'date.short'` to `'date.iso'` and run order `O2`.

## 18.8 Convert a program: `OPEN.ORDERS`

The second program lists the open orders. It uses four things that tfmd does not have: `PRECISION`, `COMMON`, a dimensioned array
(`DIM` and `MATREAD`) and a built `EXECUTE` of a `SELECT` sentence.

```text
* OPEN.ORDERS - list the open orders, oldest first, and say how many are old
* Chapter 18: an old program, as it was written for an SD / QM / Pick system.
PRECISION 2
COMMON /SHOP/ OLD.COUNT
OLD.COUNT = 0
DIM ROW(6)
OPEN 'ORDERS' TO ORDERS.F ELSE STOP 'NO ORDERS FILE'
EXECUTE 'SELECT ORDERS WHERE STATUS = "OPEN" BY ORDER.DATE'
CUTOFF = ICONV('04/05/2026', 'D4/')
LOOP
   READNEXT ID ELSE EXIT
   MATREAD ROW FROM ORDERS.F, ID ELSE CONTINUE
   IF ROW(2) < CUTOFF THEN OLD.COUNT = OLD.COUNT + 1
   LINES = DCOUNT(ROW(4), @VM)
   CRT ID 'L#6':OCONV(ROW(2), 'D2/') 'R#10':LINES 'R#4':' line(s)'
REPEAT
CRT OLD.COUNT:' open order(s) before ':OCONV(CUTOFF, 'D4/')
CRT 'Report run ':OCONV(@DATE, 'D4/'):' by ':@LOGNAME
END
```

The converter left four lines for a person, shown in the section before. After the rewrite, `tfmd basic check` still refuses the file, and
says why for each one:

```tfmd-run
tfmd basic check work/bp/open.orders.bas | grep '^error'
```

```output
error[B0130]: COMMON has no lifetime: end it with SESSION (the console or API session) or RUN (one run)
error[B0202]: COMMON /SHOP/ is removed: share state through module-level variables of a module (USE) or session values
error[B0201]: DIM is removed: a matrix is a list, a collection or a record value
error[B0201]: MATREAD is removed: READ the record into a variable (a record value once fields have names)
```

Decide each one as a person. In this program:

- `COMMON /SHOP/ OLD.COUNT` shares a count that nothing else reads. It becomes an ordinary variable, `old_count`.
- `DIM ROW(6)` and `MATREAD` read a record into a numbered array. A plain `read` puts the record in one variable, and `row.order_date`
  is the field.
- `PRECISION 2` set how many places a result showed. Arithmetic is exact now, so there is nothing to keep: where you want two places,
  you write `format(x, decimals = 2)` or `round(x, 2)`. Nothing here needed it.
- `OCONV(@DATE, 'D4/')` was rewritten by the converter to `format(today(), 'date.short')`, which is right: `today()` is already a
  date. It prints the day the program runs, so the program below leaves the line out and its output stays the same from one day to
  the next.

The built `EXECUTE 'SELECT ...'` is the last change, and the only one where tfmd's answer is not there yet:

```tfmd-basic file=ch18_execute.bas
// Chapter 18, section 18.8: EXECUTE of a sentence does not run in BASIC yet
execute 'SELECT ORDERS WHERE STATUS = "OPEN" BY ORDER_DATE'
end
```

```tfmd-run
tfmd basic run programs/ch18_execute.bas --db shop --data-dir work/data --key-file work/data/system.master
```

```output exit=1
sys.feature.not_yet_available: EXECUTE (the query engine and command processor) is not yet available at line 2 of ch18_execute
  called from ch18_execute line 2
```

It stops with a message that names the statement and the line, and it does not pretend to work. Until it is built, a program selects a whole file with `select` and tests
each record with `if`, as the program below does. (The old program also sorted by date; this one lists in id order.) Note that
`execute` of a sentence **built from text** was never safe: a customer name with a quote in it would change the sentence. tfmd
refuses it in code that the API can reach (B0141), and a query takes a value as a **parameter** (`:name`; chapter 5).

```tfmd-basic file=ch18_open_orders.bas
// Chapter 18, section 18.8: OPEN.ORDERS, converted
select ORDERS
cutoff = parse('04/05/2026', 'date')
old_count = 0
loop
   readnext id else exit
   if not has(ORDERS, id) then
      continue
   end if
   row = read(ORDERS, id)
   if row.status = 'OPEN' then
      if row.order_date < cutoff then old_count = old_count + 1
      lines = row.lines..count
      print format(id, width = 6, align = 'left'):format(row.order_date, 'date.short'):format(lines, width = 4, align = 'right'):' line(s)'
   end if
repeat
print old_count:' open order(s) before ':format(cutoff, 'date.short')
end
```

```tfmd-run
tfmd basic run programs/ch18_open_orders.bas --db shop --data-dir work/data --key-file work/data/system.master
```

```output
O1    04/01/2026   2 line(s)
O3    04/10/2026   2 line(s)
1 open order(s) before 04/05/2026
```

Two more changes are in it. The cutoff is made with `parse('04/05/2026', 'date')`, a date, and not with `ICONV` into a day number, so
`row.order_date < cutoff` compares a date with a date. And `parse` reads `04/05/2026` as the language of the session writes it (month first):
write the cutoff as `2026-04-05` when the program is used by people who write the day first.

**Try it.** Change the cutoff to `2026-04-11` and run again. Which orders are old now?

## 18.9 Convert a program: `CREDIT.CHECK`

The third program is a subroutine. It takes an amount from a customer's credit if the customer has enough, and it **locks** the record
while it works, so that two people cannot take the same credit at once.

```text
SUBROUTINE CREDIT.CHECK(CUST.ID, AMOUNT, OK)
* CREDIT.CHECK - OK is 1 when AMOUNT (in cents) is within the customer's credit limit
* Chapter 18: an old subroutine, as it was written for an SD / QM / Pick system.
   OK = 0
   OPEN 'CUSTOMER' TO CUST.F ELSE RETURN
   READU CUST FROM CUST.F, CUST.ID LOCKED
      CRT 'CUSTOMER ':CUST.ID:' IS BEING CHANGED'
      RETURN
   END ELSE
      CRT 'NO SUCH CUSTOMER ':CUST.ID
      RETURN
   END
   LIMIT = CUST<5>
   IF AMOUNT <= LIMIT THEN OK = 1
   IF AMOUNT > LIMIT AND LIMIT > 0 OR CUST<2> = 'WA' THEN
      CRT 'CHECK WHERE THE OFFICE: ':CUST<1>
   END
   RELEASE CUST.F, CUST.ID
   RETURN
END
```

The converter's edits to this file are the names, the `OPEN` (dropped), `CRT`, the comments and `byref`. It lists the lock for a person, together with the bare `END` that closes the `READU ... LOCKED` statement (it leaves that closer with the statement for you to settle), and it says nothing about a
second thing that a person must read, which the checker does say. That thing is the line with `AND` and `OR` without parentheses. An old system grouped it from left to right, as
`(AMOUNT > LIMIT AND LIMIT > 0) OR CUST<2> = 'WA'`. That is probably what was meant here, and tfmd makes you say it:

```tfmd-run
tfmd basic check work/bp/credit.check.bas | grep '^error'
tfmd basic lint work/bp/credit.check.bas | grep '^lint'
```

```output
error[B0260]: READU is removed: a lock is a `transaction` ... `end transaction` block now (the work inside it is one unit and a change by someone else raises `record.conflict`); `tfmd basic convert` rewrites the READU ... WRITE pair
error[B0240]: a bare `end` does not say what it closes: write `end if`
error[B0120]: AND and OR mixed without parentheses: SD gives them equal precedence and groups left to right, so this means (amount > limit and limit > 0) or cust<2> = 'WA'
error[B0260]: RELEASE is removed: a lock is a `transaction` ... `end transaction` block now (the work inside it is one unit and a change by someone else raises `record.conflict`); `tfmd basic convert` rewrites the READU ... WRITE pair
lint[B2001]: AND and OR mixed without parentheses: SD gives them equal precedence and groups left to right, so this means (amount > limit and limit > 0) or cust<2> = 'WA'
```

The other is the lock, which the converter lists for a person (the two `B0260` lines of section 18.7; the `B0240` line is the bare `end` of its `LOCKED` branch) and the checker refuses, because
only a person can tell what the lock protected. The old program takes a lock with `READU` and gives it back with `RELEASE`, and it
has a branch for a record that is `LOCKED` by someone else. A lock that a program holds can be left behind by an error, and nothing
in the file shows the lock was needed. Here it guards a read followed by a write, and tfmd's form for that is a **transaction**:
the reads and writes between `transaction` and `end transaction` are written together or not at all, and the end commits. There is
no `LOCKED` branch: a write in a transaction that meets a record someone else holds waits a few seconds for it, and then raises
an error that the program can catch. The money is a decimal now, so the amounts are no longer cents:

```tfmd-basic file=ch18_credit_check.bas
// Chapter 18, section 18.9: CREDIT.CHECK, converted
subroutine ch18_credit_check(cust_id, amount, byref ok)
   ok = 0
   transaction
      if has(CUSTOMER, cust_id) then
         cust = read(CUSTOMER, cust_id)
         limit = cust.credit_limit
         if amount <= limit then
            cust.credit_limit = limit - amount
            write cust
            ok = 1
         end if
         if (amount > limit and limit > 0) or cust.state = 'WA' then
            print 'check with the office: ':cust.name
         end if
      else
         print 'no such customer ':cust_id
      end if
   end transaction
   return
end
```

(The old program only checked. This one also takes the amount, so that the lock mattered. A program is called by its file name, so the
subroutine is named like its file, `ch18_credit_check`.) A caller follows. `--project .` is where `call` looks for the subroutine, in
the folder `programs`:

```tfmd-basic file=ch18_credit_demo.bas
// Chapter 18, section 18.9: a caller of CREDIT.CHECK
call ch18_credit_check('C1001', 1200.50, ok)
print 'C1001, 1200.50: ':ok
call ch18_credit_check('C1001', 4000, ok)
print 'C1001, 4000: ':ok
call ch18_credit_check('C1004', 10, ok)
print 'C1004, 10: ':ok
call ch18_credit_check('C9000', 5, ok)
print 'C9000, 5: ':ok
if not has(CUSTOMER, 'C1001') then
   stop 'no C1001'
end if
cust = read(CUSTOMER, 'C1001')
print 'credit left for C1001: ':format(cust.credit_limit, decimals = 2)
end
```

The checks come after the tests of section 18.10, because this run changes the data. Nothing is run yet.

**Try it.** Say which of the four calls takes credit, and which prints a message. Check your answer in section 18.11.

## 18.10 Test the converted program

A test is a program whose first line is `test 'name'`. It runs against a database in memory that is filled from a file next to it
(`NAME.json`), with a frozen clock, so it never touches the shop's data and always gives the same answer. This test calls the
subroutine twice and checks the credit that is left. The files are in `examples_bp_tests/tests`:

```text
test 'credit check reserves credit'
// Chapter 18, section 18.10: a test of CREDIT.CHECK
call ch18_credit_check('C1', 100, ok)
assert ok = 1, 'an amount within the limit is accepted'
call ch18_credit_check('C1', 950, ok)
assert ok = 0, 'an amount over what is left is refused'
if not has(customer, 'C1') then
   stop 'no C1'
end if
cust = read(customer, 'C1')
assert cust<5> = 900, 'only the accepted amount was taken'
end
```

```json
{"clock":"2026-11-24T10:00:00","seed":1,
 "files":{"customer":{"fields":[{"name":"name","type":"text"},{"name":"state","type":"text"},{"name":"since","type":"date"},{"name":"phone","type":"text"},{"name":"credit_limit","type":"number(2)"}]}},
 "fixtures":[{"file":"customer","id":"C1","fields":["Test Shop","CA","2026-01-01","555-0000","1000.00"]}]}
```

```tfmd-run
tfmd basic test --project examples_bp examples_bp_tests/tests/ch18_credit_test.bas
```

```output
PASSED  credit check reserves credit  (examples_bp_tests/tests/ch18_credit_test.bas)
1 passed, 0 failed, 0 errors
```

Chapter 21 teaches tests.

**Try it.** Change `900` in the last `assert` to `901` and run the test again. What does the report say?

## 18.11 Run it on the real data, and check what you have

Now run the caller. It changes the credit of `C1001` in the database.

```tfmd-run
tfmd basic run programs/ch18_credit_demo.bas --project . --db shop --data-dir work/data --key-file work/data/system.master
tfmd query run 'LIST CUSTOMER NAME CREDIT_LIMIT' --data-dir work/data --key-file work/data/system.master --db shop
```

```output
C1001, 1200.50: 1
check with the office: Zürich Bikes
C1001, 4000: 0
check with the office: Rapid Wheels
C1004, 10: 0
no such customer C9000
C9000, 5: 0
credit left for C1001: 3799.50
ID     Name          Credit limit
-----  ------------  ------------
C1001  Zürich Bikes       3799.50
C1002  Acme Tools         1500.00
C1003  Blue Fox           2500.50
C1004  Rapid Wheels          0.00
4 record(s) listed
```

The first call took `1200.50` from `5000.00`. The second asked for `4000`, which is more than the `3799.50` that was left: refused, with
the message for an amount over the limit. The third, for `C1004`, is refused too, and the message names the customer, because that
customer is in state `WA`. The fourth names a customer who is not there.

Last, a check that the old system did not have. The audit trail of the database is a chain, each entry holding the hash
of the one before it, and `tfmd audit verify` checks that nothing was changed or removed. The hash is cut from the line here:

```tfmd-run
tfmd audit verify --db shop --data-dir work/data --key-file work/data/system.master | cut -d';' -f1
```

```output
shop: audit chain of 81 entries verifies
shop: 24 transaction archive frame(s) authenticate, and the anchors between the journals match
```

**Try it.** Run `tfmd audit verify` again after one more import or change, and watch the number of entries grow.

## What the conversion never does

> **Coming from MV: what the tools will not do for you, and why.**
>
> - **They never change the old file.** The import opens an SD file read-only, and the converter works on a copy unless you say
>   `--write`.
> - **They never guess.** A value that does not convert (`soon`) is kept as it was and counted. A formula they cannot be sure of is kept
>   with its error. A line whose meaning depends on your data (`COMMON`, `DIM`) is listed for a person.
> - **They never enforce.** Every imported field is unchecked until you turn checking on, field by field, for the fields that are
>   clean.
> - **They never make a reference or encrypt a field.** The import suggests, and you describe (section 18.4).
> - **They keep the old meaning of a line, not the old meaning of your data.** The data changed form at the import, so read each
>   converted line that touches a date or an amount (section 18.7).
> - **They do not remove a lock, they replace it.** A `READU` that guarded a write becomes a `transaction`. Read it (section 18.9).

## Summary

- You can look before you import: `tfmd dump --sd` shows the records, and `tfmd conv --dict ... --dry-run` shows the whole report and
  writes nothing.
- `tfmd conv --dict` describes the file in the catalog from the old dictionary and converts day numbers and scaled money to dates and
  decimals. It never rejects data, never enforces, and never changes the SD file.
- Describe what the import cannot make: a reference (`tfmd catalog ref`) and an encrypted field (`--encrypted`) are best made by you,
  before the import describes the position as plain text.
- `tfmd query convert` writes an old sentence in the new words (`WITH`, `BY.DSND`, the names of group columns) and gives the same
  records; a dotted name and mixed `AND` / `OR` are for you.
- `tfmd basic convert` rewrites the old forms and lists what only a person can decide. Then read the program once more for dates and
  money, locks and `EXECUTE`.
- A test with a frozen clock and an in-memory database (`tfmd basic test`) shows that the converted program behaves.

## Exercises

1. A dictionary item `BALANCE` is a `D` item at position 7 with the conversion `MD2`, and a record holds `150050` there. What type does
   the import give the field, and what is stored?
2. Order `O5` has the date `soon`. Name two ways to deal with it, and say which one leaves the data as it is.
3. Convert the sentence `LIST ORDERS WITH EVERY LINE_QTY > 1 BY.DSND ORDER_DATE` with `--db shop`. What does it become, and is an
   order with no quantity in the answer?
4. The converter left `OCONV(TOTAL, 'MD2')` for a person. Why does it not choose, and what do you write when `total` is a stored
   amount such as `519.99`?

Answers: [appendix A](appendix-a-answers.md).

*Next: [chapter 19, running it](19-running-it.md).* See also [appendix B](appendix-b-new-to-mv.md), which names the technologies that
tfmd uses and an older multivalue system did not have.
