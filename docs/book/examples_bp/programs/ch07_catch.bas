// Chapter 7, section 7.8: Catch an error by its name
try
   customer = read(customers, 'C9999')
   print 'this line is not reached'
catch 'record.missing' as err
   print 'caught ':err.code
   print err.message
end try

try
   bell = new(products)
   bell.name = 'Bell'
   write bell to 'P100'
catch 'record.duplicate' as err
   print 'caught ':err.code
   print err.message
end try

order = read(orders, 'O2')
try
   order.order_date = 'next week'
   write order
catch 'record.invalid' as err
   print 'caught ':err.code:' about the field ':err.field
   print err.message
end try

try
   order = read(orders, 'O99')
catch 'record' as err
   print 'the family record takes ':err.code
end try

try
   order = read(orders, 'O99')
catch as err
   print 'a bare catch takes ':err.code
end try
print 'the program went on'
end
