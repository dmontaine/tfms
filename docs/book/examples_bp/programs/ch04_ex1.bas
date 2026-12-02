// Chapter 4, exercise 1: a date written as ISO text into a described field
rec = new(trial)
rec.LABEL = 'Christmas'
rec.ON_DATE = '2026-12-25'
write rec to 'T2'
if not has(trial, 'T2') then
   stop 'no T2'
end if
back = read(trial, 'T2')
print 'stored as ':back.ON_DATE
end
