// Chapter 7, section 7.7: A field with a list of values
bike = read(products, 'P100')
print bike.name:' comes in ':count(bike.colours):' colours: ':join(bike.colours, ', ')
print 'the first is ':bike.colours[1]
add bike.colours, 'blue'
remove bike.colours[1]
write bike
print 'now: ':join(read(products, 'P100').colours, ', ')
end
