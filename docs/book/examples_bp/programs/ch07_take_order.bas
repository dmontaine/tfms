// Chapter 7, section 7.10: Take an order - all the parts together
// One call makes one order: the order record and its lines, all or nothing.
subroutine take_order(order_id, customer_id, wanted)
   try
      transaction
         customer = read(customers, customer_id)
         order = new(orders)
         order.customer = customer.id
         order.order_date = '2026-06-02'
         order.status = 'OPEN'
         amount = 0
         for each want in wanted
            product = read(products, want{'product'})
            add order.lines, { product: product.id, qty: want{'qty'}, unit_price: product.price }
            amount = amount + want{'qty'} * product.price
         next want
         order.amount = amount
         write order to order_id
      end transaction
      print order_id:' taken for ':customer.name:': ':format(amount, 'money')
   catch 'record.missing' as err
      print order_id:' not taken: ':err.message
   catch 'sys.lock.timeout' as err
      print order_id:' not taken: another session holds a record, try again'
   end try
end subroutine

call take_order('O7', 'C1002', [{ product: 'P201', qty: 2 }, { product: 'P202', qty: 1 }])
call take_order('O8', 'C1002', [{ product: 'P201', qty: 1 }, { product: 'P999', qty: 1 }])

for each order in orders where order.customer = 'C1002' by order.id
   print order.id:' ':order.status:' ':format(order.amount, decimals = 2, width = 7)
   for each line in order.lines
      product = read(products, line.PRODUCT)
      print '   ':format(product.name, width = 8):format(line.QTY, width = 3):format(line.UNIT_PRICE, decimals = 2, width = 8)
   next line
next order
print 'O8 exists: ':has(orders, 'O8')
end
