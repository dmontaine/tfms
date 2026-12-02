// Chapter 18, section 18.9: a caller of CREDIT.CHECK
call ch18_credit_check('C1001', 1200.50, ok)
print 'C1001, 1200.50: ':ok
call ch18_credit_check('C1001', 4000, ok)
print 'C1001, 4000: ':ok
call ch18_credit_check('C1004', 10, ok)
print 'C1004, 10: ':ok
call ch18_credit_check('C9000', 5, ok)
print 'C9000, 5: ':ok
if not has(CUSTOMER, 'C1001') then
   stop 'no C1001'
end if
cust = read(CUSTOMER, 'C1001')
print 'credit left for C1001: ':format(cust.credit_limit, decimals = 2)
end
