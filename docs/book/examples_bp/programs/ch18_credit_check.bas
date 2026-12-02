// Chapter 18, section 18.9: CREDIT.CHECK, converted
subroutine ch18_credit_check(cust_id, amount, byref ok)
   ok = 0
   transaction
      if has(CUSTOMER, cust_id) then
         cust = read(CUSTOMER, cust_id)
         limit = cust.credit_limit
         if amount <= limit then
            cust.credit_limit = limit - amount
            write cust
            ok = 1
         end if
         if (amount > limit and limit > 0) or cust.state = 'WA' then
            print 'check with the office: ':cust.name
         end if
      else
         print 'no such customer ':cust_id
      end if
   end transaction
   return
end
