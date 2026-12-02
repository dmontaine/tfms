// Chapter 7, section 7.6: select gives a list of ids
limit = 100
big = select(o in orders where o.amount > limit)
print count(big):' orders over ':limit:': ':join(big, ', ')
for each id in big
   order = read(orders, id)
   print id:' ':order.customer.name:' ':order.amount
next id
end
