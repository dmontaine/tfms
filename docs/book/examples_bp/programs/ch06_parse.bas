// Chapter 6, section 6.4: Numbers - parse and Invalid values
typed = '12.50'
qty = parse(typed, 'number')
print qty * 3
oops = parse('twelve', 'number')
print oops is invalid
print original(oops)
print oops
print oops + 1
if oops = 0 then print 'zero' else print 'not zero'
if oops is invalid then print 'please type a number'
end
