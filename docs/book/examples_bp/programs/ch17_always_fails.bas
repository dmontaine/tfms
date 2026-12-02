// Chapter 17, section 17.4: A program that always fails, to see what a job records
if has(orders, 'o99') then
   order = read(orders, 'o99')
   print order{'status'}
else
   throw 'order o99 is missing'
end if
end
