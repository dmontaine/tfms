// Chapter 18, section 18.7: ORDER.TOTAL, converted
input order_id
if not has(ORDERS, order_id) then
   print 'no such order ':order_id
   stop
end if
order = read(ORDERS, order_id)
if has(CUSTOMER, order<1>) then
   cust = read(CUSTOMER, order<1>)
else
   cust = 'unknown customer'
end if
print 'order ':order_id:' of ':cust<1>
print 'date   ':format(order<2>, 'date.short')
total = 0
for i = 1 to dcount(order<4>, vm)
   call line_amount
   total = total + amount
next i
print 'total  ':format(total, decimals = 2)
stop

subroutine line_amount
   shared amount, i, order
   amount = order<5, i> * order<6, i>
   print '  ':format(order<4, i>, width = 12, align = 'left'):format(order<5, i>, width = 4, align = 'right'):format(amount, decimals = 2, width = 10)
end subroutine

end
