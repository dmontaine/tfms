test 'delivery with the real courier'
// Chapter 21, section 21.5: no stub, so the real ch21_courier_quote runs: 3 kg at 4.00 plus 2.50
call ch21_delivery_cost(3, cost)
assert cost = 14.5, 'courier 12.00 plus handling 2.50'
print 'cost ':cost
end
