* OPEN.ORDERS - list the open orders, oldest first, and say how many are old
* Chapter 18: an old program, as it was written for an SD / QM / Pick system.
PRECISION 2
COMMON /SHOP/ OLD.COUNT
OLD.COUNT = 0
DIM ROW(6)
OPEN 'ORDERS' TO ORDERS.F ELSE STOP 'NO ORDERS FILE'
EXECUTE 'SELECT ORDERS WHERE STATUS = "OPEN" BY ORDER.DATE'
CUTOFF = ICONV('04/05/2026', 'D4/')
LOOP
   READNEXT ID ELSE EXIT
   MATREAD ROW FROM ORDERS.F, ID ELSE CONTINUE
   IF ROW(2) < CUTOFF THEN OLD.COUNT = OLD.COUNT + 1
   LINES = DCOUNT(ROW(4), @VM)
   CRT ID 'L#6':OCONV(ROW(2), 'D2/') 'R#10':LINES 'R#4':' line(s)'
REPEAT
CRT OLD.COUNT:' open order(s) before ':OCONV(CUTOFF, 'D4/')
CRT 'Report run ':OCONV(@DATE, 'D4/'):' by ':@LOGNAME
END
