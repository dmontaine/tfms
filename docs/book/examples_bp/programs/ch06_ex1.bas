// Chapter 6, exercise 1: a receipt for three chains
const vat = 0.2
qty = 3
unit = 12.5
net = qty * unit
tax = net * vat
print $'{qty} x chain at {format(unit, decimals = 2, width = 8)}'
print $'net   {format(net, decimals = 2, width = 8)}'
print $'VAT   {format(tax, decimals = 2, width = 8)}'
print $'total {format(net + tax, decimals = 2, width = 8)}'
end
