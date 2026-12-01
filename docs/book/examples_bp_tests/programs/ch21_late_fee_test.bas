test 'late fee'
// Chapter 21, section 21.3: the clock is frozen at 2026-11-24, so "late" never depends on the day you run the test
call ch21_late_fee('2026-11-20', fee)
assert fee = 5, 'an invoice due on the 20th is late on the 24th'
call ch21_late_fee('2026-11-24', fee)
assert fee = 0, 'due today is not late'
call ch21_late_fee('2026-11-30', fee)
assert fee = 0, 'due next week is not late'
assert today() = '2026-11-24', 'the clock is the one in the sidecar'
print 'fees checked'
end
