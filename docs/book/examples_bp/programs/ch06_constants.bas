// Chapter 6, section 6.9: Constants and enumerations
const rate = 0.2

enum status
   open, paid, shipped = 10, closed
end enum

s = status.paid
print 'open ':status.open:', paid ':status.paid:', shipped ':status.shipped:', closed ':status.closed
if s = status.paid then print 'the order is paid'
print 'rate ':rate
end
