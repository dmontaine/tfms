// Chapter 21, section 21.3: a fee of 5.00 when an invoice is paid after its due date
subroutine ch21_late_fee(due, byref fee)
   fee = 0
   if today() > due then fee = 5
   return
end
