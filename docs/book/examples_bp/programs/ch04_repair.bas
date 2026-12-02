// Chapter 4, section 4.8: A repair, with a date, a time and a datetime
rec = new(repairs)
rec.CUSTOMER = 'C1002'
rec.JOB = 'Replace the rear wheel'
rec.BOOKED = '2026-11-23T15:05:00Z'
rec.OPENS = '07:05:00.5'
rec.DUE = '2026-11-27'
write rec to 'R1'
if not has(repairs, 'R1') then
   stop 'no R1'
end if
back = read(repairs, 'R1')
print 'booked:  ':back.BOOKED
print 'opens:   ':back.OPENS
print 'due:     ':back.DUE
end
