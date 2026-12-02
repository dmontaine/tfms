// Chapter 7, section 7.9: Someone saved the record while you held a copy
mine = read(orders, 'O6')
theirs = read(orders, 'O6')
theirs.status = 'PAID'
write theirs
print 'the other session saved O6 as ':read(orders, 'O6').status

chain = read(products, 'P201')
try
   transaction
      chain.price = 15
      write chain
      mine.status = 'VOID'
      write mine
   end transaction
catch 'record.conflict' as err
   print err.code:': ':err.message
end try
print 'O6 is ':read(orders, 'O6').status:', the chain costs ':read(products, 'P201').price
end
