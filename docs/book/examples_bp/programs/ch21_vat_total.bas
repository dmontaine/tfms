// Chapter 21, section 21.1: the amount to charge - the net price plus tax
subroutine ch21_vat_total(net, rate, byref total)
   total = net * (1 + rate)
   return
end
