// Chapter 7, section 7.4: Read, change, write
product = read(products, 'P201')
print product.name:' costs ':product.price
product.price = product.price + 0.5
write product
again = read(products, 'P201')
print again.name:' now costs ':again.price
end
