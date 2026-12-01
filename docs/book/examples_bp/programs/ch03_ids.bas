// Chapter 3, section 3.2: Ids, and what tfmd does to them
plain = 'caf':char(233)
combined = 'cafe':char(769)
print 'plain id has ':len(plain):' characters'
print 'combined id has ':len(combined):' characters'
rec = 'Café Cycles'
write rec to trial, plain
if has(trial, combined) then
   back = read(trial, combined)
   print 'the combined spelling finds: ':back
else
   print 'the combined spelling finds nothing'
end if
end
