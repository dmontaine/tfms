// Chapter 17, section 17.1: Load a few orders for the jobs to work on
write '20260401':fm:'OPEN':fm:'100.00' to orders, 'o1'
write '20260409':fm:'PAID':fm:'250.50' to orders, 'o2'
write '20260410':fm:'OPEN':fm:'75.25' to orders, 'o3'
write '20260412':fm:'PAID':fm:'20.00' to orders, 'o4'
write '20260502':fm:'OPEN':fm:'10.00' to orders, 'o5'
print 'loaded 5 orders'
end
