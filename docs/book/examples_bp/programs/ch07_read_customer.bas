// Chapter 7, section 7.2: Read a record and its fields by name
customer = read(customers, 'C1001')
print customer.id:' ':customer.name
print 'state: ':customer.state
print 'since: ':customer.since:' = ':format(customer.since, 'date.long')
print 'phones: ':join(customer.phone, ', ')

order = read(orders, 'O1')
print 'order ':order.id:' of ':order.customer.name:', ':order.status:', ':order.amount
end
