// Chapter 7, section 7.8: Your own error, and finally
subroutine reserve(product_id, wanted)
   product = read(products, product_id)
   if wanted > 5 then
      throw 'shop.too_many', $'only 5 of {product.name} can be reserved at once'
   end if
   print 'reserved ':wanted:' x ':product.name
end subroutine

for each wanted in [2, 9]
   try
      call reserve('P200', wanted)
   catch 'shop.too_many' as err
      print err.code:': ':err.message
   finally
      print 'request for ':wanted:' dealt with'
   end try
next wanted
end
