// Chapter 3, section 3.3: More customers, with the marks written out
rec = 'Acme Tools':fm:'NY':fm:'20260220':fm:'555-0142':fm:'shop'
write rec to customers, 'C1002'
rec = 'Blue Fox':fm:'CA':fm:'20260302':fm:'555-0188':vm:'555-0189':fm:'shop':vm:'mobile'
write rec to customers, 'C1003'
rec = 'Édith Vélos':fm:'WA':fm:'20260318'
write rec to customers, 'C1004'
rec = 'zed cycles':fm:'OR':fm:'20260402':fm:'555-0166':fm:'mobile'
write rec to customers, 'C1005'
print 'written four more customers'
end
