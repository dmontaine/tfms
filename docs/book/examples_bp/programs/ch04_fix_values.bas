// Chapter 4, section 4.6: Mend the record, then check it
if not has(customers, 'C1099') then
   stop 'no C1099'
end if
rec = read(customers, 'C1099')
rec<3> = '20260512'
rec<5> = 'shop'
write rec to customers, 'C1099'
print 'mended C1099: since ':format(rec<3>, 'date.iso'):', phone kind ':rec<5>
end
