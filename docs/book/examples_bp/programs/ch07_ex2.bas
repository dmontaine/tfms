// Chapter 7, exercise 2: how many orders are paid, and what they come to
paid = count(o in orders where o.status = 'PAID')
total = sum(o.amount for o in orders where o.status = 'PAID')
print paid:' paid orders, together ':format(total, 'money')
end
