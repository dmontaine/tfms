// Chapter 7, section 7.9: All or nothing
subroutine pay_both(first_id, second_id)
   try
      transaction
         for each id in [first_id, second_id]
            order = read(orders, id)
            order.status = 'PAID'
            write order
            print 'paid ':id
         next id
      end transaction
      print 'both paid'
   catch 'record.missing' as err
      print 'nothing paid: ':err.message
   end try
end subroutine

call pay_both('O1', 'O99')
print 'O1 is ':read(orders, 'O1').status
call pay_both('O1', 'O3')
print 'O1 is ':read(orders, 'O1').status
end
