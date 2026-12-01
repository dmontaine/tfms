test 'delivery of five kilograms with a stubbed courier'
// Chapter 21, exercise 4: the courier says 10.00 for five kilograms
call ch21_delivery_cost(5, cost)
assert cost = 12.5, 'courier 10.00 plus handling 2.50'
print 'cost ':cost
end
