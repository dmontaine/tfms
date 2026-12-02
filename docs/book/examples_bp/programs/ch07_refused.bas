// Chapter 7, section 7.8: A rule of the catalog refuses a change
order = read(orders, 'O2')
try
   order.status = 'LOST'
   write order
catch 'record.invalid' as err
   print err.message
end try

try
   delete customers, 'C1001'
catch 'sys.trigger.refused' as err
   print err.message
end try

try
   write order to 'O1'
catch 'record.duplicate' as err
   print err.message
end try
print 'O2 is still ':read(orders, 'O2').status
end
