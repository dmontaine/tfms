test 'args fill the parameters'
subroutine t(a, b)
   assert a = 'X', 'the first argument'
   print a:' ':b
end subroutine
