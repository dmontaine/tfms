// Chapter 6, section 6.10: Collections and lists
bike = { name: 'Roadster', price: 449.99, tags: ['road', 'steel'], in_stock: true }
print bike{'name'}
print bike{'tags'}[2]
bike{'price'} = bike{'price'} + 50
bike{'colour'} = 'green'
print count(bike)
print has(bike, 'colour')
print has(bike, 'weight')
print join(keys(bike), ', ')
for each k, v in bike
   print k:' = ':v
next k

parts = ['chain', 'tyre']
add parts, 'saddle'
print count(parts)
for each i, p in parts
   print i:'. ':p
next i
print join(parts, ', ')
print bike
end
