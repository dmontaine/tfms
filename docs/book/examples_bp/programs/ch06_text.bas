// Chapter 6, section 6.3: Text
shop = 'Zürich Bikes'
print len(shop)
print upcase(shop)
print downcase(shop)
print left(shop, 6)
print mid(shop, 8, 5)
print right(shop, 5)
print trim('   padded   ')
print replace('road bike', 'road', 'gravel')
print starts_with(shop, 'Zü')
parts = split('chain,tyre,saddle', ',')
print parts
print join(parts, ' + ')
print str('-', 10)
end
