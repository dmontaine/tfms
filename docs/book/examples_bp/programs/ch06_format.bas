// Chapter 6, section 6.4: Numbers - format
price = 1349.97
print format(price, 'money')
print format(price, 'number')
print format(price, decimals = 1)
print '[':format(3, decimals = 2, width = 8):']'
print '[':format(3, decimals = 2, width = 8, align = 'left'):']'
print format(7, width = 4, fill = '0')
print format(0.255, 'percent')
print format(-5, negative = 'parentheses')
d = parse('2026-11-23', 'date')
print format(d, 'date.long')
print format(add_days(d, 7), 'date.iso')
print format(d, 'dddd d mmmm yyyy')
end
