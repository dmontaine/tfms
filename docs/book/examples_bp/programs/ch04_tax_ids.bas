// Chapter 4, section 4.7: A value in an encrypted field
if not has(customers, 'C1001') then
   stop 'no C1001'
end if
rec = read(customers, 'C1001')
rec<6> = 'DE-123456789'
write rec to customers, 'C1001'
back = read(customers, 'C1001')
print 'read back: ':back<6>
end
