test 'open orders total, with a misspelt key'
// Chapter 21, section 21.4: the sidecar spells a key wrongly, and the test cannot find its file
call ch21_open_orders_total(count, total)
assert count = 2, 'two orders are open'
end
