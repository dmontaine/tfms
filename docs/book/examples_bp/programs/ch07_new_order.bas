// Chapter 7, section 7.4: A new record under an id of your choice
order = new(orders)
order.customer = 'C1002'
order.order_date = '2026-06-01'
order.status = 'OPEN'
add order.lines, { product: 'P202', qty: 2, unit_price: 24.00 }
order.amount = 48
write order to 'O6'
print 'written ':order.id
back = read(orders, 'O6')
print back.id:' ':format(back.order_date, 'date.long'):' ':back.customer.name:' ':back.amount
end
