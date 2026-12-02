// Chapter 7, section 7.7: Add, change and remove lines, then write
order = read(orders, 'O5')
print 'before: ':order.lines..count:' lines, amount ':order.amount
add order.lines, { product: 'P200', qty: 1, unit_price: 43.89 }
order.lines[1].QTY = 3
remove order.lines[2]
amount = 0
for each line in order.lines
   amount = amount + line.QTY * line.UNIT_PRICE
next line
order.amount = amount
write order
again = read(orders, 'O5')
print 'after:  ':again.lines..count:' lines, amount ':again.amount
print 'products ':join(again.lines.product, ', '):', quantities ':join(again.lines.qty, ', ')
end
