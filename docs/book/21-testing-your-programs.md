Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Chapter 21. Testing your programs

**Goal.** By the end of this chapter you can write a small program that checks another program, run it with `wmv basic test`, read what it
prints when the check fails, and give the test its own clock, its own records and its own answers for the programs it calls, so that the
result is the same on every machine and on every day.

**What you need.** A built `wmv` on your path, and the folder `docs/book/` with `examples_bp/` (the programs) and `examples_bp_tests/`
(the tests). You need [chapter 6](06-basic-from-the-beginning.md): the language. Every command below is typed in the folder
`docs/book`. No database is needed: a test makes its own, in memory. The reference page for this chapter is the "Tests" section of
[basic.md](../basic.md#tests-wmv-test).

## 21.1 Why test, and a first test

A program that works today can stop working next month, because somebody changed it, or changed something it uses, or because the date
changed. You find out in one of two ways: a customer tells you, or a **test** tells you first.

A **test** is a small program whose job is to run another program with known input and say whether the answer is the one you expected.
You write it once. Every time you change anything, you run all the tests, and in a few seconds you know whether something that worked has
broken. This is called **regression testing**; the word means "catching a step backward".

In WebMV a test is a program in the same language, with two differences. Its first line is `test 'a name'`, and it may use the statement
`assert`, which says "this must be true".

First a program to test. It is a **subroutine**, a program that is called by other programs with values to work on, and that gives its
answer back in one of its arguments. This one adds tax to a price:

```wmv-basic file=ch21_vat_total.bas
// Chapter 21, section 21.1: the amount to charge - the net price plus tax
subroutine ch21_vat_total(net, rate, byref total)
   total = net * (1 + rate)
   return
end
```

Its test calls it with a hundred and a rate of 20 percent, and says that the answer must be 120. The test lives in the folder
`examples_bp_tests/programs/`, **not** in the project with the program it tests (section 21.6 says why):

```
// examples_bp_tests/programs/ch21_vat_total_test.bas
test 'vat on a hundred'
// Chapter 21, section 21.1: the first test
call ch21_vat_total(100, 0.2, total)
assert total = 120, 'a hundred plus twenty percent'
print 'total ':total
end
```

Set up a folder for the work. `shop21` is the **project**: the programs under test. `tests21` holds the tests (the exercise tests are
left out for now):

```wmv-run
mkdir -p shop21/programs tests21
cp examples_bp/programs/ch21_*.bas shop21/programs/
cp examples_bp_tests/programs/ch21_[!e]* tests21/
ls shop21/programs tests21
```

```output
shop21/programs:
ch21_courier_quote.bas
ch21_delivery_cost.bas
ch21_late_fee.bas
ch21_open_orders_total.bas
ch21_vat_total.bas

tests21:
ch21_delivery_cost_test.bas
ch21_delivery_cost_test.json
ch21_delivery_real_test.bas
ch21_late_fee_test.bas
ch21_late_fee_test.json
ch21_open_orders_total_test.bas
ch21_open_orders_total_test.json
ch21_typo_test.bas
ch21_typo_test.json
ch21_vat_total_test.bas
ch21_vat_wrong_test.bas
```

Run the first test. `--project shop21` says where the programs under test are:

```wmv-run
wmv basic test --project shop21 tests21/ch21_vat_total_test.bas
```

```output
PASSED  vat on a hundred  (tests21/ch21_vat_total_test.bas)
1 passed, 0 failed, 0 errors
```

Four things to notice.

- The test program starts with `test 'vat on a hundred'`. The text is the test's name, and it is what the report prints.
- `call ch21_vat_total(100, 0.2, total)` calls the subroutine as any program would. The test is a program, so it can call programs.
- `assert total = 120, '...'` is the check. If it is true the test goes on. The text after the comma is the message printed if it is not.
- A passing test prints one line. What the test printed with `print` is kept, and shows with `--format json` (section 21.2).

**Try it.** Change `120` to `121` in your copy of the test, in the folder `tests21`, and run it again. Then read the next section.

## 21.2 What a failing test prints

A test that fails is more useful than one that passes: it must say what was expected and where. This test has the same call but a wrong
expectation, and it prints a line before and after the check:

```
// examples_bp_tests/programs/ch21_vat_wrong_test.bas
test 'vat on a hundred, with a wrong expectation'
// Chapter 21, section 21.2: a test that fails, to read what a failure prints
print 'before'
call ch21_vat_total(100, 0.2, total)
assert total = 121, 'a hundred plus twenty percent'
print 'after'
end
```

```wmv-run
wmv basic test --project shop21 tests21/ch21_vat_wrong_test.bas
```

```output exit=1
FAILED  vat on a hundred, with a wrong expectation  (tests21/ch21_vat_wrong_test.bas)
        ASSERT failed: total = 121 - a hundred plus twenty percent
        at line 5 of vat on a hundred, with a wrong expectation
0 passed, 1 failed, 0 errors
```

Read it line by line.

- `FAILED` and the test's name and file. A test ends in one of three ways: `PASSED`, `FAILED` (an `assert` was not true) or `ERROR` (the
  test could not run, section 21.5).
- `ASSERT failed:` shows the **condition** exactly as you wrote it, then your message. You do not have to say in the message what the
  condition says; say why it matters.
- `at line 5` says where. The line is the line of the `assert` in the test.
- The last line counts the tests. The **exit status** of `wmv basic test` is 0 when every test passed and 1 when any failed or erred, so a
  script, or a git hook, can stop on a broken test.

The test **stops at the first failed assert**: `after` was never printed. With `--format json` the same result is given as data, with the
output the test printed and which lines ran (**coverage**). This is the passing test of section 21.1:

```wmv-run
wmv basic test --project shop21 --format json tests21/ch21_vat_total_test.bas
```

```output
{"tests":[{"name":"vat on a hundred","file":"tests21/ch21_vat_total_test.bas","status":"passed","message":"","output":"total 120\u000a","coverage":{"executed":3,"total":3,"percent":100.0,"missed":[]},"warnings":[]}],"passed":1,"failed":0,"errors":0}
```

`coverage` says that 3 of the 3 lines that could run did run. For the failing test it would say that line 6 (the `print 'after'`) was
missed. A line that no test ever runs is a line nobody has checked.

**Try it.** Run the failing test with `--format json` and find the line that was missed.

## 21.3 The frozen clock

A program that asks what day it is gives a different answer tomorrow, so a test of it passes today and fails next week. That is the worst
kind of test, because the failure is not in the program. So in `wmv basic test` **the clock is frozen**: `today()` and `now()` give the
moment the test says, and the same moment on every run.

The program under test charges a fee of 5.00 when an invoice is paid after its due date:

```wmv-basic file=ch21_late_fee.bas
// Chapter 21, section 21.3: a fee of 5.00 when an invoice is paid after its due date
subroutine ch21_late_fee(due, byref fee)
   fee = 0
   if today() > due then fee = 5
   return
end
```

The test fixes the clock in a **sidecar**: a file with the same name as the test and the ending `.json`, in the same folder. It holds
what the test needs apart from its own lines. Here it holds one key, `clock`:

```json
{"clock": "2026-11-24T09:00:00"}
```

```
// examples_bp_tests/programs/ch21_late_fee_test.bas
test 'late fee'
// Chapter 21, section 21.3: the clock is frozen at 2026-11-24, so "late" never depends on the day you run the test
call ch21_late_fee('2026-11-20', fee)
assert fee = 5, 'an invoice due on the 20th is late on the 24th'
call ch21_late_fee('2026-11-24', fee)
assert fee = 0, 'due today is not late'
call ch21_late_fee('2026-11-30', fee)
assert fee = 0, 'due next week is not late'
assert today() = '2026-11-24', 'the clock is the one in the sidecar'
print 'fees checked'
end
```

```wmv-run
wmv basic test --project shop21 tests21/ch21_late_fee_test.bas
```

```output
PASSED  late fee  (tests21/ch21_late_fee_test.bas)
1 passed, 0 failed, 0 errors
```

The three due dates sit on both sides of the border, and the middle one is **the border itself**: a test for "later than" must have a
case for "the same day". The test's last `assert` checks that the clock really is what the sidecar says.

Without a sidecar the clock is still frozen, at a fixed moment (not the real one), so a test never depends on the day it is run. The
random number generator is frozen in the same way: it starts from a **seed**, so `rnd` gives the same numbers every time. A sidecar can
set it with `"seed"`.

**Try it.** Change the clock in the sidecar to `2026-11-21T09:00:00` and run the test. Which `assert` fails, and why?

## 21.4 Records for a test: fixtures

A program that reads a file needs a file to read. A test must not read the shop's real data, for three reasons: the data changes, a test
that reads it can show private data in a test log, and a test that **writes** to it could damage it. So a test works on an
**in-memory database** that exists only while the test runs and starts empty. The sidecar fills it in, with two keys:

- `files` says what files exist and what their fields are called and are (the same types as chapter 4);
- `fixtures` is the list of records to put in them. A **fixture** is a made-up record that sets up the world for a test.

The program under test counts the open orders and adds up what they come to. It reads the file `orders` in the order of the fields
`order_date`, `amount`, `status`:

```wmv-basic file=ch21_open_orders_total.bas
// Chapter 21, section 21.4: how many orders are open, and what they come to
subroutine ch21_open_orders_total(byref count, byref total)
   select orders
   count = 0
   total = 0
   loop
      readnext id else exit
      if not has(orders, id) then
         continue
      end if
      order = read(orders, id)
      if order<3> = 'OPEN' then
         count = count + 1
         total = total + order<2>
      end if
   repeat
   return
end
```

The sidecar of its test, `ch21_open_orders_total_test.json`, makes the file, three orders (two of them open), and says what the test
must print:

```json
{
 "files": {"orders": {"fields": [
   {"name": "order_date", "type": "date"},
   {"name": "amount", "type": "number(2)"},
   {"name": "status", "type": "text"}]}},
 "fixtures": [
   {"file": "orders", "id": "o1", "fields": ["2026-04-01", "100.00", "OPEN"]},
   {"file": "orders", "id": "o2", "fields": ["2026-04-09", "250.50", "PAID"]},
   {"file": "orders", "id": "o3", "fields": ["2026-04-10", "10.00", "OPEN"]}
 ],
 "expect_output": "2 open, worth 110\n"
}
```

```
// examples_bp_tests/programs/ch21_open_orders_total_test.bas
test 'open orders total'
// Chapter 21, section 21.4: the orders file is made by the sidecar, in memory; no database is touched
call ch21_open_orders_total(count, total)
assert count = 2, 'two orders are open'
assert total = 110, 'and they come to 110.00'
print count:' open, worth ':total
end
```

```wmv-run
wmv basic test --project shop21 tests21/ch21_open_orders_total_test.bas
```

```output
PASSED  open orders total  (tests21/ch21_open_orders_total_test.bas)
1 passed, 0 failed, 0 errors
```

A fixture's `fields` are the values of the record, one for each field, in the order of the file's fields. `expect_output` is a second
check that needs no `assert`: the test fails if what it printed is not this text. Here it also passed.

**A key that is spelt wrongly is caught.** The next sidecar is the same, except that the key is `fixture`, not `fixtures`:

```json
{
 "files": {"orders": {"fields": [
   {"name": "order_date", "type": "date"},
   {"name": "amount", "type": "number(2)"},
   {"name": "status", "type": "text"}]}},
 "fixture": [
   {"file": "orders", "id": "o1", "fields": ["2026-04-01", "100.00", "OPEN"]}
 ]
}
```

```wmv-run
wmv basic test --project shop21 tests21/ch21_typo_test.bas
```

```output exit=1
ERROR   open orders total, with a misspelt key  (tests21/ch21_typo_test.bas)
        tests21/ch21_typo_test.json: "fixture" is not a key of a test setup: did you mean "fixtures"? (the keys are offset, clock, seed, args, files, fixtures, fixtures_file, stubs, expect_output)
0 passed, 0 failed, 1 errors
```

WebMV does not guess: it stops the test as an **ERROR** (section 21.5: the test could not run), names the file and the key, says which key
it thinks you meant, and lists every key a sidecar may have. This chapter uses `clock`, `seed`, `files`, `fixtures`, `stubs` and
`expect_output`; it does not teach the others in the list. The lesson is still general: **a test you have never seen fail has not been
shown to be able to fail.** When a test passes the first time, break it on purpose (change an expected number) and watch it fail, as
section 21.2 did.

**Try it.** Add a fourth order to the fixtures of the real test, an open one of `5.00`. Change the two numbers in the test, and the
words in `expect_output`. Does it pass?

## 21.5 Answers for the programs a program calls: stubs

A program often calls another program that you do not want to run in a test: one that asks a courier's web site for a price, one that
sends a message, one that is slow. The test gives the call a **stub**, a fixed answer, so the program under test can be checked alone.

Here the courier's price comes from a subroutine, and the delivery cost adds a handling fee to it. (The real courier subroutine is a
flat 4.00 for each kilogram; in life it would ask the courier.)

```wmv-basic file=ch21_courier_quote.bas
// Chapter 21, section 21.5: the courier's price for a parcel (a flat 4.00 for each kilogram)
subroutine ch21_courier_quote(weight, byref quote)
   quote = weight * 4
   return
end
```

```wmv-basic file=ch21_delivery_cost.bas
// Chapter 21, section 21.5: the cost to deliver a parcel - the courier's price plus 2.50 for handling
subroutine ch21_delivery_cost(weight, byref cost)
   call ch21_courier_quote(weight, quote)
   cost = quote + 2.50
   return
end
```

First a test with **no** stub. The real courier subroutine is in the project, so it runs, and 3 kilograms cost 12.00 plus 2.50:

```
// examples_bp_tests/programs/ch21_delivery_real_test.bas
test 'delivery with the real courier'
// Chapter 21, section 21.5: no stub, so the real ch21_courier_quote runs: 3 kg at 4.00 plus 2.50
call ch21_delivery_cost(3, cost)
assert cost = 14.5, 'courier 12.00 plus handling 2.50'
print 'cost ':cost
end
```

```wmv-run
wmv basic test --project shop21 tests21/ch21_delivery_real_test.bas
```

```output
PASSED  delivery with the real courier  (tests21/ch21_delivery_real_test.bas)
1 passed, 0 failed, 0 errors
```

Now the same program with the courier replaced. The sidecar's `stubs` names the program to replace, under `call`, and `outs` gives the
value that each argument has when the call returns: `null` for an argument that is left alone (the weight) and `"7.00"` for the
`quote`:

```json
{"stubs": {"call": {"ch21_courier_quote": {"outs": [null, "7.00"]}}}}
```

```
// examples_bp_tests/programs/ch21_delivery_cost_test.bas
test 'delivery with a stubbed courier'
// Chapter 21, section 21.5: the courier's price is a fixed answer, so this test is about the handling fee only
call ch21_delivery_cost(3, cost)
assert cost = 9.5, 'courier 7.00 plus handling 2.50'
print 'cost ':cost
end
```

```wmv-run
wmv basic test --project shop21 tests21/ch21_delivery_cost_test.bas
```

```output
PASSED  delivery with a stubbed courier  (tests21/ch21_delivery_cost_test.bas)
1 passed, 0 failed, 0 errors
```

The cost is 9.50, not 14.50: the real subroutine did not run. The test now checks only the handling fee, and it would pass on a day when
the courier's site is down.

**The third ending: ERROR.** A test **fails** when an `assert` is false. It **errors** when it could not run at all. Here is the first
test again with a project that lacks `ch21_courier_quote`, and no stub:

```wmv-run
mkdir -p shop21b/programs
cp examples_bp/programs/ch21_delivery_cost.bas shop21b/programs/
wmv basic test --project shop21b tests21/ch21_delivery_real_test.bas
```

```output exit=1
ERROR   delivery with the real courier  (tests21/ch21_delivery_real_test.bas)
        Unable to load 'ch21_courier_quote' object code: the subroutine is not in the deployment
        at line 3 of ch21_delivery_cost
0 passed, 0 failed, 1 errors
```

The message names the missing subroutine and the line of the **program** that called it (`line 3 of ch21_delivery_cost`). An error says
that something is wrong with the setup or the program, not with an expectation.

The `stubs` key also takes an `execute` stub, a fixed answer for a sentence a program runs, and the sidecar takes `args`, a list of values for the
program's parameters in order (a program has no terminal to ask a question at, so what it needs comes in as parameters; the test
declares them with a top-level `subroutine NAME(a, b)` after its `test 'name'` line). This chapter does not show them; the
reference page ([basic.md](../basic.md#tests-wmv-test)) lists them.

**Try it.** Write a test, `ch21_ex4_test`, that stubs the courier at 10.00 for five kilograms and asserts that the delivery costs 12.50.
(The answer is in appendix A, and it is also a file.)

## 21.6 Running all the tests

You rarely run one test. Give `wmv basic test` a folder and it runs every test program under it, in the order of the names:

```wmv-run
wmv basic test --project shop21 tests21
```

```output exit=1
PASSED  delivery with a stubbed courier  (tests21/ch21_delivery_cost_test.bas)
PASSED  delivery with the real courier  (tests21/ch21_delivery_real_test.bas)
PASSED  late fee  (tests21/ch21_late_fee_test.bas)
PASSED  open orders total  (tests21/ch21_open_orders_total_test.bas)
ERROR   open orders total, with a misspelt key  (tests21/ch21_typo_test.bas)
        tests21/ch21_typo_test.json: "fixture" is not a key of a test setup: did you mean "fixtures"? (the keys are offset, clock, seed, args, files, fixtures, fixtures_file, stubs, expect_output)
PASSED  vat on a hundred  (tests21/ch21_vat_total_test.bas)
FAILED  vat on a hundred, with a wrong expectation  (tests21/ch21_vat_wrong_test.bas)
        ASSERT failed: total = 121 - a hundred plus twenty percent
        at line 5 of vat on a hundred, with a wrong expectation
5 passed, 1 failed, 1 errors
```

Five tests passed, one failed as written, and one (the misspelt key) could not run. The summary line is the one to watch, and the exit status is 1 because
at least one test did not pass.

**Tests live beside the project, not in it.** A project is what gets deployed, and a test is never deployed. `wmv project check`, which checks a
project the way a deploy would, says so if a test is in it:

```wmv-run
mkdir -p bad21/programs
cp tests21/ch21_vat_total_test.bas bad21/programs/
wmv project check shop21
wmv project check bad21 2>&1 | head -2
```

```output
5 program(s), 0 file(s) checked: 0 error(s), 0 warning(s)
error[D0001]: a TEST program is run with `wmv basic test`; it is not deployed
 --> programs/ch21_vat_total_test.bas:1:1
```

The programs under test are clean. A test put in the `programs` folder of a project, as `bad21` does here, is refused, which is why
`--project shop21` names the programs and the tests are in `tests21`. (The book's own files follow the same rule: the programs are in `examples_bp`, the tests in
`examples_bp_tests`.)

**A path that is not there is refused.** A misspelt path runs nothing, and `wmv basic test` says so and names it:

```wmv-run
wmv basic test --project shop21 tests21/nothing_test.bas
```

```output exit=2
wmv basic test: tests21/nothing_test.bas does not exist: nothing was run
```

The exit status is 2, not 0, so a script cannot take a run of no tests for a success.

**Try it.** Run `wmv basic test` with no path at all. What does it print, and what is its exit status? (The exit status is 2.)

## 21.7 What to test

A test is small and exact. Some habits that make tests worth having:

- **One idea in a test.** A test called `late fee` that checks three dates is one idea. A test that checks the fee, the tax and the
  delivery is three, and when it fails you do not know which.
- **Test the borders.** The values at the edge of a rule (due today, a quantity of zero, an order with no lines) are where programs
  break.
- **Write the test that fails first.** When you find a mistake, write the test that shows it, watch it fail, fix the program, and watch
  it pass. The mistake can never come back unseen.
- **A test needs no person and no clock and no network.** That is what the sidecar is for: the clock, the data and the answers of the
  programs it calls are all in it.
- **Run them all before you deploy** (chapter 15). A project that does not pass its tests is not ready to promote.

## Coming from MV

> **Coming from MV: what changed in this chapter, and why.**
>
> - **A test is a program with `test '...'` and `assert`, run by `wmv basic test`.** In older systems testing a program meant running it in
>   a live account and looking at the screen, or keeping a "test account" with copies of data. Here nothing needs an account at all.
> - **A test never touches real data.** The files it reads are made, in memory, from the sidecar, and they disappear with the test. A
>   program that writes to a file writes to the pretend file. There is no test account to keep in step with the real one.
> - **The date, the clock and the random numbers are frozen.** `today()` is the date the sidecar says, so a test of "is this invoice
>   late?" gives the same answer on every day of the year. A program that read the system date (`DATE()`, `@DATE`) could not be tested
>   twice.
> - **A call can be replaced by a stub.** `CALL` of a subroutine that needs the outside world is given a fixed answer, so the program
>   under test is checked alone, and a test does not fail because a courier's site is down.
> - **`assert` says what and where.** It prints the condition as written and the line, and the command's exit status is 1 when any test
>   failed, so a script can stop.
> - **Tests are not part of what is deployed.** `wmv project check` refuses a test inside a project, so a test cannot reach production by
>   mistake, and a database never holds code whose only job is to test.

## Summary

- A **test** is a program whose first line is `test 'name'`, which uses `assert`, and which `wmv basic test PATH` runs. `--project DIR` says
  where the programs under test are.
- A test ends `PASSED`, `FAILED` (an `assert` was false) or `ERROR` (it could not run). The command's exit status is 0 when all passed.
- A failed `assert` prints the condition, your message and the line; the test stops there. `--format json` gives the result, the output and the
  coverage as data.
- The **clock** and the random numbers are frozen. A **sidecar** `NAME.json` beside the test gives the `clock`, `seed`, `args`,
  `files`, `fixtures`, `stubs` and `expect_output`.
- **Fixtures** put made-up records in an in-memory file. A misspelt key in the sidecar is an ERROR that names the key it thinks you meant.
- **Stubs** give a `call` or an `execute` a fixed answer.
- Tests live beside the project, never in it. A path that does not exist is refused (exit status 2).

## Exercises

Answers are in [appendix A](appendix-a-answers.md#chapter-21).

1. Write a test for `ch21_vat_total` with a rate of 15 percent on 200. What must the total be, and what does the run print?
2. Write a test of `ch21_late_fee` whose clock is the last second of 2026 (`2026-12-31T23:59:59`). An invoice due on `2026-12-30` is late
   and one due on `2026-12-31` is not. What does the sidecar hold?
3. The test `ch21_typo_test` errors because of a misspelt key. Write the sidecar that makes it expect what it should: one order, open, of
   100.00. Change the test's two asserts to match, and run it.
4. Stub the courier at 10.00 and test that 5 kilograms cost 12.50 to deliver. Which file holds the 10.00, and which holds the 12.50?
