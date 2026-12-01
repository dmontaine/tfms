test 'vat on a hundred, with a wrong expectation'
// Chapter 21, section 21.2: a test that fails, to read what a failure prints
print 'before'
call ch21_vat_total(100, 0.2, total)
assert total = 121, 'a hundred plus twenty percent'
print 'after'
end
