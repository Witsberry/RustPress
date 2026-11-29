---
name: memory-safety
description: No memory leaks in plugins and themes. Load before writing or reviewing any plugin or theme code (PHP, JavaScript, Python, Rust, browser scripts).
---
# Memory safety: no leaks, ever

A leak in RustPress is worse than on a classic PHP host: PHP plugins are kept running between
requests, Node and Python plugins are long-running services, and theme scripts live as long as
the visitor's tab. Anything that grows per request, per event or per call and is never released
keeps growing until the plugin is restarted (the watchdog restarts services over the memory
limit and flags them on the Plugins screen) or the browser tab slows down.

## Rules for every language
- Every cache is bounded: a maximum number of entries plus eviction (LRU, or drop oldest) and,
  where data changes, a time limit. Never a plain map that only ever gets `set`.
- Nothing is accumulated per request in module, global or static state. Request data lives in
  request scope.
- Every timer, interval, listener, observer, subscription, stream, file handle, socket, database
  handle and child process that is opened is closed on every path, errors included.
- Large data is streamed or processed in chunks, not read whole into memory. Uploads and request
  bodies have a size limit.
- No retry or queue without a cap.
- Closures don't capture big objects they don't need (they keep them alive).

## PHP (kept running between requests)
- `static $x` and `$GLOBALS` survive across requests: never append to them per request. A static
  cache needs a size cap (`if (count($cache) > 500) array_shift($cache);`).
- `fclose()` every `fopen()`, `curl_close()` every handle, `unset()` large arrays after use in
  long loops, and use generators (`yield`) for big result sets.
- No growing arrays in `register_shutdown_function` callbacks or hook closures.
- Memory is capped at 128 MB per PHP process; hitting it fails the request.

## JavaScript: Node services
- Module-level `Map`, `Set`, arrays and objects are bounded (max size plus eviction) or keyed
  by something finite. Delete entries when done.
- `clearInterval`/`clearTimeout` for every timer that isn't meant to run forever; one interval
  per service, not one per request.
- Remove event listeners you add per request (`emitter.off`, `{ once: true }`), destroy
  streams on error (`stream.destroy()`, `pipeline()`), and always settle promises (timeouts on
  outgoing requests with `AbortSignal.timeout`).
- Limit request body size; never buffer unbounded input.
- The heap is capped at 256 MB per service.

## JavaScript: theme and front-end scripts
- Remove listeners added to `window`/`document` when the component goes away; prefer
  `{ passive: true }` and one delegated listener over one per element.
- `observer.disconnect()` for every `IntersectionObserver`, `MutationObserver` and
  `ResizeObserver`; `URL.revokeObjectURL()` for every `createObjectURL`.
- `clearInterval` sliders and carousels when hidden or removed; use `requestAnimationFrame`
  and stop it when idle.
- Don't keep references to removed DOM nodes in arrays or closures (detached nodes leak).
- Don't push into an array on every scroll, resize or input event.

## Python services
- `functools.lru_cache(maxsize=N)` with a real N, never `maxsize=None` or `@cache` on inputs
  that vary.
- Module-level lists and dicts are bounded; `with` for files and sockets; close database
  connections; set timeouts on outgoing requests.

## Rust / WebAssembly
- Each call gets a fresh instance capped at 64 MB, so memory can't build up between calls; still
  avoid `Box::leak`, `mem::forget` and growing `static` collections, and keep per-call work
  proportional to the input.

## Review checklist (QA Tester, Security Reviewer)
1. Run `check_project`: its leak findings (uncleared timers, unbounded module-level collections,
   static PHP arrays, unbounded `lru_cache`, observers never disconnected) are blockers.
2. Read every module-level/static/global variable: who adds to it, who removes from it, what
   bounds it. No answer means a leak.
3. Pair every open with a close, every add with a remove, every start with a stop, including
   error paths.
4. For long-running services, think through 1 million requests: does anything grow?
5. Report each leak as: file:line, what grows and why, the exact fix. A leak blocks the install.
