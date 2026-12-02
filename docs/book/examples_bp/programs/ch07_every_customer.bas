// Chapter 7, section 7.6: A loop over every record of a file
n = 0
for each customer in customers
   n = n + 1
   who = customer.id
   print who:'  ':format(customer.name, width = 14):' orders: ':count(o in orders where o.customer = who)
next customer
print n:' customers'
end
