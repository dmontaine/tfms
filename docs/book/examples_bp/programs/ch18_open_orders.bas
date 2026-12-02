// Chapter 18, section 18.8: OPEN.ORDERS, converted
select ORDERS
cutoff = parse('04/05/2026', 'date')
old_count = 0
loop
   readnext id else exit
   if not has(ORDERS, id) then
      continue
   end if
   row = read(ORDERS, id)
   if row.status = 'OPEN' then
      if row.order_date < cutoff then old_count = old_count + 1
      lines = row.lines..count
      print format(id, width = 6, align = 'left'):format(row.order_date, 'date.short'):format(lines, width = 4, align = 'right'):' line(s)'
   end if
repeat
print old_count:' open order(s) before ':format(cutoff, 'date.short')
end
