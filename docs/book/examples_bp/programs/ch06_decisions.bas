// Chapter 6, section 6.5: Deciding - if and begin case
stock = 7
if stock = 0 then
   print 'sold out'
else
   if stock < 5 then print 'low' else print 'in stock'
end if

for n = 1 to 12 step 5
   begin case n
      case 1 to 4, 7
         print n:' low'
      case is > 10
         print n:' big'
      case else
         print n:' other'
   end case
next n

for n = 1 to 3
   begin case
      case n = 1
         print 'one'
      case n = 2
         print 'two'
      case else
         print 'many'
   end case
next n
end
