;; A complete RustPress plugin in WebAssembly text format. It needs no JSON parser: the core
;; always sends `{"kind":"...` first, so byte 9 of the request tells what is being asked.
(module
  (import "wp" "log" (func $log (param i32 i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))

  (data (i32.const 1024) "{\"result\":{\"actions\":[{\"hook\":\"wp_footer\",\"priority\":20}],\"shortcodes\":[\"wasm_hello\"]}}\00")
  (data (i32.const 2048) "{\"result\":\"<span class=\\\"wasm-hello\\\">Hello from WebAssembly! \f0\9f\a6\80</span>\"}\00")
  (data (i32.const 3072) "{\"output\":\"<p class=\\\"wasm-hello-footer\\\">This line comes from a WebAssembly plugin.</p>\"}\00")
  (data (i32.const 4096) "{\"result\":null}\00")

  (func $strlen (param $p i32) (result i32) (local $n i32)
    (block $done
      (loop $next
        (br_if $done (i32.eqz (i32.load8_u (i32.add (local.get $p) (local.get $n)))))
        (local.set $n (i32.add (local.get $n) (i32.const 1)))
        (br $next)))
    (local.get $n))

  ;; reply location as (ptr << 32) | len
  (func $pack (param $p i32) (result i64)
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $p)) (i64.const 32))
      (i64.extend_i32_u (call $strlen (local.get $p)))))

  (func (export "wp_alloc") (param $len i32) (result i32) (local $p i32) (local $need i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $len)))
    (local.set $need
      (i32.sub (i32.shr_u (i32.add (global.get $heap) (i32.const 65535)) (i32.const 16)) (memory.size)))
    (if (i32.gt_s (local.get $need) (i32.const 0))
      (then (drop (memory.grow (local.get $need)))))
    (local.get $p))

  (func (export "wp_call") (param $ptr i32) (param $len i32) (result i64) (local $k i32)
    (local.set $k (i32.load8_u (i32.add (local.get $ptr) (i32.const 9))))
    ;; "describe"
    (if (i32.eq (local.get $k) (i32.const 100)) (then (return (call $pack (i32.const 1024)))))
    ;; "shortcode"
    (if (i32.eq (local.get $k) (i32.const 115)) (then (return (call $pack (i32.const 2048)))))
    ;; "action" (not "activate": byte 13 is 'o')
    (if (i32.and
          (i32.eq (local.get $k) (i32.const 97))
          (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 13))) (i32.const 111)))
      (then (return (call $pack (i32.const 3072)))))
    (call $pack (i32.const 4096)))
)
