// Chapter 7, section 7.3: A field has the kind the catalog gave it
order = read(orders, 'O2')
print 'date:     ':order.order_date:' shown as ':format(order.order_date, 'date.iso')
print 'is it 9 April 2026? ':(order.order_date = '2026-04-09')
print 'a week later: ':format(add_days(order.order_date, 7), 'date.iso')
print 'amount:   ':order.amount:', plus 10 is ':format(order.amount + 10, decimals = 2)
print 'products: ':order.lines.product
print 'customer: ':order.customer:' is ':order.customer.name
field = 'status'
print field:':   ':order{field}
end
