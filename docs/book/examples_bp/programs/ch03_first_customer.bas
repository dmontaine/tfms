// Chapter 3, section 3.1: Write a record before you describe it
rec = ''
rec<1> = 'Zürich Bikes'
rec<2> = 'CA'
rec<3> = '20260115'
rec<4, 1> = '555-0100'
rec<4, 2> = '555-0123'
rec<4, 3> = '555-0177'
rec<5, 1> = 'shop'
rec<5, 2> = 'mobile'
rec<5, 3> = 'workshop'
write rec to customers, 'C1001'
print 'written C1001 with ':dcount(rec, fm):' fields'
end
