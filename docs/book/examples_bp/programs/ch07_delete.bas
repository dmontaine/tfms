// Chapter 7, section 7.5: Delete a record
print 'before: ':has(products, 'P300')
delete products, 'P300'
print 'after:  ':has(products, 'P300')
end
