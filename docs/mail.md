# Outgoing mail

WebMV can send mail through the mail system already running on the same machine. This page is the
`mail` library, stage 1: it builds the message and hands it over; the features that use it (sign-in
codes, notices, job reports, `SENDMAIL`) come later and are switched on by an administrator.

## What it does

- **Builds the message.** From, To, Cc, Subject, Date, Message-ID and MIME-Version headers; a
  plain-text body, and optionally a small HTML alternative (sent as `multipart/alternative`). All
  text is UTF-8. A non-ASCII display name or subject is sent as RFC 2047 encoded-words; a body is
  sent as 7bit when it is plain short ASCII, quoted-printable when it is mostly ASCII, and base64
  when it is mostly something else. Lines are CRLF and kept short.
- **Refuses bad input instead of fixing it.** A line break in any header value (subject, display
  name, address, Message-ID) is an error, never silently removed, so a name or subject taken from
  user input cannot add a header or a recipient. A malformed address is an error. An address with
  an international domain name is refused: give its `xn--` form. A message over the size limit (a
  setting you pass in) is refused before it is sent. At most 100 recipients (To, Cc and Bcc
  together).
- **Talks SMTP to the loopback only.** EHLO, MAIL FROM, RCPT TO for each recipient, DATA (with the
  dot-stuffing the protocol needs), QUIT. If one recipient is refused and another accepted, the
  message goes to the accepted ones and the refusal is reported. Every failure comes back as a
  distinct error that says whether it is temporary (a 4xx answer, a timeout, no mail system
  answering: try again later) or permanent (a 5xx answer, a refused address, too large: do not).
  There is a timeout on the connect and on each reply.
- **Fills text templates.** `{{name}}` placeholders are replaced from values you give. The HTML
  version escapes both the values and the template's own text, so a value can never add markup, and
  it contains no images, links or other remote content. `{{{{` writes a literal `{{`. A placeholder
  with no value is an error.

## What it never does

- It does not use TLS and does not run any program. The connection is plain SMTP to this machine
  only; the mail system makes the encrypted connection to the outside.
- It does not connect to anything that is not loopback: `127.0.0.1` (any `127.x`), `::1`, or a name
  that resolves only to loopback addresses. Anything else (including `::ffff:127.0.0.1`, a private
  address, a public name) is refused before a connection is made.
- It does not log or print a message body, and an error never contains one.
- It does not sign in to the mail system (no `AUTH`), and does not send attachments in this stage.
- It does not receive mail.

## Pointing it at your mail system

Install a mail system that accepts mail from this machine and relays it outward with its own
credentials, then give WebMV its address (`127.0.0.1`, port 25 or 587). Check that it listens on the
loopback only.

### Postfix

Relay through your provider's submission service (`/etc/postfix/main.cf`):

```
inet_interfaces = loopback-only
mydestination =
relayhost = [smtp.example.com]:587
smtp_tls_security_level = encrypt
smtp_sasl_auth_enable = yes
smtp_sasl_password_maps = hash:/etc/postfix/sasl_passwd
smtp_sasl_security_options = noanonymous
```

`/etc/postfix/sasl_passwd` holds `[smtp.example.com]:587 user:password`; run
`postmap /etc/postfix/sasl_passwd`, make the file readable by root only, then
`systemctl reload postfix`. WebMV submits to `127.0.0.1:25`.

### msmtp

msmtp is a sender, not a listener. Run it behind a small SMTP listener on the loopback (for example
`msmtpd`, which comes with msmtp) and keep the outside account in msmtp's own configuration
(`/etc/msmtprc`):

```
defaults
tls on
tls_trust_file /etc/ssl/certs/ca-certificates.crt

account default
host smtp.example.com
port 587
auth on
user user@example.com
passwordeval "cat /etc/msmtp-password"
from webmv@example.com
```

```
msmtpd --interface=127.0.0.1 --port=2525 --command='msmtp --read-envelope-from -f %F -- %T'
```

WebMV then submits to `127.0.0.1:2525`.

When nothing answers on the configured port, the error says so, and it is a temporary one.
