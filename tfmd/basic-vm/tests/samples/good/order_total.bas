test 'order total with tax'
subroutine order_total(answer)
* reads an order, calls a stubbed tax subroutine, prints the total, takes its argument from the sidecar's args
r = read(orders, '1001')
call tax_rate(r<3>, rate)
assert rate = 0.2, 'the rate comes from the stub'
total = r<2> * (1 + rate)
assert total = 14.4
print 'total ':format(total, decimals = 2, width = 8)
assert answer = 'yes', 'the argument'
assert today() = '2026-11-23', 'the clock is frozen'
execute 'LIST ORDERS' capturing listing
assert listing = 'orders listed'
assert rnd(10) < 10, 'seeded'
