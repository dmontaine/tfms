// Chapter 18, section 18.9: CREDIT.CHECK, converted
subroutine ch18_credit_check(cust_id, amount, byref ok)
   ok = 0
   transaction
      if has(CUSTOMER, cust_id) then
         cust = read(CUSTOMER, cust_id)
         limit = cust<5>
         if amount <= limit then
            cust<5> = limit - amount
            write cust to CUSTOMER, cust_id
            ok = 1
         end if
         if (amount > limit and limit > 0) or cust<2> = 'WA' then
            print 'check with the office: ':cust<1>
         end if
      else
         print 'no such customer ':cust_id
      end if
   end transaction
   return
end
