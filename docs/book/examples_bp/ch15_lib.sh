# Chapter 15: small helpers for the examples (run from the folder ch15, which holds data/ and the file token)

# start the server on the socket tfmd.sock and wait until it answers
start() {
  tfmd serve --data-dir data --socket tfmd.sock 2>serve.out &
  SERVER=$!
  until curl -s --unix-socket tfmd.sock http://localhost/health >/dev/null; do sleep 0.2; done
}

# stop the server
stop() { kill -TERM $SERVER; wait $SERVER; }

# one request with the token in the file "token", JSON bodies
a() { curl -s --unix-socket tfmd.sock -H "Authorization: Bearer $(cat token)" -H 'Content-Type: application/json' "$@"; echo; }
