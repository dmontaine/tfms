// Chapter 5, section 5.7: Two orders whose dates depend on today, for the period tests
today_date = today()
// an order placed today
rec = 'C1002':fm:today_date:fm:'OPEN':fm:'P201':fm:'1':fm:'12.50':fm:'12.50'
write rec to orders, 'O6'
// an order from last month: ten days before its end (today less its day of the month is the last day of last month)
rec = 'C1004':fm:add_days(today_date, -day(today_date) - 10):fm:'PAID':fm:'P102':fm:'1':fm:'389.50':fm:'389.50'
write rec to orders, 'O7'
print 'written O6 and O7'
end
