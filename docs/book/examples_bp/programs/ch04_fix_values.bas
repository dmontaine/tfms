// Chapter 4, section 4.6: Mend the record, then check it
if not has(customers, 'C1099') then
   stop 'no C1099'
end if
rec = read(customers, 'C1099')
rec.SINCE = '20260512'
rec.PHONE_KIND = ['shop']
write rec
print 'mended C1099: since ':format(rec.SINCE, 'date.iso'):', phone kind ':join(rec.PHONE_KIND, ', ')
end
