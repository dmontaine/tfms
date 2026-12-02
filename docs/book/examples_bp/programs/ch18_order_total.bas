// Chapter 18, section 18.7: ORDER.TOTAL, converted
subroutine order_total(order_id)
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
return

subroutine line_amount
   shared amount, i, order
   amount = order.lines[i].line_qty * order.lines[i].line_price
   print '  ':format(order.lines[i].line_sku, width = 12, align = 'left'):format(order.lines[i].line_qty, width = 4, align = 'right'):format(amount, decimals = 2, width = 10)
end subroutine

end
