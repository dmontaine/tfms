// Chapter 15, section 15.7: the sum of every open order, whoever asks
subroutine shop_totals(open_total as number out) api runs as developer
open_total = 0
select ORDERS
loop
   readnext id else exit loop
   if not has(ORDERS, id) then
      continue loop
   end if
   rec = read(ORDERS, id)
   if rec.STATUS = 'OPEN' then open_total += rec.AMOUNT
repeat
return
end
