// Chapter 7, exercise 3: ask by catching instead of by has
for each id in ['P100', 'P555', 'P202']
   try
      product = read(products, id)
      print id:' ':product.name
   catch 'record.missing' as err
      print id:' is not a product'
   end try
next id
end
