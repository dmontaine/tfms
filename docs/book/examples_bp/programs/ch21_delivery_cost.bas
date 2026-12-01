// Chapter 21, section 21.5: the cost to deliver a parcel - the courier's price plus 2.50 for handling
subroutine ch21_delivery_cost(weight, byref cost)
   call ch21_courier_quote(weight, quote)
   cost = quote + 2.50
   return
end
