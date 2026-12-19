---
name: memory-safety
description: Leak rules per language and the leak review, for plugin and theme code.
---
# Memory safety

The watchdog restarts services over their memory limit (flagged on the Plugins screen); theme scripts live as long as the tab.

## Every language
- Caches: max entries + eviction (LRU or drop oldest), plus a time limit where data changes. Never a map that only gets `set`.
- Every timer, interval, listener, observer, subscription, stream, file, socket, database handle and child process closed on every path, errors included.
- Large data streamed or chunked; uploads and request bodies size-limited.
- Retries and queues capped. Closures don't capture big objects they don't need.

## PHP (128 MB per process; hitting it fails the request)
- `static $x` and `$GLOBALS` survive requests: never append per request; cap static caches (`if (count($cache) > 500) array_shift($cache);`).
- `fclose()`/`curl_close()` every handle, `unset()` large arrays in long loops, `yield` big result sets.
- No growing arrays in `register_shutdown_function` callbacks or hook closures.

## Node (256 MB heap per service)
- Module-level `Map`, `Set`, arrays, objects: bounded or finitely keyed; delete entries when done.
- `clearInterval`/`clearTimeout` every non-permanent timer; one interval per service, not per request.
- Per-request listeners removed (`emitter.off`, `{ once: true }`); streams destroyed on error (`stream.destroy()`, `pipeline()`); promises settle (`AbortSignal.timeout` on outgoing requests); no unbounded buffering.

## Browser scripts
- Remove `window`/`document` listeners with the component; one delegated `{ passive: true }` listener, not one per element.
- `disconnect()` every `IntersectionObserver`, `MutationObserver`, `ResizeObserver`; `URL.revokeObjectURL()` every `createObjectURL`.
- `clearInterval` sliders and carousels when hidden or removed; stop `requestAnimationFrame` when idle.
- No references to removed DOM nodes; no pushing into arrays on every scroll, resize or input event.

## Sandboxed JavaScript
A loaded copy serves up to 100 calls (or 32 MB) before it is dropped: module-level variables carry over between calls and visitors. Bounded caches only, never one visitor's data.

## Python
- `functools.lru_cache(maxsize=N)` with a real N, never `maxsize=None` or `@cache` on varying inputs.
- Module-level lists and dicts bounded; `with` for files and sockets; close DB connections; outgoing timeouts.

## Rust / WebAssembly
Rust plugins: a fresh 64 MB-capped instance per call, so nothing builds up; still no `Box::leak`, `mem::forget`, growing `static` collections; per-call work proportional to input.

## Review (QA Tester, Security Reviewer)
1. `check_project` leak findings block (uncleared timers, unbounded module-level collections, static PHP arrays, unbounded `lru_cache`, undisconnected observers).
2. Each module-level/static/global variable: who adds, who removes, what bounds it? No answer = leak.
3. Every open/add/start paired with close/remove/stop, error paths too; services: does anything grow after 1 million requests?
4. Report: file:line, what grows and why, exact fix. A leak blocks the install.
