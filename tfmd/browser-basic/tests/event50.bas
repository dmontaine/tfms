* The order form: a quantity or a price changed.  It runs in the page; the server checks the order again when it is saved.
* The trial's 50-line event (browser-BASIC, 2 Dec 2026): five lines, a discount, a tax rule, messages, focus, a server event.
program order_changed
   subtotal = 0
   items = 0
   bad = 0
   for i = 1 to 5
      q = form_get('qty_' : i)
      p = form_get('price_' : i)
      if q = '' and p = '' then
         call form_set('line_' : i, '')
      else
         if q < 0 or p < 0 then
            call form_message('Line ' : i : ' has a negative number')
            call form_focus('qty_' : i)
            bad = bad + 1
         else
            line = q * p
            call form_set('line_' : i, format(line, decimals = 2))
            subtotal = subtotal + line
            items = items + q
         end if
      end if
   next i
   rate = 0
   begin case
      case subtotal >= 1000
         rate = 10
      case subtotal >= 500
         rate = 5
      case subtotal >= 100
         rate = 2
   end case
   discount = subtotal * rate / 100
   net = subtotal - discount
   region = form_get('region')
   tax = 0
   if region = 'EU' then
      tax = net * 20 / 100
   else
      if region = 'US' then
         tax = net * 8 / 100
      end if
   end if
   call form_set('subtotal', format(subtotal, decimals = 2))
   call form_set('discount', format(discount, decimals = 2))
   call form_set('tax', format(tax, decimals = 2))
   call form_set('total', format(net + tax, decimals = 2))
   call form_show('discount_note', rate > 0)
   call form_enable('submit', bad = 0 and items > 0)
   if rate > 0 then
      call form_message($'A discount of {rate}% applies to {items} items')
   end if
   if subtotal > 5000 then
      call form_server('credit_check', subtotal)
   end if
end
