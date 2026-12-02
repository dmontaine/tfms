// Chapter 7, section 7.6: Write the records a loop walks
for each product in products where product.kind = 'part'
   product.price = round(product.price * 1.1, 2)
   write product
   print product.name:' now ':product.price
next product
end
