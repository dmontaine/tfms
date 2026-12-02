// Chapter 7, section 7.9: Undo on purpose with rollback
limit = 100
voided = 0
transaction
   for each id in ['O5', 'O6']
      order = read(orders, id)
      order.status = 'VOID'
      write order
      voided = voided + order.amount
   next id
   print 'inside the block, O5 is ':read(orders, 'O5').status
   if voided > limit then
      print voided:' is more than ':limit:': undo'
      rollback
   end if
   print 'not reached when undone'
end transaction
print 'after the block, O5 is ':read(orders, 'O5').status
end
