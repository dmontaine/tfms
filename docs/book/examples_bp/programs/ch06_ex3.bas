// Chapter 6, exercise 3: a frame size class
function size_class(cm) as text
   begin case
      case cm < 52
         return 'small'
      case cm <= 56
         return 'medium'
      case else
         return 'large'
   end case
end function

for each i, cm in [48, 54, 58]
   print 'bike ':i:': ':cm:' cm is ':size_class(cm)
next i
end
