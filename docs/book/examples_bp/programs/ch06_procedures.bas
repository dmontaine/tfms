// Chapter 6, section 6.8: Procedures and functions
const vat = 0.2

function with_vat(net) as number
   return net * (1 + vat)
end function

subroutine show_price(item, net)
   print $'{item}: {format(net, decimals = 2, width = 8)} net, {format(with_vat(net), decimals = 2, width = 8)} with VAT'
end subroutine

call show_price('Chain', 12.5)
call show_price('Tyre', 21.99)
print with_vat(50)
end
