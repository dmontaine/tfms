// Chapter 7, exercise 1: every customer who has a phone
for each customer in customers
   if count(customer.phone) > 0 then
      print customer.name:': ':join(customer.phone, ', ')
   end if
next customer
end
