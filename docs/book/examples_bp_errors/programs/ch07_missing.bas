// Chapter 7, section 7.2: A record that is not there
print has(customers, 'C9999')
customer = read(customers, 'C9999')
print 'this line is not reached'
end
