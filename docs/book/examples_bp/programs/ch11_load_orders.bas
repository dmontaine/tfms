// Chapter 11, section 11.1: Load the shop's customers and orders

write 'Acme Tools':fm:'West' to customers, 'c1'
write 'Blue Fox':fm:'East' to customers, 'c2'
write 'Cyan Co':fm:'West' to customers, 'c3'

// an order: customer, date, status, amount, then the lines (item, quantity, price)
write 'c1':fm:'20260401':fm:'OPEN':fm:'100.00':fm:'Widget':vm:'Gadget':fm:'2':vm:'1':fm:'25.00':vm:'50.00' to orders, 'o1'
write 'c1':fm:'20260409':fm:'PAID':fm:'250.50':fm:'Bolt':vm:'Panel':fm:'10':vm:'3':fm:'1.50':vm:'78.50' to orders, 'o2'
write 'c2':fm:'20260410':fm:'OPEN':fm:'75.25':fm:'Hinge':fm:'1':fm:'75.25' to orders, 'o3'
write 'c2':fm:'20260412':fm:'PAID':fm:'20.00' to orders, 'o4'
write 'c1':fm:'20260502':fm:'OPEN':fm:'10.00':fm:'Glue':fm:'4':fm:'2.50' to orders, 'o5'
print 'loaded 3 customers and 5 orders'
end
