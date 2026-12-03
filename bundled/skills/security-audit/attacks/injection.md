# Injection (CWE-89, 78, 94, 1336, 113, 1236, 117)
Look for
- SQL strings built with request data, `$wpdb->query` with interpolation, ORDER BY / column / table names from input, LIKE without escaping `%` `_`.
- Shell or process calls with arguments from input (PHP `exec`, `shell_exec`, Python `subprocess` with `shell=True`, Node `child_process`).
- Dynamic code: `eval`, `new Function`, `include` of a variable path, `unserialize` / `pickle` / YAML load of input.
- Templates rendered from user-supplied template text (server-side template injection).
- Headers and emails: CR/LF in header values, `To`/`Subject` from input; log lines with raw newlines.
- CSV exports: cells starting with `=`, `+`, `-`, `@` (formula injection).
Core defends: `db_select`/`db_insert` and WP_Query args bind parameters; sandboxed JS has no processes or eval of host code; check_project flags SQL text and dynamic code.
Prove: read each sink; send `'`, `"`, `--`, `$(id)`, `{{7*7}}`, `%0d%0a`, `=1+1` through call_route or a form and look for errors, changed results or evaluated output.
Severity: code or command execution: critical; SQL read/write: critical/high; header/CSV/log: medium/low.
