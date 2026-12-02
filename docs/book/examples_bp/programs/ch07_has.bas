// Chapter 7, section 7.2: Ask first with has
for each id in ['C1001', 'C9999', 'C1004']
   if has(customers, id) then
      customer = read(customers, id)
      print id:' is ':customer.name:' (':count(customer.phone):' phones)'
   else
      print id:' is not a customer'
   end if
next id
end
