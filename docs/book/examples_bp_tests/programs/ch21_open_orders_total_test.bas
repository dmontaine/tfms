test 'open orders total'
// Chapter 21, section 21.4: the orders file is made by the sidecar, in memory; no database is touched
call ch21_open_orders_total(count, total)
assert count = 2, 'two orders are open'
assert total = 110, 'and they come to 110.00'
print count:' open, worth ':total
end
