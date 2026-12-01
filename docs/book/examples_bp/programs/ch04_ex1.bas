// Chapter 4, exercise 1: a date written as ISO text into a described field
rec = ''
rec<1> = 'Christmas'
rec<2> = '2026-12-25'
write rec to trial, 'T2'
if not has(trial, 'T2') then
   stop 'no T2'
end if
back = read(trial, 'T2')
print 'stored as ':back<2>
end
