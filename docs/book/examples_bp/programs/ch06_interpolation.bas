// Chapter 6, section 6.7: Text with expressions inside
model = 'Roadster'
qty = 3
unit = 449.99
print 'Order: ':qty:' x ':model:' = ':format(qty * unit, decimals = 2, width = 9)
print $'Order: {qty} x {model} = {format(qty * unit, decimals = 2, width = 9)}'
print $"{{braces}} are shown, {qty + 1} is worked out"
end
