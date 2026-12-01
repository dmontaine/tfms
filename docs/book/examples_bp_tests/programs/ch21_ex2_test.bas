test 'late fee on the last day of the year'
// Chapter 21, exercise 2: the clock is frozen on the last day of 2026
call ch21_late_fee('2026-12-30', fee)
assert fee = 5, 'due yesterday is late'
call ch21_late_fee('2026-12-31', fee)
assert fee = 0, 'due today is not late'
print 'fees checked'
end
