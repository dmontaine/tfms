// Chapter 7, exercise 4: raise two prices together or not at all
subroutine raise_both(first_id, second_id, amount)
   try
      transaction
         for each id in [first_id, second_id]
            product = read(products, id)
            product.price = product.price + amount
            write product
         next id
      end transaction
      print 'both prices raised'
   catch 'record.missing' as err
      print 'no price changed: ':err.message
   end try
end subroutine

call raise_both('P100', 'P999', 10)
print 'the roadster costs ':read(products, 'P100').price
call raise_both('P100', 'P101', 10)
print 'the roadster costs ':read(products, 'P100').price
end
