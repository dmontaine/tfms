// Chapter 15, section 15.2: the amount of an order with tax added
subroutine order_price(order_id as text, rate as number, total as number out) api
if not has(ORDERS, order_id) then
   total = 0
   return
end if
rec = read(ORDERS, order_id)
// field 3 of an order is its AMOUNT
total = round(rec<3> * (1 + rate), 2)
return
end
