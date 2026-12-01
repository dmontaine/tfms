test 'credit check reserves credit'
// Chapter 18, section 18.10: a test of CREDIT.CHECK
call ch18_credit_check('C1', 100, ok)
assert ok = 1, 'an amount within the limit is accepted'
call ch18_credit_check('C1', 950, ok)
assert ok = 0, 'an amount over what is left is refused'
if not has(customer, 'C1') then
   stop 'no C1'
end if
cust = read(customer, 'C1')
assert cust<5> = 900, 'only the accepted amount was taken'
end
