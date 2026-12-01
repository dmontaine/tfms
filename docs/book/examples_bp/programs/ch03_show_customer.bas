// Chapter 3, section 3.3: Read a record back and look at its parts
if not has(customers, 'C1001') then
   stop 'no C1001'
end if
rec = read(customers, 'C1001')
print 'name:   ':rec<1>
print 'state:  ':rec<2>
print 'since:  ':rec<3>
print 'phones: ':dcount(rec<4>, vm)
for i = 1 to dcount(rec<4>, vm)
   print '  phone ':i:' is ':rec<4, i>
next i
end
