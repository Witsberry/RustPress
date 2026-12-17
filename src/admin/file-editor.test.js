// Formatter tests for file-editor.js: `node src/admin/file-editor.test.js` (run by `cargo test`,
// on the source and on the minified copy: RP_FILE_EDITOR_JS).
'use strict';
const assert = require('assert');
const f = require(process.env.RP_FILE_EDITOR_JS || './file-editor.js');

// JSON: re-indented, values exactly as written.
assert.strictEqual(f.json('{"a":1,"b":[1,2,{}],"c":{"d":"x"}}', '  '), '{\n  "a": 1,\n  "b": [\n    1,\n    2,\n    {}\n  ],\n  "c": {\n    "d": "x"\n  }\n}\n');
assert.strictEqual(f.json('{"big":12345678901234567890123,"f":1.50}', '  '), '{\n  "big": 12345678901234567890123,\n  "f": 1.50\n}\n', 'numbers are not rounded');
assert.strictEqual(f.json('{"a":1,"a":2}', '  '), '{\n  "a": 1,\n  "a": 2\n}\n', 'duplicate keys are kept');
assert.strictEqual(f.json('{"s":"a, b: {c} [d] \\" e"}', '\t'), '{\n\t"s": "a, b: {c} [d] \\" e"\n}\n', 'strings are untouched');
assert.strictEqual(f.json('{"a":', '  '), null, 'invalid JSON is left alone');
assert.strictEqual(f.json('[ ]', '  '), '[]\n');

// CSS: one declaration per line, values and strings as written.
assert.strictEqual(f.css('a{color:red;background:blue}', '  '), 'a {\n  color: red;\n  background: blue\n}\n');
const css = f.css('@import url(x.css);\n.a , .b{content:"a;b{c}";background:url(data:image/png;base64,AA==) no-repeat}/* keep ; { } */\n@media (max-width:600px){.c:hover{margin:0 auto}}', '  ');
assert.ok(css.includes('content: "a;b{c}";'), css);
assert.ok(css.includes('background: url(data:image/png;base64,AA==) no-repeat'), css);
assert.ok(css.includes('/* keep ; { } */'), css);
assert.ok(css.includes('@media (max-width:600px) {\n  .c:hover {\n    margin: 0 auto\n  }\n}'), css);
assert.ok(css.includes('.a, .b {'), css);
assert.ok(css.startsWith('@import url(x.css);\n'), css);
// A descendant pseudo-class keeps its space; formatting twice changes nothing.
assert.ok(f.css('a :hover{x:y}', '  ').startsWith('a :hover {'), 'selector spaces matter');
const once = f.css(css, '  ');
assert.strictEqual(f.css(once, '  '), once, 'idempotent');

// Other files: trailing spaces only, one final newline.
assert.strictEqual(f.trim('a  \nb\t\n\n\n'), 'a\nb\n');
assert.strictEqual(f.trim(''), '');
console.log('file-editor formatter tests passed');
