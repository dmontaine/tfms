test 'open orders total, with the key spelt right'
// Chapter 21, exercise 3: the sidecar of ch21_typo_test with "fixtures" spelt right
call ch21_open_orders_total(count, total)
assert count = 1, 'one order is open'
assert total = 100, 'and it comes to 100.00'
end
