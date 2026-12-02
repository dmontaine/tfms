// Chapter 7, section 7.6: A loop over a selection of a file
total = 0
for each order in orders where order.status = 'OPEN' by order.order_date desc
   print order.id:' ':format(order.order_date, 'date.iso'):' ':format(order.customer.name, width = 13):format(order.amount, decimals = 2, width = 8)
   total = total + order.amount
next order
print 'open orders come to ':format(total, 'money')
end
