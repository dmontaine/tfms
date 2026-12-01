// Chapter 6, section 6.5: Deciding - between, in, and, or
price = 450
print price between 100 and 500
print price not between 100 and 500
bike = 'road'
if bike in ('road', 'gravel') then print 'drop bars'
if bike not in ('road', 'gravel') then print 'flat bars' else print 'not flat'
if bike = 'road' and price < 400 then print 'cheap road' else print 'not a cheap road'
if (bike = 'road' or bike = 'gravel') and price > 400 then print 'a dear drop-bar bike'
end
