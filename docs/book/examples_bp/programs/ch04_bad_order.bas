// Chapter 4, section 4.6: A checked reference refuses a customer that does not exist
rec = 'C9999':fm:'20261101':fm:'OPEN':fm:'P201':fm:'1':fm:'12.50':fm:'12.50'
write rec to orders, 'O9'
print 'this line is not reached'
end
