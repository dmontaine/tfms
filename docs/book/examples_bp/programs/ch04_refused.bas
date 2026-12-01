// Chapter 4, section 4.6: A checked field refuses a bad value
if not has(customers, 'C1099') then
   stop 'no C1099'
end if
rec = read(customers, 'C1099')
rec<5> = 'office'
write rec to customers, 'C1099'
print 'this line is not reached'
end
