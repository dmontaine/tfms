// Chapter 17, section 17.1: A program a job can run - how many orders are open and what they come to
select orders
count = 0
total = 0
loop
   readnext id else exit
   if not has(orders, id) then
      continue
   end if
   order = read(orders, id)
   if order{'status'} = 'OPEN' then
      count = count + 1
      total = total + order{'amount'}
   end if
repeat
print count:' open orders, worth ':total
end
