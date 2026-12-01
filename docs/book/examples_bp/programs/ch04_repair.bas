// Chapter 4, section 4.8: A repair, with a date, a time and a datetime
rec = ''
rec<1> = 'C1002'
rec<2> = 'Replace the rear wheel'
rec<3> = '2026-11-23T15:05:00Z'
rec<4> = '07:05:00.5'
rec<5> = '2026-11-27'
write rec to repairs, 'R1'
if not has(repairs, 'R1') then
   stop 'no R1'
end if
back = read(repairs, 'R1')
print 'booked:  ':back<3>
print 'opens:   ':back<4>
print 'due:     ':back<5>
end
