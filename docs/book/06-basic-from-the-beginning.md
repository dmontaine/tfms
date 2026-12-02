Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Chapter 6. BASIC from the beginning

**Part 1 of 2.** This half teaches the language itself: values, text, numbers, decisions, loops, procedures, names that do not change,
and collections. Nothing here reads or writes a record. The second half ([chapter 7](07-basic-with-data.md), "BASIC with data") does
that, once this half is familiar.

**Goal.** By the end of this chapter you can write and run a small program of your own, read the message when it goes wrong, and
split a long program into procedures that have names.

**What you need.** A built `tfmd` on your path. No database: every program in this half runs on its own. The programs are in the
folder `docs/book/examples_bp/` ([its README](examples_bp/README.md)); each listing below names its file. Run one from that folder:

```
tfmd basic run programs/ch06_hello.bas
```

## 6.1 Your first program

A BASIC program is a plain text file whose name ends in `.bas`. You write it in any editor and run it with `tfmd basic run`. The
program below keeps a shop's name in a variable and prints two lines. A line that starts with `//` is a comment: tfmd ignores it, and so it ignores the rest of a line after `//`. (A line that starts with `*` is the older form: tfmd still reads it, and `tfmd basic convert` rewrites it to `//`.)

```tfmd-basic file=ch06_hello.bas
// Chapter 6, section 6.1: Your first program
name = 'Zürich Bikes'
print 'Hello, ':name
print 'Characters: ':len(name)
end
```

```output
Hello, Zürich Bikes
Characters: 12
```

Four things to notice.

- `name = 'Zürich Bikes'` made a variable called `name` and put the text in it. There is no declaration: the first assignment makes the
  variable.
- Text is written between single quotes (double quotes work too).
- The colon `:` joins two pieces of text. `'Hello, ':name` is `Hello, Zürich Bikes`.
- `len` counts **characters**, not bytes. `Zürich Bikes` has 12 characters, although the `ü` takes two bytes on disk. Text is UTF-8
  throughout, so an accent, a Greek letter or a Chinese character is one character.

`end` on the last line closes the program. It is optional for running, but the checker (`tfmd basic check`) warns when it is
missing, so the book's programs all have it.

**Try it.** Change the name to your own shop, run the program again, and add a third line that prints `upcase(name)`.

## 6.2 Values and variables

A variable holds one value. The value can be text, a whole number, a number with decimals, or one of the other kinds you meet later.
You do not say which: the variable takes what it is given.

```tfmd-basic file=ch06_values.bas
// Chapter 6, section 6.2: Values and variables
model = 'Roadster'
frame_size = 56
price = 449.99
print model:' in size ':frame_size:' costs ':price
price = price + 50
print 'with the upgrade: ':price
model = upcase(model)
print model
end
```

```output
Roadster in size 56 costs 449.99
with the upgrade: 499.99
ROADSTER
```

A name may hold letters, digits and underscores (`frame_size`); a full stop means only "a member of" (`status.paid`). Names are written in ASCII (A to Z, digits and the underscore);
text values may hold any character. A name is not case sensitive: `Price` and `price` are one variable.

**There are no declarations, and still a typo is caught.** Assigning a variable is what makes it. If you read a name that nothing ever
assigns, tfmd refuses to run the program, and where it can it says which name you probably meant:

```tfmd-basic file=ch06_typo.bas
// Chapter 6, section 6.2: Values and variables - a misspelt name
price = 449.99
print 'The price is ':prise
```

```output exit=1
error[B0111]: PRISE is read but never assigned (did you mean PRICE?)
 --> programs/ch06_typo.bas:3:23
  |
3 | print 'The price is ':prise
  |                       ^^^^^
help: replace PRISE by PRICE
```

The message gives the code (`B0111`), the file, line and column, the line itself with a mark under the problem, and a suggestion.
`tfmd basic explain B0111` says more about any code.

**Try it.** Make the same typo in your own copy of `ch06_values.bas`, and read the message before you fix it.

## 6.3 Text

Text is a sequence of characters. These functions are the ones you will use most; each takes the text first.

```tfmd-basic file=ch06_text.bas
// Chapter 6, section 6.3: Text
shop = 'Zürich Bikes'
print len(shop)
print upcase(shop)
print downcase(shop)
print left(shop, 6)
print mid(shop, 8, 5)
print right(shop, 5)
print trim('   padded   ')
print replace('road bike', 'road', 'gravel')
print starts_with(shop, 'Zü')
parts = split('chain,tyre,saddle', ',')
print parts
print join(parts, ' + ')
print str('-', 10)
end
```

```output
12
ZÜRICH BIKES
zürich bikes
Zürich
Bikes
Bikes
padded
gravel bike
1
["chain","tyre","saddle"]
chain + tyre + saddle
----------
```

- `left(s, n)` and `right(s, n)` take the first and last `n` characters. `mid(s, start, n)` takes `n` characters from position `start`
  (the first character is position 1).
- `starts_with` answers `1` for true and `0` for false. tfmd writes true and false as `1` and `0`.
- `split` makes a **list** of the pieces and `join` is its opposite. A list prints as JSON, with square brackets. Lists are described
  in section 6.10.
- `str('-', 10)` repeats a text ten times: a quick way to draw a line.

**Try it.** Use `split` and `join` to turn `'a;b;c'` into `'a, b, c'`.

## 6.4 Numbers

Numbers are **exact decimals**. There is no binary rounding error to explain to an accountant:

```tfmd-basic file=ch06_numbers.bas
// Chapter 6, section 6.4: Numbers
print 0.1 + 0.2
print 19.99 * 3
print 7 / 2
print 10 / 3
print 22 / 7 * 7
print idiv(7, 2)
print mod(7, 3)
print 2 ** 10
print round(10 / 3, 2)
print round(3, 2)
price = 3
print '[':format(price, decimals = 2, width = 8):']'
print '[':format(3.14159, decimals = 2, width = 8):']'
print min(3, 9, 2)
print max(3, 9, 2)
print clamp(15, 0, 10)
end
```

```output
0.3
59.97
3.5
3.333333
22
3
1
1024
3.33
3
[    3.00]
[    3.14]
2
9
10
```

Read the output line by line.

- `0.1 + 0.2` is exactly `0.3`, and `19.99 * 3` is exactly `59.97`. Addition, subtraction and multiplication are exact.
- **Division** that does not come out even keeps its full decimal while the program works with it, so `22 / 7 * 7` is exactly
  `22`. Only when the number is **shown** is it rounded, to six places: `10 / 3` shows as `3.333333`. For money, `round` the result
  to the places you want (`round(10 / 3, 2)` is `3.33`) before you store or show it.
- `idiv(a, b)` is whole-number division and `mod(a, b)` the remainder. (`//` is not division: it starts a comment.)
- `**` raises to a power.
- `round(x, 2)` does not add zeros: `round(3, 2)` is `3`. To **show** a number with two places, use `format`: `format(price, decimals = 2, width = 8)` writes
  the number with two decimals, right-justified in a column of eight. The next part explains `format`.
- `min`, `max` and `clamp(x, low, high)` keep a number between limits.

### Showing a value: format

A value is **kept** in one form and **shown** in another. `format(value, name, options)` makes the text to show. The name is
optional; the options are written as `name = value` and may come in any order. This program shows the ones you will use first:

```tfmd-basic file=ch06_format.bas
// Chapter 6, section 6.4: Numbers - format
price = 1349.97
print format(price, 'money')
print format(price, 'number')
print format(price, decimals = 1)
print '[':format(3, decimals = 2, width = 8):']'
print '[':format(3, decimals = 2, width = 8, align = 'left'):']'
print format(7, width = 4, fill = '0')
print format(0.255, 'percent')
print format(-5, negative = 'parentheses')
d = parse('2026-11-23', 'date')
print format(d, 'date.long')
print format(add_days(d, 7), 'date.iso')
print format(d, 'dddd d mmmm yyyy')
end
```

```output
$1,349.97
1,349.97
1350.0
[    3.00]
[3.00    ]
0007
25.5%
(5)
November 23, 2026
2026-11-30
Monday 23 November 2026
```

- A **named format** (`'money'`, `'number'`, `'percent'`, `'date.short'`, `'date.long'`, `'date.iso'` and others) says what kind
  of text you want. A **pattern** such as `'dddd d mmmm yyyy'` spells a date out: `yyyy` the year, `mmmm` the month's name, `dddd`
  the day's name, `d` the day number.
- The options are `decimals`, `width` (a number is right-aligned in its column, text left-aligned), `align`, `fill`, `thousands` and
  `negative`. A value longer than `width` loses its end: a report column never grows.
- A misspelt name or option, such as `format(x, 'mony')` or `decimls = 2`, is refused before the program runs, and the message names
  the nearest right word.
- A date is its own kind of value. `parse(text, 'date')` makes one and `add_days(d, 7)` adds days; writing `d + 7` is an error
  that says to use `add_days`. The functions `today()` and `now()` give the date and the time of the moment.

### Reading a value: parse, and what a bad one gives

`parse(text, kind)` is the opposite of `format`: it turns what a person typed into a value. The kinds are `text`, `number`,
`number(n)`, `integer`, `date`, `time`, `datetime`, `boolean` and `json`.

When the text does not fit the kind, the program does **not** stop. `parse` gives an **Invalid value**, which remembers the text it
came from:

```tfmd-basic file=ch06_parse.bas
// Chapter 6, section 6.4: Numbers - parse and Invalid values
typed = '12.50'
qty = parse(typed, 'number')
print qty * 3
oops = parse('twelve', 'number')
print oops is invalid
print original(oops)
print oops
print oops + 1
if oops = 0 then print 'zero' else print 'not zero'
if oops is invalid then print 'please type a number'
end
```

```output
37.5
1
twelve
<invalid: twelve>
<invalid: twelve>
not zero
please type a number
invalid values: 0 read, 2 made, 0 written
```

- `x is invalid` is `1` when `x` is Invalid, and `original(x)` is the text it was made from.
- Arithmetic on an Invalid value gives Invalid (`oops + 1`), so a total that includes one is never a wrong number.
- Every comparison with an Invalid value is **false**, `oops = 0` included. That is why a program asks `is invalid` first.
- The last line of the output is tfmd telling you that two Invalid values were made: `parse('twelve', 'number')`, and `oops + 1`
  (arithmetic on an Invalid makes another).

This is the rule of the whole language: **bad data gives Invalid; bad code stops the program.** What a person typed may be wrong, and
you want to tell them. A program that adds text to a number is wrong, and you want to know at once:

**Text where a number is needed is an error, not a zero.** Older multivalue systems treated `'three' + 1` as `1` and went on. tfmd
stops, says which value and which line, and changes nothing:

```tfmd-basic file=ch06_bad_number.bas
// Chapter 6, section 6.4: Numbers - text where a number is needed
qty = 'three'
print 'before'
print qty + 1
print 'after'
```

```output exit=1
before
value.not_number: Non-numeric where numeric required: "three" at line 4 of ch06_bad_number
  called from ch06_bad_number line 4
```

The line before the error was printed; the line after was never reached. The program ends with exit status 1, so a script that ran it
knows it failed. Dividing by zero stops the same way:

```tfmd-basic file=ch06_divide.bas
// Chapter 6, section 6.4: Numbers - division by zero
orders = 0
print 'start'
print 100 / orders
```

```output exit=1
start
sys.program.div_zero: Divide by zero error at line 4 of ch06_divide
  called from ch06_divide line 4
```

([Chapter 7](07-basic-with-data.md) shows how a program can catch an error and carry on.)

**Try it.** What does `print 1 / 8` print? What about `print 1 / 3000`? Run them to see where the six places apply.

## 6.5 Deciding

### if

`if` runs a statement when a condition is true. `then` is followed by one statement on the same line, or by a block that ends with
`end`; `else` works the same way. The first lines of the program below show both forms.

### begin case

`begin case` chooses between several branches. It has two forms. With a **value** after `begin case`, each `case` lists what that
value may be: a single value, a list, a range with `to` (both ends included), or a comparison with `is`. With **nothing** after it,
each `case` is a condition. The first branch that matches runs, and `case else` runs when none does.

```tfmd-basic file=ch06_decisions.bas
// Chapter 6, section 6.5: Deciding - if and begin case
stock = 7
if stock = 0 then
   print 'sold out'
else
   if stock < 5 then print 'low' else print 'in stock'
end if

for n = 1 to 12 step 5
   begin case n
      case 1 to 4, 7
         print n:' low'
      case is > 10
         print n:' big'
      case else
         print n:' other'
   end case
next n

for n = 1 to 3
   begin case
      case n = 1
         print 'one'
      case n = 2
         print 'two'
      case else
         print 'many'
   end case
next n
end
```

```output
in stock
1 low
6 other
11 big
one
two
many
```

The loop (`for n = 1 to 12 step 5`, section 6.6) gives `n` the values 1, 6 and 11.

### between and in

Two words save a long chain of comparisons. `a between low and high` is true when `a` equals either end or lies between them. `a in
(x, y, z)` is true when `a` equals one of the listed values. Both have a `not` form.

```tfmd-basic file=ch06_between_in.bas
// Chapter 6, section 6.5: Deciding - between, in, and, or
price = 450
print price between 100 and 500
print price not between 100 and 500
bike = 'road'
if bike in ('road', 'gravel') then print 'drop bars'
if bike not in ('road', 'gravel') then print 'flat bars' else print 'not flat'
if bike = 'road' and price < 400 then print 'cheap road' else print 'not a cheap road'
if (bike = 'road' or bike = 'gravel') and price > 400 then print 'a dear drop-bar bike'
end
```

```output
1
0
drop bars
not flat
not a cheap road
a dear drop-bar bike
```

`and` and `or` are written in lower case or upper case, as you like, and they **stop at the first answer**: in `a and b`, `b` is not
worked out when `a` is already false.

### and with or: use parentheses

Mixing `and` with `or` in one condition without parentheses is an **error**. Languages disagree about which binds tighter, and tfmd
will not guess for you:

```tfmd-basic file=ch06_mixed.bas
// Chapter 6, section 6.5: Deciding - and and or mixed
a = 1
b = 0
if a = 1 or b = 0 and a = 2 then print 'mixed'
```

```output exit=1
error[B0120]: AND and OR mixed without parentheses: SD gives them equal precedence and groups left to right, so this means (a = 1 or b = 0) and a = 2
 --> programs/ch06_mixed.bas:4:4
  |
4 | if a = 1 or b = 0 and a = 2 then print 'mixed'
  |    ^^^^^^^^^^^^^^^^^^^^^^^^
help: parenthesise the left part to keep SD's meaning
```

Write the parentheses you mean, as the last line of `ch06_between_in.bas` does.

**Try it.** Write a `begin case` that prints `weekday`, `weekend` or `not a day` for a number from 1 to 7 (1 is Monday).

## 6.6 Repeating

`for` counts, `loop` repeats until you say stop. In both, `exit` leaves the loop and `continue` skips to the next round.

```tfmd-basic file=ch06_loops.bas
// Chapter 6, section 6.6: Repeating
total = 0
for i = 1 to 5
   total = total + i
next i
print 'sum 1..5 = ':total

for i = 10 to 1 step -3
   print i
next i

n = 0
loop
   n = n + 1
   if n = 2 then continue
   if n > 4 then exit
   print 'n=':n
repeat

count = 3
loop while count > 0 do
   print 'countdown ':count
   count = count - 1
repeat

k = 0
loop until k >= 2 do
   k = k + 1
   print 'k=':k
repeat

for i = 1 to 3
   for j = 1 to 3
      if j = 2 then continue for
      if i = 2 then exit for i
      print i:',':j
   next j
next i
end
```

```output
sum 1..5 = 15
10
7
4
1
n=1
n=3
n=4
countdown 3
countdown 2
countdown 1
k=1
k=2
1,1
1,3
```

- `for i = 1 to 5` counts up by 1; `step` changes the size, and a negative `step` counts down.
- `loop ... repeat` repeats forever until an `exit`. `loop while condition do` and `loop until condition do` test first.
- In a loop inside a loop, `exit for i` leaves **the loop whose counter is `i`**, whichever is innermost. In the last example,
  when `i` is 2 the inner loop is abandoned and so is the outer one. Naming a loop that is not open is an error.
- There is no `goto` and there are no labels. A loop with `exit` and `continue` does what they were used for.

**Try it.** Print the 8 times table, `8 x 1 = 8` to `8 x 12 = 96`.

## 6.7 Text with expressions inside

Joining pieces with `:` works, and gets hard to read. A text that starts with `$` may hold an expression between braces; each is
worked out and joined in place.

```tfmd-basic file=ch06_interpolation.bas
// Chapter 6, section 6.7: Text with expressions inside
model = 'Roadster'
qty = 3
unit = 449.99
print 'Order: ':qty:' x ':model:' = ':format(qty * unit, decimals = 2, width = 9)
print $'Order: {qty} x {model} = {format(qty * unit, decimals = 2, width = 9)}'
print $"{{braces}} are shown, {qty + 1} is worked out"
end
```

```output
Order: 3 x Roadster =   1349.97
Order: 3 x Roadster =   1349.97
{braces} are shown, 4 is worked out
```

The two `Order:` lines are the same line written two ways. Use either quote for the outer text; inside the braces use the other. A
doubled brace, `{{` or `}}`, is a brace you want printed. A text **without** the `$` is never read this way, so an ordinary text
that contains a brace is safe.

**Try it.** Rewrite the last `print` of `ch06_values.bas` with `$'...'`.

## 6.8 Procedures and functions

When a program grows, give a piece of it a name. A **subroutine** does something; a **function** works out a value and
returns it, on every path. Both are written in the same file (the examples put them first), each closed by its own word, and a
subroutine is run with `call`. A routine's names are its own: what it assigns does not reach the program (a routine that wants the
program's variable says `shared name` at its top). A **constant** is a name for a value that never changes (section 6.9).

```tfmd-basic file=ch06_procedures.bas
// Chapter 6, section 6.8: Procedures and functions
const vat = 0.2

function with_vat(net) as number
   return net * (1 + vat)
end function

subroutine show_price(item, net)
   print $'{item}: {format(net, decimals = 2, width = 8)} net, {format(with_vat(net), decimals = 2, width = 8)} with VAT'
end subroutine

call show_price('Chain', 12.5)
call show_price('Tyre', 21.99)
print with_vat(50)
end
```

```output
Chain:    12.50 net,    15.00 with VAT
Tyre:    21.99 net,    26.39 with VAT
60
```

`21.99 * 1.2` is `26.388`, shown as `26.39` by `format` (the stored number is not changed by showing it).

### byref

An argument goes by value: the routine gets **a copy**, and changing it does not reach the caller. A parameter marked `byref` is
**the caller's own variable**, so the caller must pass a variable (not a literal or an expression). (`byval`, `in` and `out` are
gone: by value is what a parameter does unless it says `byref`.)

### Defaults and named arguments

A parameter may have a **default**, which must be a constant expression (a literal, `true`, `false`, a constant). A call may give
an argument by its **name**, after the positional ones, in any order. A name that is not a parameter is an error that suggests the
closest one.

```tfmd-basic file=ch06_arguments.bas
// Chapter 6, section 6.8: Arguments - byref, defaults, names
subroutine bump(n, byref total)
   n = n + 1
   total = total + n
end subroutine

subroutine greet(who, greeting = 'Hello')
   print greeting:', ':who:'!'
end subroutine

subroutine ship(order_id, speed = 'STANDARD', insured = false)
   print order_id:' ':speed:' ':insured
end subroutine

a = 10
t = 0
call bump(a, t)
print 'a=':a:' t=':t

call greet('Ana')
call greet('Ben', 'Good morning')
call greet('Cy', greeting = 'Hi')

call ship('A1')
call ship('A2', insured = true)
call ship('A3', speed = 'AIR', insured = true)
end
```

```output
a=10 t=11
Hello, Ana!
Good morning, Ben!
Hi, Cy!
A1 STANDARD 0
A2 STANDARD 1
A3 AIR 1
```

`bump` added 1 to its own copy of `a` (11) and added that to the caller's `t`; `a` is still 10. `false` and `true` print as `0` and `1`.

**Try it.** Add a third parameter to `greet`, `punctuation = '!'`, and call it with `punctuation = '?'`.

## 6.9 Names that do not change

`const name = value` gives a value a name. `enum` gives a group of whole numbers names: members count up from 0 unless you give a
value, and you write them as `enumname.member`. Both are fixed when the program is compiled; assigning one is an error.

```tfmd-basic file=ch06_constants.bas
// Chapter 6, section 6.9: Constants and enumerations
const rate = 0.2

enum status
   open, paid, shipped = 10, closed
end enum

s = status.paid
print 'open ':status.open:', paid ':status.paid:', shipped ':status.shipped:', closed ':status.closed
if s = status.paid then print 'the order is paid'
print 'rate ':rate
end
```

```output
open 0, paid 1, shipped 10, closed 11
the order is paid
rate 0.2
```

`closed` follows `shipped = 10`, so it is 11. Use an enum whenever a program would otherwise compare a variable with a "magic"
number: `if s = status.paid` reads as what it means.

## 6.10 Collections and lists

A **collection** holds named values; a **list** holds values by position (the first is 1). Both can hold each other, and both are
the JSON of the web. You read an element with braces, `bike{'name'}`, and a position in a list with square brackets, `bike{'tags'}[2]`.

```tfmd-basic file=ch06_collections.bas
// Chapter 6, section 6.10: Collections and lists
bike = { name: 'Roadster', price: 449.99, tags: ['road', 'steel'], in_stock: true }
print bike{'name'}
print bike{'tags'}[2]
bike{'price'} = bike{'price'} + 50
bike{'colour'} = 'green'
print count(bike)
print has(bike, 'colour')
print has(bike, 'weight')
print join(keys(bike), ', ')
for each k, v in bike
   print k:' = ':v
next k

parts = ['chain', 'tyre']
add parts, 'saddle'
print count(parts)
for each i, p in parts
   print i:'. ':p
next i
print join(parts, ', ')
print bike
end
```

```output
Roadster
steel
5
1
0
name, price, tags, in_stock, colour
name = Roadster
price = 499.99
tags = ["road","steel"]
in_stock = 1
colour = green
3
1. chain
2. tyre
3. saddle
chain, tyre, saddle
{"name":"Roadster","price":499.99,"tags":["road","steel"],"in_stock":true,"colour":"green"}
```

- Setting a name that does not exist adds it (`colour`). `add list, value` adds to the end of a list.
- `count` gives the number of elements, `has(c, key)` asks whether one exists, `keys(c)` lists the names.
- `for each key, value in collection` walks a collection (or a list's positions and items).
- Printing a collection gives its JSON text. A quoted value is text, a bare number is a number, and `true` is the JSON `true` (a bare key keeps the case it is written in).

Asking for an element that is not there is an error, never an empty answer: `print bike{'weight'}` stops the program with
`collection.no_element: there is no element "weight" in the collection or list`, and says that `has` is the way to ask first.

**Try it.** Add a `weight` of 9.5 to the bike and print it.

## Coming from MV

> **Coming from MV: what changed in this half, and why.** Everything in this box was checked against the program.
>
> - **No `GOSUB`, no `GOTO`, no labels.** A block you entered with `GOSUB` and left with `RETURN` is a `subroutine` that you
>   `call`; a `GOTO` is a loop with `exit` and `continue`, or a routine. `tfmd basic convert` rewrites the first kind and lists the
>   second for a person.
> - **`print`, not `crt` or `display`.** One output statement.
> - **One spelling for each operator.** `<>` not `#` or `NE`; `and`, `or`, `matches`; `:` not `cat`; `**` not `^`; `//` begins a
>   comment, it is no longer integer division (`idiv`).
> - **`and` and `or` stop at the first answer**, and mixing them without parentheses is an error.
> - **Bad data is an error, not a zero.** Text where a number is needed stops the program with `value.not_number`,
>   and a division by zero with `sys.program.div_zero`.
> - **A name read but never assigned is a compile error**, with a "did you mean".
> - **No `fmt`, no `oconv`, no `iconv`, no code strings.** `format(value, name, options)` writes a value out and `parse(text, kind)`
>   reads one in. Text that `parse` cannot read is an Invalid value, not a stop and not a zero.
> - **No `@` variables.** `today()` and `now()` replace `@date` and `@time`; `session.user` replaces `@logname`; the marks are the
>   constants `fm`, `vm` and `sm`.
> - **No `DIM`, `MAT` or `COMMON`.** Lists and collections do their work. `$include` is `use`.
> - **One meaning for the dot: "a member of".** A name holds letters, digits and `_`: `starts_with`, `is_open`, `in_stock`.
> - **Internal procedures replace `GOSUB`** and take arguments, defaults and names.
> - **Text is UTF-8.** `len` counts characters; the old one-byte habits are gone.
> - **`LOCATE` is `find`**, `x[1,3]` is `left`, `mid`, `right`, and `sort` and `replace` have one form each. Converting an old
>   program shows every case.

The old forms do not run. A program that uses several of them is refused with one message for each, each naming what to write instead:

```tfmd-basic file=ch06_old_forms.bas
// Chapter 6, coming from MV: the old forms
crt 'old way'
x = 1
if x # 2 then gosub show
goto done
show:
print x
return
done:
```

```tfmd-run
tfmd basic run programs/ch06_old_forms.bas 2>&1 | grep '^error'
```

```output
error[B0183]: CRT is removed: write print (one output statement); `tfmd basic convert` rewrites it
error[B0177]: # is removed: write `<>` (one spelling for each comparison); `tfmd basic convert` rewrites it
error[B0175]: GOSUB is removed: make the labelled block a LOCAL SUBROUTINE and CALL it; `tfmd basic convert` rewrites a block that is only entered by GOSUB and left by RETURN
error[B0174]: GOTO (and ON ... GOTO, RETURN TO, an input trap that names a label) is removed: put the code in a LOCAL SUBROUTINE and CALL it, or use LOOP ... REPEAT with EXIT and CONTINUE for a loop; `tfmd basic convert` lists it for a person to change
error[B0176]: a label is removed: labels existed only for GOTO and GOSUB; a block entered by GOSUB becomes a LOCAL SUBROUTINE, and `tfmd basic convert` rewrites it
error[B0176]: a label is removed: labels existed only for GOTO and GOSUB; a block entered by GOSUB becomes a LOCAL SUBROUTINE, and `tfmd basic convert` rewrites it
```

(Only the first line of each message is shown here; the real output also shows the line, a mark and a `help:` line.)

## Summary

- A program is a text file ending `.bas`; run it with `tfmd basic run FILE`. The first assignment makes a variable.
- Text is UTF-8 and `len` counts characters. `:` joins; `$'...{expression}...'` fills in values.
- Numbers are exact decimals. A division that does not come out even keeps its full decimal and is shown to six places; use `round` and `format` for money.
- `format(value, name, options)` shows a value; `parse(text, kind)` reads one. Bad text gives an Invalid value that you test with
  `is invalid`; a bad program still stops.
- `if`, `begin case` (a value form and a condition form), `between` and `in` decide. Mix `and` and `or` only with parentheses.
- `for` counts, `loop` repeats, `exit` and `continue` steer, and `exit for i` names the loop to leave.
- `subroutine` and `function` name a piece of a program (its own names are its own; `shared` reaches the program's); `byref`,
  defaults and named arguments say how the data goes in. `const` and `enum` name fixed values. Collections and lists hold structured data.
- Bad data and bad code are refused with a message that names the line.

## Exercises

1. Print a receipt for three chains at 12.50 each: the net, the VAT at 20 per cent, and the total, each shown with two decimals.
2. Print every number from 1 to 20 that is a multiple of 5.
3. Write a `function size_class(cm)` that returns `small` under 52, `medium` from 52 to 56, and `large` above, and use it on a
   list of three frame sizes.

Answers: [appendix A](appendix-a-answers.md).

*Next: [chapter 7, BASIC with data](07-basic-with-data.md), reads and writes the shop's records from these programs.*
