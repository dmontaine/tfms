// Chapter 7, section 7.4: read_or_new - the record, or an empty one
bell = read_or_new(products, 'P300')
print 'P300 exists before: ':has(products, 'P300')
bell.name = 'Bell'
bell.kind = 'part'
bell.price = 6.5
write bell
print 'P300 exists after:  ':has(products, 'P300')
print bell.id:' ':bell.name:' ':bell.price
end
