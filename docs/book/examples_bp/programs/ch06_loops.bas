// Chapter 6, section 6.6: Repeating
total = 0
for i = 1 to 5
   total = total + i
next i
print 'sum 1..5 = ':total

for i = 10 to 1 step -3
   print i
next i

n = 0
loop
   n = n + 1
   if n = 2 then continue
   if n > 4 then exit
   print 'n=':n
repeat

count = 3
loop while count > 0 do
   print 'countdown ':count
   count = count - 1
repeat

k = 0
loop until k >= 2 do
   k = k + 1
   print 'k=':k
repeat

for i = 1 to 3
   for j = 1 to 3
      if j = 2 then continue for
      if i = 2 then exit for i
      print i:',':j
   next j
next i
end
