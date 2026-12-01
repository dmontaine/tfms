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
