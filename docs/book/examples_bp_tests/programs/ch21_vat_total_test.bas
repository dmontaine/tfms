test 'vat on a hundred'
// Chapter 21, section 21.1: the first test
call ch21_vat_total(100, 0.2, total)
assert total = 120, 'a hundred plus twenty percent'
print 'total ':total
end
