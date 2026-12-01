// Chapter 21, section 21.5: the courier's price for a parcel (a flat 4.00 for each kilogram)
subroutine ch21_courier_quote(weight, byref quote)
   quote = weight * 4
   return
end
