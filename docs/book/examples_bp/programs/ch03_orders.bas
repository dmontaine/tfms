// Chapter 3, section 3.3: The orders, each with its lines
// fields: customer, date, status, then the lines (product, quantity, unit price), then the total
rec = 'C1001':fm:'20260401':fm:'OPEN':fm:'P100':vm:'P200':fm:'1':vm:'1':fm:'449.99':vm:'39.90':fm:'489.89'
write rec to orders, 'O1'
rec = 'C1001':fm:'20260409':fm:'PAID':fm:'P201':fm:'3':fm:'12.50':fm:'37.50'
write rec to orders, 'O2'
rec = 'C1003':fm:'20260410':fm:'OPEN':fm:'P101':vm:'P202':fm:'1':vm:'1':fm:'799.00':vm:'24.00':fm:'823.00'
write rec to orders, 'O3'
rec = 'C1005':fm:'20260412':fm:'PAID':fm:'P200':fm:'2':fm:'39.90':fm:'79.80'
write rec to orders, 'O4'
rec = 'C1003':fm:'20260502':fm:'OPEN':fm:'P201':vm:'P202':fm:'2':vm:'1':fm:'12.50':vm:'24.00':fm:'49.00'
write rec to orders, 'O5'
print 'written five orders'
end
