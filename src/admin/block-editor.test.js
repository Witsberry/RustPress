// Model tests for block-editor.js: `node src/admin/block-editor.test.js` (run by `cargo test`).
'use strict';
const assert = require('assert');
// RP_BLOCK_EDITOR_JS: the same tests on the minified copy (src/min_tests.rs).
const m = require(process.env.RP_BLOCK_EDITOR_JS || './block-editor.js');

// Content as Gutenberg saves it.
const GUTENBERG = `<!-- wp:paragraph {"className":"lead"} -->
<p class="lead">Hello <strong>world</strong> &amp; friends</p>
<!-- /wp:paragraph -->

<!-- wp:heading {"level":3,"textAlign":"center"} -->
<h3 class="wp-block-heading has-text-align-center">Sub</h3>
<!-- /wp:heading -->

<!-- wp:columns {"verticalAlignment":"center"} -->
<div class="wp-block-columns are-vertically-aligned-center"><!-- wp:column {"width":"33.33%"} -->
<div class="wp-block-column" style="flex-basis:33.33%"><!-- wp:image {"id":12,"sizeSlug":"large"} -->
<figure class="wp-block-image size-large"><img src="/a.jpg" alt="" class="wp-image-12"/></figure>
<!-- /wp:image --></div>
<!-- /wp:column -->

<!-- wp:column -->
<div class="wp-block-column"><!-- wp:list -->
<ul class="wp-block-list"><!-- wp:list-item -->
<li>One<!-- wp:list -->
<ul class="wp-block-list"><!-- wp:list-item -->
<li>Nested</li>
<!-- /wp:list-item --></ul>
<!-- /wp:list --></li>
<!-- /wp:list-item -->

<!-- wp:list-item -->
<li>Two</li>
<!-- /wp:list-item --></ul>
<!-- /wp:list --></div>
<!-- /wp:column --></div>
<!-- /wp:columns -->

<!-- wp:latest-posts {"postsToShow":3} /-->

<!-- wp:shop/card {"title":"A \\u003cb\\u003e \\u0026 \\u002d\\u002d x \\u0022q\\u0022"} /-->

<!-- wp:cover {"url":"/c.jpg","dimRatio":50,"layout":{"type":"constrained"}} -->
<div class="wp-block-cover"><span aria-hidden="true" class="wp-block-cover__background has-background-dim"></span><img class="wp-block-cover__image-background" alt="" src="/c.jpg" data-object-fit="cover"/><div class="wp-block-cover__inner-container"><!-- wp:paragraph {"align":"center"} -->
<p class="has-text-align-center">Over</p>
<!-- /wp:paragraph --></div></div>
<!-- /wp:cover -->`;

// 1. Unchanged content comes back byte for byte (also odd input).
const odd = [
  GUTENBERG,
  '',
  'Classic <em>post</em>\n\nSecond paragraph',
  'Intro text\n<!-- wp:paragraph -->\n<p>x</p>\n<!-- /wp:paragraph -->\ntrailing',
  '<!-- wp:paragraph -->\n<p>unclosed',
  'stray <!-- /wp:paragraph --> closer',
  '<!-- wp:paragraph {bad json} -->\n<p>x</p>\n<!-- /wp:paragraph -->',
  '  \n<!-- wp:separator -->\n<hr class="wp-block-separator"/>\n<!-- /wp:separator -->\n\n\n',
  '<!-- wp:html -->\n<script>alert(1)</script>\n<!-- /wp:html -->',
];
odd.forEach((src) => assert.strictEqual(m.serialize(m.parse(src)), src, 'round trip: ' + src.slice(0, 40)));

// 2. Regenerated (every block marked changed) Gutenberg markup is identical: same comments, attributes, nesting.
const regen = (src) => { const r = m.parse(src); const all = (n) => { n.raw = null; n.blocks.forEach(all); }; all(r); return m.serialize(r); };
assert.strictEqual(regen(GUTENBERG), GUTENBERG);

// 3. Structure.
const r = m.parse(GUTENBERG);
assert.deepStrictEqual(r.blocks.map((b) => b.name), ['core/paragraph', 'core/heading', 'core/columns', 'core/latest-posts', 'shop/card', 'core/cover']);
const cols = r.blocks[2];
assert.strictEqual(cols.blocks.length, 2);
const list = cols.blocks[1].blocks[0];
assert.strictEqual(list.blocks[0].blocks[0].name, 'core/list');
assert.strictEqual(r.blocks[4].attrs.title, 'A <b> & -- x "q"');
assert.strictEqual(m.parse('Classic\n\nmore').blocks[0].name, null);

// 4. Insert into an empty container, then remove: separators follow.
const empty = m.fromMarkup('<!-- wp:column -->\n<div class="wp-block-column"></div>\n<!-- /wp:column -->')[0];
const para = (t) => m.fromMarkup('<!-- wp:paragraph -->\n<p>' + t + '</p>\n<!-- /wp:paragraph -->')[0];
m.insert(empty, 0, para('a'));
assert.strictEqual(m.serialize(empty), '<!-- wp:column -->\n<div class="wp-block-column"><!-- wp:paragraph -->\n<p>a</p>\n<!-- /wp:paragraph --></div>\n<!-- /wp:column -->');
m.insert(empty, 1, para('b'));
m.insert(empty, 0, para('z'));
assert.strictEqual(m.serialize(empty).match(/<p>(\w)<\/p>/g).join(''), '<p>z</p><p>a</p><p>b</p>');
assert.ok(m.serialize(empty).includes('<!-- /wp:paragraph -->\n\n<!-- wp:paragraph -->'));
m.detach(empty.blocks[1]);
m.detach(empty.blocks[0]);
m.detach(empty.blocks[0]);
assert.strictEqual(m.serialize(empty), '<!-- wp:column -->\n<div class="wp-block-column"></div>\n<!-- /wp:column -->');

// 5. Root: blocks joined by a blank line; an edit to one block leaves the others' bytes alone.
const root = m.parse(GUTENBERG);
const p0 = root.blocks[0];
p0.inner = ['\n<p class="lead">Changed</p>\n'];
for (let x = p0; x; x = x.parent) x.raw = null;
const out = m.serialize(root);
assert.ok(out.startsWith('<!-- wp:paragraph {"className":"lead"} -->\n<p class="lead">Changed</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:heading'));
assert.strictEqual(out.slice(out.indexOf('<!-- wp:heading')), GUTENBERG.slice(GUTENBERG.indexOf('<!-- wp:heading')));
const fresh = m.parse('');
m.insert(fresh, 0, para('a'));
m.insert(fresh, 1, para('b'));
assert.strictEqual(m.serialize(fresh), '<!-- wp:paragraph -->\n<p>a</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:paragraph -->\n<p>b</p>\n<!-- /wp:paragraph -->');
m.detach(fresh.blocks[0]);
assert.strictEqual(m.serialize(fresh), '<!-- wp:paragraph -->\n<p>b</p>\n<!-- /wp:paragraph -->');

// 6. Attributes can't end the comment.
assert.strictEqual(m.attrText({ a: '--> <x> & "' }), ' {"a":"\\u002d\\u002d\\u003e \\u003cx\\u003e \\u0026 \\u0022"}');

// 7. Every block offered parses back to one block of that name.
m.CORE.forEach(([name, , , , , markup]) => {
  const b = m.fromMarkup(markup);
  assert.strictEqual(b.length, 1, name);
  assert.strictEqual(b[0].name, name);
  assert.strictEqual(m.serialize(b[0]), markup, name);
});

assert.strictEqual(m.tpl('core/quote'), m.CORE.find((c) => c[0] === 'core/quote')[5]);

// Blocks added to an empty quote go before its citation; an inline element with a matching class isn't a slot.
const q = m.fromMarkup('<!-- wp:quote -->\n<blockquote class="wp-block-quote"><cite>Me</cite></blockquote>\n<!-- /wp:quote -->')[0];
m.insert(q, 0, para('a'));
assert.ok(m.serialize(q).indexOf('<!-- wp:paragraph') < m.serialize(q).indexOf('<cite>'));
const li = m.fromMarkup('<!-- wp:list-item -->\n<li><a class="skip-to-content" href="#">a</a></li>\n<!-- /wp:list-item -->')[0];
m.insert(li, 0, m.fromMarkup('<!-- wp:list -->\n<ul class="wp-block-list"></ul>\n<!-- /wp:list -->')[0]);
assert.ok(/<\/a><!-- wp:list -->/.test(m.serialize(li)), m.serialize(li));
const cov = m.fromMarkup(m.tpl('core/cover'))[0];
cov.blocks.slice().forEach((b) => m.detach(b));
m.insert(cov, 0, para('c'));
assert.ok(/inner-container"><!-- wp:paragraph -->/.test(m.serialize(cov)));

// Pasted links: only web, mail, phone and relative addresses.
['https://a.b', '/x', '#top', 'page.html', 'mailto:a@b.c', 'tel:+1'].forEach((u) => assert.ok(m.safeHref(u), u));
['javascript:x', 'java\tscript:x', '\u0001javascript:x', ' JavaScript:x', 'data:text/html,x', 'vbscript:x', 'java\nscript:x'].forEach((u) => assert.ok(!m.safeHref(u), u));

// 8. Big posts parse fast (linear).
const big = Array.from({ length: 5000 }, (_, i) => '<!-- wp:paragraph -->\n<p>Para ' + i + '</p>\n<!-- /wp:paragraph -->').join('\n\n');
const t0 = Date.now();
const bp = m.parse(big);
assert.strictEqual(m.serialize(bp), big);
assert.ok(Date.now() - t0 < 1000, 'parse + serialize of 5000 blocks took ' + (Date.now() - t0) + ' ms');

console.log('block editor model: ok');
