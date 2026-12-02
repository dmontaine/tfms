Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Editors: the WebMV BASIC language server

`wmv-basic-lsp` is a language server for WebMV BASIC (the Language Server Protocol, over standard input and output). An editor that
speaks the protocol checks a program as you type it, with the same checker as `wmv basic check` and `lint`: the same codes, the same
messages, the same fixes. It reads no database and writes nothing to disk.

```
wmv-basic-lsp          # speaks LSP on stdin / stdout; the editor starts it
```

## What it does

| You get | How |
|---|---|
| **Problems as you type** | every error, warning and lint finding of `basic check` and `basic lint`, with its code (`B0111`), a range, the message and a `help:` line |
| **Quick fixes** | each finding that has a machine fix offers it as an edit (the same edits `wmv basic check --format json` gives); "fix all" applies what `lint --fix` would |
| **Hover** | on a statement or function: its signature, one line and an example; on a removed form: what replaces it; on a finding or a code such as `B0111`: the explanation `wmv basic explain` prints; on a routine, constant or enum member: what it is |
| **Completion** | statements and functions that run (never a removed form, never one that stops with `sys.feature.not_yet_available`), keywords, `@` variables, `$` directives, and the names in the file: variables, local routines, constants, `enum.MEMBER`; after `call`, the local routines and the programs of the project |
| **Outline** | local subroutines and functions, enums with their members, constants, classes |
| **Format document** | the same layout as `wmv basic fmt`; a file that does not parse is left alone |

Lint findings (`B2xxx`) are shown as information; start the server with the initialization option `{"lint": false}` to see compile
errors and warnings only.

## The project

The workspace folder that holds a `programs/` folder is the project root (a file opened with no workspace folder finds it by walking
up from the file). `CALL name(...)` is checked against the programs in `programs/`, as `wmv basic check --project` does: argument
counts, named arguments, defaults and `BYREF`. Unsaved edits of the programs you have open count, so a change to a subroutine's
parameters is seen in its callers at once (the callers are re-checked when you save).

## VS Code

VS Code has no built-in way to start an arbitrary language server: a "generic LSP client" extension does it. The settings differ from
extension to extension; the pieces every one of them needs are the command, the file pattern and the language id. A typical form:

```json
{
  "files.associations": { "*.bas": "wmv-basic" },
  "genericLsp.servers": [
    {
      "name": "WebMV BASIC",
      "command": "wmv-basic-lsp",
      "args": [],
      "languages": ["wmv-basic"],
      "initializationOptions": { "lint": true }
    }
  ]
}
```

(`genericLsp.servers` is a stand-in: use the setting name your extension documents.) This has not been tried in VS Code; the protocol
side is tested with scripted sessions (`cargo test -p basic-lsp`).

## Neovim

Neovim 0.10 or later, in `init.lua`:

```lua
vim.filetype.add({ extension = { bas = "wmvbasic" } })

vim.api.nvim_create_autocmd("FileType", {
  pattern = "wmvbasic",
  callback = function(args)
    vim.lsp.start({
      name = "wmv-basic-lsp",
      cmd = { "wmv-basic-lsp" },
      root_dir = vim.fs.root(args.buf, { "programs" }),
      init_options = { lint = true },
    })
  end,
})
```

Then `vim.diagnostic.open_float()` shows a finding, `vim.lsp.buf.code_action()` offers its fix, `K` is the hover and `<C-x><C-o>`
completes.

## Emacs (eglot)

Emacs 29 or later:

```elisp
(define-derived-mode wmv-basic-mode prog-mode "WebMV BASIC")
(add-to-list 'auto-mode-alist '("\\.bas\\'" . wmv-basic-mode))
(with-eval-after-load 'eglot
  (add-to-list 'eglot-server-programs '(wmv-basic-mode . ("wmv-basic-lsp"))))
(add-hook 'wmv-basic-mode-hook #'eglot-ensure)
```

`M-x eglot-code-actions` applies a fix, `M-x eglot-format-buffer` formats, `M-.` is not offered (there is no go-to-definition yet).

## What goes over the wire

The messages below are from a real run: `wmv-basic-lsp` fed a session on standard input (here shown without the
`Content-Length: N` header line that precedes each one). The program is `total = 1` and `print totl`, with a typo.

The client starts the session:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}
```

and the server answers with what it offers:

```json
{"jsonrpc":"2.0","id":1,"result":{"capabilities":{"textDocumentSync":{"openClose":true,"change":2,"save":{"includeText":false}},"hoverProvider":true,"completionProvider":{"triggerCharacters":[".","@","$"],"resolveProvider":false},"codeActionProvider":{"codeActionKinds":["quickfix","source.fixAll"]},"documentSymbolProvider":true,"documentFormattingProvider":true},"serverInfo":{"name":"wmv-basic-lsp","version":"0.1.0"}}}
```

Opening the file (`textDocument/didOpen`) is answered with the findings (`publishDiagnostics`), here for the typo. Columns count
UTF-16 code units, as the protocol says; `severity` 1 is an error, 2 a warning, 3 information:

```json
{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{"uri":"file:///work/shop/programs/total.bas","version":1,"diagnostics":[
 {"range":{"start":{"line":1,"character":6},"end":{"line":1,"character":10}},"severity":1,"code":"B0111",
  "codeDescription":{"href":"wmv-explain:B0111"},"source":"wmv-basic",
  "message":"TOTL is read but never assigned (did you mean TOTAL?)\nhelp: replace TOTL by TOTAL",
  "data":{"explain":"wmv basic explain B0111","fix":true}}]}}
```

(The real answer also lists the warning `B0150` of this two-line file.) `data.explain` is the command that prints the
long explanation; `codeDescription.href` is `wmv-explain:CODE`, a name for the explanation rather than a web page (an editor that
cannot open it shows the code without a link). The explanation itself is one hover away, or a `wmv/explain` request away:
`{"method":"wmv/explain","params":{"code":"B0111"}}` answers `{"text": "..."}`, the text of `wmv basic explain B0111`.

A code action over the finding returns the fix as a workspace edit:

```json
{"jsonrpc":"2.0","id":2,"result":[{"title":"replace TOTL by TOTAL","kind":"quickfix","isPreferred":true,
 "diagnostics":[ ...the finding... ],
 "edit":{"changes":{"file:///work/shop/programs/total.bas":[
   {"range":{"start":{"line":1,"character":6},"end":{"line":1,"character":10}},"newText":"total"}]}}}]}
```

Hover on `print` (line 1, character 2) answers markdown, with the range of the word:

```json
{"jsonrpc":"2.0","id":3,"result":{"contents":{"kind":"markdown","value":"**print** - statement\n\n```wmv-basic\nprint item [: item ...]\n```\n\nWrites the items, then a line end; a trailing `:` keeps the cursor on the line.\n\nExample:\n\n```wmv-basic\ntotal = 3\nprint 'total ':total\n```\n\nCategory: output. Keywords: on."},"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":5}}}}
```

Completion after `pri` (line 1, character 3) lists the statements that run; each item replaces the word being typed:

```json
{"jsonrpc":"2.0","id":4,"result":[
 {"label":"print","kind":14,"detail":"print item [: item ...]","sortText":"2print","textEdit":{"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":3}},"newText":"print"}},
 {"label":"private","kind":14,"detail":"declarations","sortText":"2private","textEdit":{"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":3}},"newText":"private"}}]}
```

A request the server does not know gets the protocol's error, and the session goes on:

```json
{"jsonrpc":"2.0","id":5,"error":{"code":-32601,"message":"method not found: nonsense"}}
```

The other errors are the standard ones: `-32700` for text that is not JSON, `-32600` for a message that is not a request (or a bad
`Content-Length` header), `-32602` for parameters of the wrong shape (a document that was never opened, no position), `-32002` for a
request before `initialize`. A defect inside the server while it handles a request is answered with `-32603`; the server does not stop.

The session ends with `shutdown` (answered `null`) and `exit`; the process exit code is 0 after a `shutdown`, 1 otherwise.

## Not there yet

Go to definition, rename, find references, range formatting and signature help are not offered; the checker's catalog checks
(`REC<FILE::FIELD>`) need an exported catalog, which the server does not load.
