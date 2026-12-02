Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Chapter 1. Why WebMV

**Goal.** By the end of this chapter you know what kind of database WebMV is, how it holds a customer with three phone numbers in one
record, what you do and do not have to decide before you store data, and what the rest of the book builds.

**What you need.** Nothing yet. This chapter has no commands to type; chapter 2 installs the program.

## 1.1 Data the way people think of it

Think of how a shop owner talks about a customer. "Zürich Bikes. They are in California. Customer since January. You can reach them on
three numbers: the shop, the owner's mobile, and the workshop." That is **one thing with a list inside it**.

An ordinary database table has rows and a fixed number of columns, and a thing with a list inside it does not fit. To store the
three phone numbers you make a second table, give each number a row, and join the two back together every time you ask a question.
The structure of the storage has been pushed into your question.

WebMV is a **multivalue database**. It lets one place hold a list, so the stored data looks like the thing you described. Here, in
words, is the whole model:

- A **file** holds **records**. The shop has a file of customers, a file of bikes, a file of orders.
- A record has an **id**, the name by which you ask for it: a customer code such as `C1001`, an order number.
- A record is a list of **fields**: the name, the state, the date the customer started.
- Each field may hold several **values**: the three phone numbers.
- Each value may hold several **subvalues**: if you need a list inside a list.

That is all. Three levels, always: fields, values, subvalues. Inside a program the record for Zürich Bikes looks like this (the
three levels are three nested lists; the record has a name, a state and a start date, each with one value):

```json
{"id":"C1001","fields":[[["Zürich Bikes"]],[["CA"]],[["2026-01-15"]]]}
```

You will rarely write that by hand. It is shown once so that nothing is hidden: the studio, the query language and BASIC all show
the same record in a form that is easier to read.

**Try it.** Take something you keep in a spreadsheet, such as a list of customers. Find a column where you had to write several
things in one cell, or add a second row for the same customer. In WebMV that is one record with a field that has several values.

## 1.2 No schema first

In most databases you describe the data before you can store any of it: tables, columns, types. Change your mind later and you
change the structure of what is already there.

In WebMV you can **write a record first and describe it afterwards**. A record is a list; that is enough to store it. A field you
have not described is called by its position: `F1`, `F2`, `F3`.

When you want the benefits of a description (readable queries, reports, checks), you describe the fields in the **catalog**. The
catalog is one list for the whole database: for each file, the name, meaning and type of each field, and which fields point at a
record in another file. A `CUSTOMER` field of the orders file that holds a customer code is declared once to be a **reference** to
the customers file, and from then on a query can follow it: "list the orders with the name of their customer". There are no joins to
write.

Description and enforcement are separate. The catalog **describes**, and it **enforces only when you ask**: you switch checking on
for a field when the data in it is clean. This is how a shop with old, untidy data can start using WebMV on the first day. (Chapter 3
stores records. Chapter 4 describes them.)

## 1.3 A few decisions already made for you

WebMV is built for a business that cannot afford a database expert, so it takes some decisions away from you and makes them safe.

- **One program.** `wmv` is one program with many subcommands: it serves the database, checks your BASIC programs, imports old
  data and runs queries. There is no collection of tools to match up.
- **Text is UTF-8.** `Zürich` has six characters, and a customer's name in any script is stored as it was typed.
- **Dates and money are written the way people write them.** `2026-11-24` and `12.50`. Money is an exact decimal: adding amounts
  never gives `0.30000000000000004`.
- **Readable BASIC for your own programs.** The language is small, and it refuses what is probably a mistake with a message that says
  what to write instead (chapter 6).
- **One plain query language.** A sentence in English-like words, such as `LIST ORDERS CUSTOMER.NAME AMOUNT WHERE STATUS = "OPEN"`
  (chapter 5).
- **Security is on from the start.** The database file is encrypted, every change is written to an audit trail that shows if it was
  altered, and a person can do only what they were given the right to do (chapter 16). You open things up deliberately, not the other
  way round.
- **A change is loud.** When WebMV would behave differently from an older multivalue system, it stops with an error that explains
  itself, rather than quietly giving a different answer.
- **One owner per database.** Either the server `wmv serve` has a database and everything goes through it, or you work with the
  command-line tools with the server stopped. The program refuses the mixture, so a slip cannot damage your data.

## 1.4 One install, and a helper that knows the system

Chapter 2 installs WebMV as a service behind a web server, and gives you a web page, **the studio**, in which you sign in, see your
databases, look at files and edit records. A studio page does nothing a person could not do through the HTTP API: the page adds no
access, and the server is the wall.

WebMV also has an **AI helper**, an expert on the system built into the server. You can ask the data a question in plain words and
get a query to run; ask for an explanation of an error; or ask for a draft of a BASIC program, which WebMV checks with its own
checker before showing it to you. The helper is **off until an administrator turns it on**, it never changes data, and it never
runs what the model wrote without you seeing it. Chapter 14 says what is sent where. You can learn the whole book without it, and the
rest of the book never needs it.

## 1.5 What the book builds

The book builds one application, for a small bicycle shop. By the last chapter the shop has:

1. its **customers, bikes and parts, orders with their lines, and repairs** in files, described in the catalog;
2. **questions** it can ask: which orders are open, which customers have not bought this year, what did we sell last month;
3. **BASIC programs** for the rules that belong to the shop;
4. **forms** to take an order and look up a customer, published as an **application** to the people at the counter;
5. **reports**, such as an invoice with its lines;
6. **security** that gives the counter staff what they need and nothing more;
7. a way to **deploy** and **roll back** its programs, and to **back up** and **upgrade** the whole thing.

Some parts of that are not built yet (a table control that scrolls over thousands of records, code that runs on events, the report
writer). The book says so where it comes to them, and teaches the parts that are built first. WebMV has no terminal screen on purpose: it is
at home on the web, so a person's answer to a program is a form and a program's input is its parameters.

## Coming from MV

> **Coming from MV: what changed in the idea, and why.** If you know SD, QM or Pick, the model above is what you already know. These
> are the differences you will notice first.
>
> - **The data model is the same**: file, record, field, value, subvalue, ids. What is new is on every side of it.
> - **The dictionary is a catalog.** One catalog for the whole database, not one dictionary per file, so a field of any file can be
>   queried by name and a reference declared once is followed with the dot. It describes and enforces only when asked.
> - **Dates and money are not day numbers and scaled integers.** They are stored `2026-11-24` and `12.50`. A program written for
>   the old forms is rewritten once by `wmv basic convert`.
> - **A mistake is loud.** `AND` and `OR` mixed without parentheses, a word that is not a field, a wildcard in an `=` test: each is an
>   error or a warning that says what to write, where a silent difference would be dangerous. This is by design.
> - **Text is UTF-8.** `len` counts characters.
> - **Everything goes through one API**, over HTTP and JSON, with the studio as one client of it.
> - **Chapter 18 is for you.** It says how to bring an SD file and its programs in, and what each old form became.

## Summary

- WebMV is a multivalue database: a record is a list of fields, each field may hold values, each value may hold subvalues.
- You can store records before you describe them, and describe them later in the catalog; the catalog enforces only what you switch on.
- One program, UTF-8 text, exact money, readable BASIC, one query language, security on from the start, and a mistake is a loud one.
- The book builds one bicycle shop's application, step by step, with every example run.

## Exercises

1. Write down, as a record, the bicycle shop's first order: an order number, the customer's code, a date, and three order lines (a
   bike, a helmet and a lock) each with a quantity. Which things are fields, which are values?
2. A customer has a billing address and a shipping address. In a table-and-rows database that is often two tables or two sets of
   columns. How many fields would you give a WebMV record for the same thing?
3. Name one thing about WebMV that is turned off until a person turns it on.

Notes on the exercises: [appendix A](appendix-a-answers.md).

*Next: [chapter 2, installing and your first database](02-installing.md).*
