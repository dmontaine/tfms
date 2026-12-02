// Chapter 4, section 4.8: Dates as the program sees them
if not has(customers, 'C1001') then
   stop 'no C1001'
end if
rec = read(customers, 'C1001')
since = rec.SINCE
print 'stored:      ':since
print 'shown:       ':format(since, 'date.iso')
print 'long:        ':format(since, 'date.long')
print 'in 30 days:  ':format(add_days(since, 30), 'date.iso')
print 'is it 15 Jan? ':(since = '2026-01-15')
end
