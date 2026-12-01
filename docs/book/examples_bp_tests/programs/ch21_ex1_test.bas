test 'vat at fifteen percent'
// Chapter 21, exercise 1: tax at 15 percent on 200
call ch21_vat_total(200, 0.15, total)
assert total = 230, 'two hundred plus fifteen percent'
print 'total ':total
end
