// Chapter 7, section 7.7: The lines of an order, read by name
order = read(orders, 'O3')
print 'lines: ':order.lines..count
print 'products: ':join(order.lines.product, ', ')
print 'items: ':sum(order.lines.qty)
for each line in order.lines
   product = read(products, line.PRODUCT)
   print '  ':product.name:' x ':line.QTY:' at ':line.UNIT_PRICE
next line
end
