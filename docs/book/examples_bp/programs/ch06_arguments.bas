// Chapter 6, section 6.8: Arguments - byref, defaults, names
subroutine bump(n, byref total)
   n = n + 1
   total = total + n
end subroutine

subroutine greet(who, greeting = 'Hello')
   print greeting:', ':who:'!'
end subroutine

subroutine ship(order_id, speed = 'STANDARD', insured = false)
   print order_id:' ':speed:' ':insured
end subroutine

a = 10
t = 0
call bump(a, t)
print 'a=':a:' t=':t

call greet('Ana')
call greet('Ben', 'Good morning')
call greet('Cy', greeting = 'Hi')

call ship('A1')
call ship('A2', insured = true)
call ship('A3', speed = 'AIR', insured = true)
end
