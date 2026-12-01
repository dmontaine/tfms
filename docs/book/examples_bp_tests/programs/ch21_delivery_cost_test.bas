test 'delivery with a stubbed courier'
// Chapter 21, section 21.5: the courier's price is a fixed answer, so this test is about the handling fee only
call ch21_delivery_cost(3, cost)
assert cost = 9.5, 'courier 7.00 plus handling 2.50'
print 'cost ':cost
end
