// Chapter 3, exercise 1: a record with a list of values
rec = ''
rec<1> = 'Helmet'
rec<2, 1> = 'black'
rec<2, 2> = 'white'
rec<2, 3> = 'red'
write rec to trial, 'T1'
if not has(trial, 'T1') then
   stop 'no T1'
end if
back = read(trial, 'T1')
print dcount(back<2>, vm):' colours, the second is ':back<2, 2>
end
