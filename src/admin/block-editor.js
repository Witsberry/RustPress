// RustPress block editor. Edits WordPress block markup (<!-- wp:name {attrs} -->…<!-- /wp:name -->) in
// place: each block's saved HTML is shown in a canvas styled by the theme and edited there. A block
// the editor didn't change is written back byte for byte, so content made in Gutenberg survives.
(function () {
  'use strict';

  // ------------------------------------------------------------------ model
  // node: {id, name ('core/paragraph'; null = freeform HTML; 'root'), attrs, inner: [string | null],
  //        blocks: [node], raw: original text or null once changed, parent}
  // `inner` is WordPress's innerContent: text with null where each inner block goes.
  const TOKEN = /<!--\s+(\/)?wp:([a-z][a-z0-9_-]*\/)?([a-z][a-z0-9_-]*)\s+(\{(?:[^-]|-[^-]|--[^>])*?\}\s+)?(\/)?-->/g;
  let seq = 0;
  const mk = (name, attrs, inner) => ({ id: ++seq, name, attrs: attrs || {}, inner: inner || [], blocks: [], raw: null, parent: null });
  const attach = (p, n) => { n.parent = p; p.blocks.push(n); p.inner.push(null); };

  function parse(src) {
    src = String(src || '');
    const root = mk('root');
    const stack = [{ n: root, start: 0 }];
    const top = () => stack[stack.length - 1].n;
    const text = (t) => { if (t) top().inner.push(t); };
    let last = 0, m;
    TOKEN.lastIndex = 0;
    while ((m = TOKEN.exec(src))) {
      text(src.slice(last, m.index));
      last = TOKEN.lastIndex;
      if (m[1]) {
        if (stack.length > 1) { const f = stack.pop(); f.n.raw = src.slice(f.start, last); attach(top(), f.n); } else text(m[0]);
        continue;
      }
      let attrs = {};
      if (m[4]) { try { attrs = JSON.parse(m[4]); } catch (_) { attrs = {}; } }
      if (!attrs || typeof attrs !== 'object' || Array.isArray(attrs)) attrs = {};
      const n = mk((m[2] || 'core/') + m[3], attrs);
      if (m[5]) { n.raw = m[0]; attach(top(), n); } else stack.push({ n, start: m.index });
    }
    text(src.slice(last));
    while (stack.length > 1) { const f = stack.pop(); f.n.raw = src.slice(f.start); attach(top(), f.n); }
    // Text between top-level blocks that isn't blank is a freeform (classic) block of its own.
    const inner = [], blocks = [];
    let bi = 0;
    for (const piece of root.inner) {
      if (piece === null) { inner.push(null); blocks.push(root.blocks[bi++]); } else if (!piece.trim()) inner.push(piece);
      else {
        const lead = piece.match(/^\s*/)[0], trail = piece.match(/\s*$/)[0];
        const body = piece.slice(lead.length, piece.length - trail.length);
        const f = mk(null, {}, [body]);
        f.raw = body; f.parent = root;
        if (lead) inner.push(lead);
        inner.push(null); blocks.push(f);
        if (trail) inner.push(trail);
      }
    }
    root.inner = inner; root.blocks = blocks;
    return root;
  }

  // Attributes as WordPress writes them: nothing in them can end the comment.
  function attrText(a) {
    if (!a || !Object.keys(a).length) return '';
    return ' ' + JSON.stringify(a).replace(/--/g, '\\u002d\\u002d').replace(/</g, '\\u003c').replace(/>/g, '\\u003e').replace(/&/g, '\\u0026').replace(/\\"/g, '\\u0022');
  }

  function serialize(n) {
    if (n.raw !== null) return n.raw;
    if (n.name === null) return n.inner.join('');
    let i = 0;
    const body = n.inner.map((s) => (s === null ? serialize(n.blocks[i++]) : s)).join('');
    if (n.name === 'root') return body;
    const nm = n.name.startsWith('core/') ? n.name.slice(5) : n.name;
    return n.inner.length ? '<!-- wp:' + nm + attrText(n.attrs) + ' -->' + body + '<!-- /wp:' + nm + ' -->' : '<!-- wp:' + nm + attrText(n.attrs) + ' /-->';
  }

  const touch = (n) => { for (let x = n; x; x = x.parent) x.raw = null; };
  const slotAt = (p, k) => { let c = 0; for (let i = 0; i < p.inner.length; i++) if (p.inner[i] === null && c++ === k) return i; return -1; };

  // An empty container's text gets a place for blocks: inside its inner wrapper, else before its last
  // closing tag ('<ul class="wp-block-list"></ul>' → '<ul class="wp-block-list">', null, '</ul>').
  function openSlot(p) {
    const s = p.inner.join('');
    let at = s.length;
    const inner = /<div[^>]*class="[^"]*\b(?:wp-block-cover__inner-container|wp-block-group__inner-container|wp-block-media-text__content)\b[^"]*"[^>]*>/i.exec(s);
    const cite = p.name === 'core/quote' ? s.search(/<cite[\s>]/i) : -1;
    if (inner) at = inner.index + inner[0].length;
    else if (cite >= 0) at = cite;
    else if (p.name !== 'root') { const c = s.lastIndexOf('</'); if (c >= 0) at = c; }
    p.inner = [s.slice(0, at), null, s.slice(at)].filter((x) => x !== '');
    return p.inner.indexOf(null);
  }

  function insert(p, k, n) {
    if (n.parent) detach(n);
    k = Math.max(0, Math.min(k, p.blocks.length));
    if (!p.blocks.length) {
      const i = openSlot(p);
      p.inner.splice(i, 1, null);
      if (p.name === 'root' && i > 0 && !/\n\n$/.test(p.inner[i - 1] || '')) p.inner.splice(i, 0, '\n\n');
    } else if (k < p.blocks.length) p.inner.splice(slotAt(p, k), 0, null, '\n\n');
    else p.inner.splice(slotAt(p, k - 1) + 1, 0, '\n\n', null);
    p.blocks.splice(k, 0, n);
    n.parent = p;
    touch(p);
    return n;
  }

  function detach(n) {
    const p = n.parent;
    if (!p) return;
    const k = p.blocks.indexOf(n), i = slotAt(p, k);
    p.blocks.splice(k, 1);
    p.inner.splice(i, 1);
    const blank = (x) => typeof x === 'string' && !x.trim();
    // Drop the separator it leaves behind (between two blocks, or at the edge of the root).
    if (blank(p.inner[i - 1]) && (p.inner[i - 2] === null || (p.name === 'root' && i - 1 === 0))) p.inner.splice(i - 1, 1);
    else if (blank(p.inner[i]) && (p.inner[i + 1] === null || (p.name === 'root' && i === p.inner.length - 1))) p.inner.splice(i, 1);
    n.parent = null;
    touch(p);
  }

  // Links kept from pasted HTML: web, mail, phone and relative addresses only. Browsers ignore
  // tabs, newlines and control characters in a scheme ("java\tscript:"), so they go first.
  const safeHref = (v) => { const t = String(v).replace(/[\u0000-\u0020\u007f-\u009f]/g, ''); return !/^[a-z][a-z0-9+.-]*:/i.test(t) || /^(https?|mailto|tel):/i.test(t); };
  const fromMarkup = (markup) => { const r = parse(markup); r.blocks.forEach((b) => { b.parent = null; }); return r.blocks; };
  const copyOf = (n) => fromMarkup(serialize(n))[0];
  const walk = (n, f) => { n.blocks.forEach((c) => { f(c); walk(c, f); }); };

  // ------------------------------------------------------------------ block catalogue
  // [name, title, category, icon, keywords, markup of a new one]
  const P = (inner) => '<!-- wp:paragraph -->\n<p>' + (inner || '') + '</p>\n<!-- /wp:paragraph -->';
  const CORE = [
    ['core/paragraph', 'Paragraph', 'text', 'pilcrow', 'text', P()],
    ['core/heading', 'Heading', 'text', 'heading', 'title h2 h3', '<!-- wp:heading -->\n<h2 class="wp-block-heading"></h2>\n<!-- /wp:heading -->'],
    ['core/list', 'List', 'text', 'list', 'bullet numbered ul ol', '<!-- wp:list -->\n<ul class="wp-block-list"><!-- wp:list-item -->\n<li></li>\n<!-- /wp:list-item --></ul>\n<!-- /wp:list -->'],
    ['core/quote', 'Quote', 'text', 'quote', 'blockquote cite', '<!-- wp:quote -->\n<blockquote class="wp-block-quote">' + P() + '</blockquote>\n<!-- /wp:quote -->'],
    ['core/pullquote', 'Pullquote', 'text', 'text-quote', 'quote highlight', '<!-- wp:pullquote -->\n<figure class="wp-block-pullquote"><blockquote><p></p></blockquote></figure>\n<!-- /wp:pullquote -->'],
    ['core/code', 'Code', 'text', 'code', 'snippet program', '<!-- wp:code -->\n<pre class="wp-block-code"><code></code></pre>\n<!-- /wp:code -->'],
    ['core/preformatted', 'Preformatted', 'text', 'type', 'monospace pre', '<!-- wp:preformatted -->\n<pre class="wp-block-preformatted"></pre>\n<!-- /wp:preformatted -->'],
    ['core/table', 'Table', 'text', 'table', 'rows columns grid', '<!-- wp:table -->\n<figure class="wp-block-table"><table class="has-fixed-layout"><tbody><tr><td></td><td></td></tr><tr><td></td><td></td></tr></tbody></table></figure>\n<!-- /wp:table -->'],
    ['core/details', 'Details', 'text', 'chevrons-down-up', 'accordion faq toggle summary', '<!-- wp:details -->\n<details class="wp-block-details"><summary></summary>' + P() + '</details>\n<!-- /wp:details -->'],
    ['core/image', 'Image', 'media', 'image', 'photo picture', '<!-- wp:image {"sizeSlug":"large","linkDestination":"none"} -->\n<figure class="wp-block-image size-large"><img src="" alt=""/></figure>\n<!-- /wp:image -->'],
    ['core/cover', 'Cover', 'media', 'image-play', 'hero banner background', '<!-- wp:cover {"dimRatio":50,"minHeight":360,"minHeightUnit":"px","layout":{"type":"constrained"}} -->\n<div class="wp-block-cover" style="min-height:360px"><span aria-hidden="true" class="wp-block-cover__background has-background-dim"></span><div class="wp-block-cover__inner-container">' + '<!-- wp:heading {"textAlign":"center"} -->\n<h2 class="wp-block-heading has-text-align-center"></h2>\n<!-- /wp:heading -->' + '</div></div>\n<!-- /wp:cover -->'],
    ['core/embed', 'Embed', 'media', 'video', 'youtube vimeo video tweet url', '<!-- wp:embed {"url":""} -->\n<figure class="wp-block-embed"><div class="wp-block-embed__wrapper">\n\n</div></figure>\n<!-- /wp:embed -->'],
    ['core/group', 'Group', 'design', 'square-dashed', 'container section wrapper box', '<!-- wp:group {"layout":{"type":"constrained"}} -->\n<div class="wp-block-group">' + P() + '</div>\n<!-- /wp:group -->'],
    ['core/group', 'Row', 'design', 'columns-3', 'horizontal flex inline', '<!-- wp:group {"layout":{"type":"flex","flexWrap":"nowrap"}} -->\n<div class="wp-block-group">' + P() + '</div>\n<!-- /wp:group -->'],
    ['core/group', 'Stack', 'design', 'rows-3', 'vertical flex', '<!-- wp:group {"layout":{"type":"flex","orientation":"vertical"}} -->\n<div class="wp-block-group">' + P() + '</div>\n<!-- /wp:group -->'],
    ['core/columns', 'Columns', 'design', 'columns-2', 'layout grid side by side', '<!-- wp:columns -->\n<div class="wp-block-columns"><!-- wp:column -->\n<div class="wp-block-column">' + P() + '</div>\n<!-- /wp:column -->\n\n<!-- wp:column -->\n<div class="wp-block-column">' + P() + '</div>\n<!-- /wp:column --></div>\n<!-- /wp:columns -->'],
    ['core/buttons', 'Buttons', 'design', 'mouse-pointer-click', 'button link call to action cta', '<!-- wp:buttons -->\n<div class="wp-block-buttons"><!-- wp:button -->\n<div class="wp-block-button"><a class="wp-block-button__link wp-element-button"></a></div>\n<!-- /wp:button --></div>\n<!-- /wp:buttons -->'],
    ['core/separator', 'Separator', 'design', 'minus', 'divider hr line', '<!-- wp:separator -->\n<hr class="wp-block-separator has-alpha-channel-opacity"/>\n<!-- /wp:separator -->'],
    ['core/spacer', 'Spacer', 'design', 'move-vertical', 'space gap', '<!-- wp:spacer -->\n<div style="height:60px" aria-hidden="true" class="wp-block-spacer"></div>\n<!-- /wp:spacer -->'],
    ['core/more', 'More', 'design', 'scissors', 'read more excerpt', '<!-- wp:more -->\n<!--more-->\n<!-- /wp:more -->'],
    ['core/html', 'Custom HTML', 'widgets', 'file-code', 'html embed code', '<!-- wp:html -->\n\n<!-- /wp:html -->'],
    ['core/shortcode', 'Shortcode', 'widgets', 'brackets', 'shortcode', '<!-- wp:shortcode -->\n\n<!-- /wp:shortcode -->'],
    ['core/latest-posts', 'Latest Posts', 'widgets', 'newspaper', 'recent posts blog', '<!-- wp:latest-posts /-->'],
    ['core/latest-comments', 'Latest Comments', 'widgets', 'message-square', 'recent comments', '<!-- wp:latest-comments /-->'],
    ['core/categories', 'Categories', 'widgets', 'folder', 'category list', '<!-- wp:categories /-->'],
    ['core/archives', 'Archives', 'widgets', 'archive', 'monthly archive', '<!-- wp:archives /-->'],
    ['core/tag-cloud', 'Tag Cloud', 'widgets', 'tags', 'tags', '<!-- wp:tag-cloud /-->'],
    ['core/search', 'Search', 'widgets', 'search', 'search form', '<!-- wp:search {"label":"Search","buttonText":"Search"} /-->'],
    ['core/navigation', 'Navigation', 'theme', 'menu', 'menu links', '<!-- wp:navigation /-->'],
    ['core/site-title', 'Site Title', 'theme', 'type', 'name', '<!-- wp:site-title /-->'],
    ['core/site-tagline', 'Site Tagline', 'theme', 'text', 'description', '<!-- wp:site-tagline /-->'],
  ];
  const tpl = (name) => CORE.find((c) => c[0] === name)[5];
  const CATS = { text: 'Text', media: 'Media', design: 'Design', widgets: 'Widgets', theme: 'Theme', plugins: 'From plugins', sections: 'Sections' };
  const TITLES = {
    'core/list-item': 'List item', 'core/column': 'Column', 'core/button': 'Button', 'core/gallery': 'Gallery', 'core/media-text': 'Media & Text', 'core/verse': 'Verse',
    'core/audio': 'Audio', 'core/video': 'Video', 'core/file': 'File', 'core/freeform': 'Classic', 'core/block': 'Synced pattern', 'core/social-links': 'Social Icons', 'core/nextpage': 'Page Break',
  };
  CORE.forEach((c) => { if (!TITLES[c[0]]) TITLES[c[0]] = c[1]; });

  // Where the text of a block is typed: '' = the block's own element; otherwise a selector inside it.
  const RICH = {
    'core/paragraph': '', 'core/heading': '', 'core/list-item': '', 'core/preformatted': '', 'core/verse': '', 'core/code': 'code', 'core/quote': 'cite',
    'core/pullquote': 'p, cite', 'core/button': '.wp-block-button__link', 'core/image': 'figcaption', 'core/table': 'td, th, figcaption', 'core/details': 'summary',
    'core/embed': 'figcaption', 'core/video': 'figcaption', 'core/audio': 'figcaption', 'core/gallery': 'figcaption.blocks-gallery-caption', 'core/file': 'a:not(.wp-block-file__button)',
  };
  // Blocks whose text splits on Enter and joins on Backspace.
  const FLOW = ['core/paragraph', 'core/heading', 'core/list-item', 'core/preformatted', 'core/verse'];
  const SOURCE = ['core/html', 'core/shortcode']; // edited as source text
  const PLACEHOLDER = { 'core/paragraph': 'Type / to choose a block', 'core/heading': 'Heading', 'core/list-item': 'List', 'core/button': 'Add text…', 'core/code': 'Write code…', 'core/preformatted': 'Write preformatted text…', 'core/quote': 'Add citation', 'core/details': 'Write summary', 'core/pullquote': 'Add quote' };
  // Text alignment attribute (paragraph uses its historic `align`).
  const ALIGN_ATTR = { 'core/paragraph': 'align', 'core/heading': 'textAlign', 'core/quote': 'textAlign', 'core/pullquote': 'textAlign', 'core/verse': 'textAlign', 'core/post-title': 'textAlign' };
  const WIDE = ['core/image', 'core/cover', 'core/group', 'core/columns', 'core/table', 'core/gallery', 'core/embed', 'core/media-text', 'core/pullquote', 'core/separator', 'core/buttons', 'core/latest-posts', 'core/video'];
  const COLOR = ['core/paragraph', 'core/heading', 'core/list', 'core/quote', 'core/pullquote', 'core/group', 'core/columns', 'core/column', 'core/button', 'core/details', 'core/preformatted', 'core/code', 'core/table', 'core/verse', 'core/media-text', 'core/separator'];
  const SPACING = ['core/group', 'core/columns', 'core/column', 'core/cover', 'core/button', 'core/paragraph', 'core/heading', 'core/quote', 'core/pullquote', 'core/details', 'core/media-text'];

  const model = { parse, serialize, insert, detach, fromMarkup, copyOf, attrText, CORE, tpl, safeHref };
  if (typeof module === 'object' && module.exports) { module.exports = model; return; }
  if (typeof document === 'undefined') return;

  // ------------------------------------------------------------------ editor
  const $ = (sel, el) => (el || document).querySelector(sel);
  const h = (tag, props, kids) => {
    const el = document.createElement(tag);
    if (props) for (const k in props) { const v = props[k]; if (v === undefined || v === null || v === false) continue; if (k.startsWith('on')) el.addEventListener(k.slice(2), v); else if (k === 'html') el.innerHTML = v; else if (k === 'text') el.textContent = v; else el.setAttribute(k, v === true ? '' : v); }
    (kids || []).forEach((c) => c !== null && c !== undefined && c !== false && el.append(c));
    return el;
  };
  const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  const isMac = /Mac|iPhone|iPad/.test(navigator.platform || '');
  const mod = (e) => (isMac ? e.metaKey : e.ctrlKey);

  function start() {
    const mount = document.getElementById('rp-be');
    const ta = document.getElementById('content');
    if (!mount || !ta) return;
    let cfg = {};
    try { cfg = JSON.parse((document.getElementById('rp-be-config') || {}).textContent || '{}'); } catch (_) { cfg = {}; }
    const admin = window.rpAdmin || {};
    const icons = cfg.icons || {};
    const icon = (n) => icons[n] || icons.square || '';
    const pluginTypes = {};
    (cfg.types || []).forEach((t) => {
      t.fields.forEach((f) => { f.choices = (f.options || []).map((o) => (o !== null && typeof o === 'object') ? { value: String(o.value), label: String(o.label || o.value) } : { value: String(o), label: String(o) }); });
      pluginTypes[t.name] = t;
      TITLES[t.name] = t.title;
    });
    const catalogue = CORE.map(([name, title, cat, ic, kw, markup]) => ({ name, title, cat, icon: icon(ic), kw, markup }))
      .concat((cfg.types || []).map((t) => ({ name: t.name, title: t.title, cat: 'plugins', icon: t.icon, kw: (t.keywords || []).join(' ') + ' ' + (t.description || ''), markup: '<!-- wp:' + t.name + ' /-->' })))
      // The theme's ready-made sections (patterns/*.html): several blocks at once.
      .concat((cfg.sections || []).map((p) => ({ name: 'pattern/' + p.name, title: p.title, cat: 'sections', icon: icon('layout-template'), kw: [p.keywords, p.category, p.description, 'section pattern'].join(' '), markup: p.markup, desc: p.description, section: true })));
    function pluginDefaults(name) {
      const a = {};
      (pluginTypes[name] ? pluginTypes[name].fields : []).forEach((f) => {
        a[f.key] = f['default'] !== undefined && f['default'] !== null ? JSON.parse(JSON.stringify(f['default'])) : (f.type === 'checkbox' ? false : (f.type === 'json' ? null : ''));
      });
      return a;
    }
    const title = (n) => (n.name === null ? 'Classic' : TITLES[n.name] || n.name.replace(/^core\//, '').replace(/[-_/]/g, ' ').replace(/^./, (c) => c.toUpperCase()));
    const iconFor = (n) => { const c = catalogue.find((x) => x.name === n.name); return c ? c.icon : icon(n.name === 'core/list-item' ? 'list' : (n.name === 'core/column' ? 'columns-2' : (n.name === 'core/button' ? 'mouse-pointer-click' : 'box'))); };

    // ---------------------------------------------------------------- layout
    let root = parse(ta.value);
    let initial; // the saved markup, set once the canvas has loaded
    const byId = new Map();
    let sel = null; // selected node
    let codeMode = false;
    const live = h('div', { class: 'screen-reader-text', 'aria-live': 'polite' });
    const say = (t) => { live.textContent = ''; setTimeout(() => { live.textContent = t; }, 30); };

    const btn = (label, ic, onclick, extra) => h('button', Object.assign({ type: 'button', class: 'rp-be-btn', title: label, 'aria-label': label, onclick, html: icon(ic) }, extra || {}));
    const bUndo = btn('Undo (' + (isMac ? '⌘' : 'Ctrl+') + 'Z)', 'undo-2', () => undo());
    const bRedo = btn('Redo (' + (isMac ? '⇧⌘' : 'Ctrl+Shift+') + 'Z)', 'redo-2', () => redo());
    const bAdd = h('button', { type: 'button', class: 'rp-be-btn rp-be-primary', title: 'Add block', 'aria-label': 'Add block', 'aria-haspopup': 'true', html: icon('plus'), onclick: (e) => openInserter(e.currentTarget, null) });
    const bList = btn('List view (' + (isMac ? '⌃⌥' : 'Shift+Alt+') + 'O)', 'list-tree', () => toggleList());
    const bCode = h('button', { type: 'button', class: 'rp-be-btn rp-be-text', text: 'Code editor', onclick: () => toggleCode() });
    const bFull = btn('Full screen', 'maximize-2', () => { mount.classList.toggle('is-full'); document.body.classList.toggle('rp-be-full'); fit(); });
    const bKeys = btn('Keyboard shortcuts', 'keyboard', () => showKeys());
    // Theme styles on: the canvas looks like the site; off: the plain canvas. Remembered.
    let wantTheme = true;
    try { wantTheme = localStorage.getItem('rp-be-theme') !== '0'; } catch (_) {}
    const bTheme = btn('Theme styles', 'palette', () => {
      flush(); // what was just typed goes into the model before the canvas is rebuilt
      wantTheme = !wantTheme;
      try { localStorage.setItem('rp-be-theme', wantTheme ? '1' : '0'); } catch (_) {}
      bTheme.setAttribute('aria-pressed', String(wantTheme));
      showCanvas();
      say(wantTheme ? 'Theme styles on' : 'Theme styles off');
    }, { 'aria-pressed': String(wantTheme), hidden: !cfg.shellUrl });
    const counts = h('span', { class: 'rp-be-count' });
    // Preview widths: the canvas narrows, so the theme's own breakpoints apply. Content is unchanged.
    const DEVICES = [['', 'Desktop', 'monitor'], ['768px', 'Tablet', 'tablet'], ['390px', 'Mobile', 'smartphone']];
    const bDevices = h('div', { class: 'rp-be-devices', role: 'group', 'aria-label': 'Preview width' }, DEVICES.map(([w, label, ic]) => btn(label + ' preview', ic, () => device(w), { 'aria-pressed': String(!w), 'data-w': w })));
    function device(w) {
      stage.style.width = w;
      mount.classList.toggle('is-device', !!w);
      bDevices.querySelectorAll('button').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.w === w)));
      select(sel);
      requestAnimationFrame(fit);
      say((DEVICES.find((d) => d[0] === w) || DEVICES[0])[1] + ' preview');
    }
    const bar = h('div', { class: 'rp-be-bar', role: 'toolbar', 'aria-label': 'Document tools' }, [bAdd, bUndo, bRedo, bList, h('span', { class: 'rp-be-sp' }), counts, bTheme, bDevices, bKeys, bFull, bCode]);
    const frame = h('iframe', { class: 'rp-be-canvas', title: 'Editor canvas', sandbox: 'allow-same-origin' });
    const stage = h('div', { class: 'rp-be-stage' }, [frame]);
    const appender = h('button', { type: 'button', class: 'rp-be-appender', html: icon('plus') + '<span>Add block</span>', onclick: (e) => openInserter(e.currentTarget, { parent: root, index: root.blocks.length }) });
    const codeArea = h('textarea', { class: 'rp-be-code', 'aria-label': 'Code editor', spellcheck: 'false', hidden: true });
    const listPanel = h('div', { class: 'rp-be-list', hidden: true, role: 'tree', 'aria-label': 'Blocks' });
    const tools = h('div', { class: 'rp-be-tools', role: 'toolbar', 'aria-label': 'Block tools', hidden: true });
    const line = h('div', { class: 'rp-be-drop', hidden: true });
    const between = h('button', { type: 'button', class: 'rp-be-between', hidden: true, title: 'Add block here', 'aria-label': 'Add block here', html: icon('plus') });
    const pop = h('div', { class: 'rp-be-pop', hidden: true, role: 'dialog' });
    stage.append(tools, line, between);
    const body = h('div', { class: 'rp-be-body' }, [listPanel, h('div', { class: 'rp-be-main' }, [stage, appender, codeArea])]);
    mount.append(bar, body, live, pop);
    // The block settings sit at the top of the side column.
    const panel = h('div', { class: 'postbox rp-be-panel' }, [h('h2', { class: 'hndle', text: 'Block' }), h('div', { class: 'inside' })]);
    const side = document.querySelector('#poststuff .side');
    // The side column stays in view while the page scrolls (scrolling on its own when taller than
    // the window), so a block's settings are beside it wherever it is on the page.
    if (side) { side.prepend(panel); side.classList.add('rp-be-side'); } else mount.append(panel);
    let panelFor = null;
    const panelIn = panel.querySelector('.inside');

    let idoc = null;
    let canvas = null;
    const selCss = ':root{--rp-sel:' + (getComputedStyle(document.documentElement).getPropertyValue('--rp-accent').trim() || '#3858e9') + '}';
    // The theme's widths from theme.json (its style.css :root variables win over the defaults too).
    const cssLen = (v) => typeof v === 'string' && /^[\w.%() +\-,]{1,40}$/.test(v) ? v : '';
    const layoutCss = () => {
      const l = cfg.layout || {};
      const c = cssLen(l.content), w = cssLen(l.wide);
      return (c || w) ? ':root{' + (c ? '--wp--style--global--content-size:' + c + ';' : '') + (w ? '--wp--style--global--wide-size:' + w + ';' : '') + '}\n' : '';
    };
    // Stand-in canvas: core block styles and the theme's style.css.
    const plainDoc = () => '<!DOCTYPE html><html><head><meta charset="utf-8"><base target="_blank">' +
      (cfg.coreCss ? '<link rel="stylesheet" href="' + esc(cfg.coreCss) + '">' : '') +
      (cfg.themeCss ? '<link rel="stylesheet" href="' + esc(cfg.themeCss) + '">' : '') +
      '<style>' + selCss + CANVAS_LAYOUT + layoutCss() + CANVAS_CSS + '</style></head><body class="rp-canvas editor-styles-wrapper"><div class="rp-doc entry-content is-layout-constrained"></div></body></html>';
    // The theme's own page for this post (cfg.shellUrl), reduced to what styles the content:
    // its stylesheets, the html/body classes and the wrappers around the content. Parsed inert
    // (DOMParser loads and runs nothing); scripts, other tags and attributes are left out, and
    // the canvas iframe never runs scripts. '' when the page has no content spot.
    let themed = false;
    let themeDoc = null; // the theme's canvas: null until fetched, '' when unavailable
    // Shows the theme's canvas or the plain one; the theme's page is fetched once, only when
    // theme styles are wanted.
    function showCanvas() {
      if (wantTheme && themeDoc === null) { loadTheme().then(showCanvas); return; }
      if (themeDoc === '') bTheme.hidden = true;
      const useTheme = wantTheme && !!themeDoc;
      if (idoc && useTheme === themed) return;
      themed = useTheme;
      frame.srcdoc = useTheme ? themeDoc : plainDoc();
    }
    function themedDoc(html) {
      const d = new DOMParser().parseFromString(html, 'text/html');
      // Exactly one content spot, or the plain canvas (a widget or plugin can't place its own).
      const marks = d.querySelectorAll('rp-editor-content');
      const mark = marks.length === 1 ? marks[0] : null;
      const holder = mark && mark.parentElement;
      if (!holder || holder === d.body || holder === d.documentElement) return '';
      const base = new URL(cfg.homeUrl || '/', location.href).href;
      const attrs = (el, extra) => {
        let out = '';
        for (const n of ['id', 'class', 'style', 'lang', 'dir']) {
          let v = el.getAttribute(n);
          if (n === 'class' && extra) v = (v ? v + ' ' : '') + extra;
          if (v !== null && v !== undefined) out += ' ' + n + '="' + esc(v) + '"';
        }
        if (extra && !el.hasAttribute('class')) out += ' class="' + esc(extra) + '"';
        return out;
      };
      const BOX = ['div', 'main', 'article', 'section', 'aside', 'header', 'footer', 'figure', 'nav'];
      const chain = [];
      for (let el = holder; el && el !== d.body; el = el.parentElement) chain.unshift(el);
      let open = '', close = '';
      chain.forEach((el) => {
        const tag = BOX.includes(el.localName) ? el.localName : 'div';
        open += '<' + tag + attrs(el, el === holder ? 'rp-doc' : '') + '>';
        close = '</' + tag + '>' + close;
      });
      let styles = '';
      d.querySelectorAll('link[rel~="stylesheet"][href], style').forEach((el) => {
        if (el.localName === 'style') {
          styles += '<style' + (el.media ? ' media="' + esc(el.media) + '"' : '') + '>' + vhCss(el.textContent).replace(/<\/style/gi, '<\\/style') + '</style>';
          return;
        }
        let href;
        try { href = new URL(el.getAttribute('href'), base); } catch (e) { return; }
        if (href.protocol !== 'https:' && href.protocol !== 'http:') return;
        // The site's own sheets are inlined by loadTheme (viewport units, see inlineSheets).
        styles += '<link rel="stylesheet" href="' + esc(href.href) + '"' + (el.media ? ' media="' + esc(el.media) + '"' : '') + (href.origin === location.origin ? ' data-rp-inline' : '') + '>';
      });
      const html0 = d.documentElement;
      return '<!DOCTYPE html><html' + attrs(html0, '') + '><head><meta charset="utf-8"><base href="' + esc(base) + '" target="_blank">' + styles +
        '<style>' + selCss + CANVAS_CSS + '</style></head><body' + attrs(d.body, 'editor-styles-wrapper rp-themed') + '>' + open + close + '</body></html>';
    }
    // One fetch at a time; a slow page falls back to the plain canvas after 1.5 s.
    let loading = null;
    function loadTheme() {
      if (loading) return loading;
      if (!cfg.shellUrl || !window.DOMParser || !window.fetch) { themeDoc = ''; return Promise.resolve(); }
      const ctl = new AbortController();
      const timer = setTimeout(() => ctl.abort(), 1500);
      return loading = fetch(cfg.shellUrl, { credentials: 'same-origin', signal: ctl.signal })
        .then((r) => (r.status === 200 ? r.text() : ''))
        .then((t) => (t ? inlineSheets(themedDoc(t)) : ''))
        .then((d) => { themeDoc = d; })
        .catch(() => { themeDoc = ''; })
        .finally(() => clearTimeout(timer));
    }
    // The canvas grows to fit its content, so inside it 100vh would be the whole page and a
    // full-screen section (min-height:100vh) would grow with it, forever. The theme's own
    // stylesheets are inlined with vh (svh, lvh, dvh) counted against this window's height, as
    // visitors see it; their relative url()s made absolute. A sheet that can't be read in time
    // stays a link.
    // vh inside rule bodies (not selectors or media queries) follows the editor window, not the
    // frame: a frame sized to its content would otherwise grow with every 100vh section.
    // Comments go first (a "}" in one would end a body early); text in quotes is left alone.
    const VH_BODY = /\{([^{}]*)\}/g;
    function vhFix(m, body) {
      return '{' + body.split(/("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')/).map((part, i) => (i % 2 ? part : part.replace(/(^|[^\w.\\+-])([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)[sld]?vh\b/gi, '$1calc($2 * var(--rp-vh, 1vh))'))).join('') + '}';
    }
    const vhCss = (css) => css.replace(/\/\*[\s\S]*?\*\//g, '').replace(VH_BODY, vhFix);
    function inlineSheets(doc) {
      if (!doc) return doc;
      const tags = doc.match(/<link rel="stylesheet" href="[^"]*"(?: media="[^"]*")? data-rp-inline>/g) || [];
      const unesc = (s) => s.replace(/&quot;/g, '"').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&#39;/g, "'").replace(/&amp;/g, '&');
      const ctl = new AbortController();
      const timer = setTimeout(() => ctl.abort(), 1500);
      return Promise.all(tags.map((tag) => {
        const href = unesc(/href="([^"]*)"/.exec(tag)[1]);
        const media = /media="([^"]*)"/.exec(tag);
        return fetch(href, { credentials: 'same-origin', signal: ctl.signal })
          .then((r) => (r.ok && /css/.test(r.headers.get('content-type') || '') ? r.text() : null))
          .then((css) => {
            if (css === null) return [tag, tag.replace(' data-rp-inline', '')];
            css = css
              .replace(/url\(\s*(['"]?)([^'")]+)\1\s*\)/g, (m, q, u) => (/^(data:|[a-z][a-z0-9+.-]*:|\/\/|#)/i.test(u.trim()) ? m : 'url(' + q + new URL(u.trim(), href).href + q + ')'))
              .replace(/@import\s+(['"])([^'"]+)\1/g, (m, q, u) => '@import ' + q + new URL(u, href).href + q);
            css = vhCss(css)
              .replace(/<\/style/gi, '<\\/style');
            return [tag, '<style' + (media ? ' media="' + media[1] + '"' : '') + '>' + css + '</style>'];
          })
          .catch(() => [tag, tag.replace(' data-rp-inline', '')]);
      })).then((pairs) => {
        clearTimeout(timer);
        pairs.forEach(([a, b]) => { doc = doc.replace(a, () => b); });
        return doc.replace('<style>' + selCss, () => '<style>:root{--rp-vh:' + (window.innerHeight / 100).toFixed(2) + 'px}' + selCss);
      });
    }
    showCanvas();

    // Keep this editor's lock on the post while it is open (also in a background tab, as
    // WordPress does), and say when someone else edits it. Untouched for an hour: let it go.
    let lastActive = Date.now();
    const active = () => { lastActive = Date.now(); };
    const IDLE_MS = 3600000;
    let lockWake = active;
    document.addEventListener('input', active, true);
    if (cfg.postId > 0) {
      let lockNote = null;
      const lockPing = () => {
        if (Date.now() - lastActive > IDLE_MS) return;
        const body = new URLSearchParams({ action: 'rp-edit-lock', _ajax_nonce: cfg.previewNonce || '', post_id: cfg.postId });
        fetch(cfg.ajaxUrl, { method: 'POST', credentials: 'same-origin', body }).then((r) => r.json()).then((r) => {
          const who = r.success && r.data && r.data.editing;
          if (who && !lockNote) {
            lockNote = h('div', { class: 'notice notice-warning', role: 'status' }, [h('p', { text: who + ' is also editing this now. If you both save, the last save wins (the other version is kept in Revisions).' })]);
            mount.parentNode.insertBefore(lockNote, mount);
          } else if (!who && lockNote) { lockNote.remove(); lockNote = null; }
        }).catch(() => {});
      };
      setInterval(lockPing, 60000);
      // Back after a long break: take the lock again at once (if it is still free).
      const wake = () => { const idle = Date.now() - lastActive > IDLE_MS; active(); if (idle) lockPing(); };
      for (const t of ['keydown', 'pointerdown']) document.addEventListener(t, wake, true);
      lockWake = wake;
      document.addEventListener('visibilitychange', () => { if (!document.hidden) lockPing(); });
    }
    let booted = false;
    let sizer = null;
    frame.addEventListener('load', () => {
      const d = frame.contentDocument;
      // The first load can be the empty frame, before the canvas document is set.
      if (!d || !d.querySelector('.rp-doc') || idoc === d) return;
      idoc = d;
      canvas = idoc.querySelector('.rp-doc');
      idoc.addEventListener('input', active, true);
      for (const t of ['keydown', 'pointerdown']) idoc.addEventListener(t, (e) => lockWake(e), true);
      if (booted) {
        // Switched between theme and plain canvas: same blocks, new document.
        wireCanvas();
        draw();
        if (sizer) sizer.disconnect();
        sizer = new ResizeObserver(() => fit());
        sizer.observe(idoc.body);
        fit();
        return;
      }
      booted = true;
      wireCanvas();
      if (!root.blocks.length) insert(root, 0, fromMarkup(P())[0]);
      draw();
      initial = value();
      remember(true);
      sizer = new ResizeObserver(() => fit());
      sizer.observe(idoc.body);
      fit();
      const first = root.blocks[0];
      if (first && !ta.value.trim()) setTimeout(() => focusNode(first), 50);
    });

    function fit() {
      if (!idoc) return;
      // vh in the theme's CSS follows the editor window (see vhCss), also after a resize.
      idoc.documentElement.style.setProperty('--rp-vh', (window.innerHeight / 100).toFixed(2) + 'px');
      // The theme's page: up to where the content ends, not the wrapper (a wrapper sized to the
      // window, such as a sticky footer layout, would grow with the frame forever).
      const hgt = themed && canvas
        ? Math.ceil((canvas.lastElementChild || canvas).getBoundingClientRect().bottom + idoc.defaultView.scrollY + (parseFloat(idoc.defaultView.getComputedStyle(canvas).paddingBottom) || 0)) + 48
        : Math.ceil(idoc.body.getBoundingClientRect().height);
      frame.style.height = Math.max(mount.classList.contains('is-full') ? window.innerHeight - 120 : 360, hgt) + 'px';
      place();
    }

    // ---------------------------------------------------------------- render
    const kind = (n) => {
      if (n.name === null) return 'free';
      if (SOURCE.includes(n.name)) return 'source';
      if (n.name === 'core/more' || n.name === 'core/nextpage') return 'mark';
      const text = n.inner.some((s) => s !== null && s.trim());
      if (pluginTypes[n.name] || !text && !n.blocks.length) return 'preview';
      return 'static';
    };

    function render(n) {
      let el;
      n.showHtml = false;
      const k = kind(n);
      if (k === 'free') {
        el = idoc.createElement('div');
        el.className = 'rp-free';
        el.setAttribute('data-rp-wrap', '');
        el.innerHTML = n.inner.join('');
      } else if (k === 'source') {
        el = idoc.createElement('pre');
        el.className = 'rp-source';
        el.setAttribute('data-rp-wrap', '');
        el.textContent = n.inner.join('').replace(/^\n/, '').replace(/\n$/, '');
      } else if (k === 'mark') {
        el = idoc.createElement('div');
        el.className = 'rp-mark';
        el.setAttribute('data-rp-wrap', '');
        el.textContent = n.name === 'core/more' ? 'Read more' : 'Page break';
      } else if (k === 'preview') {
        el = idoc.createElement('div');
        el.className = 'rp-preview';
        el.setAttribute('data-rp-wrap', '');
        el.innerHTML = '<div class="rp-preview-label">' + esc(title(n)) + '</div>';
      } else {
        const tpl = idoc.createElement('template');
        tpl.innerHTML = n.inner.map((s) => (s === null ? '<rp-slot></rp-slot>' : s)).join('');
        const slots = tpl.content.querySelectorAll('rp-slot');
        n.blocks.forEach((c, i) => { const r = render(c); if (slots[i]) slots[i].replaceWith(r); else (tpl.content.lastElementChild || tpl.content).append(r); });
        const els = [...tpl.content.childNodes].filter((x) => x.nodeType === 1 || (x.nodeType === 3 && x.textContent.trim()));
        if (els.length === 1 && els[0].nodeType === 1 && !els[0].hasAttribute('data-rp')) el = els[0];
        else { el = idoc.createElement('div'); el.setAttribute('data-rp-wrap', ''); el.append(tpl.content); }
      }
      el.setAttribute('data-rp', n.id);
      n.el = el;
      byId.set(n.id, n);
      if (k === 'preview') preview(n, el);
      editable(n);
      if (n.name === 'core/image' && !(el.querySelector('img') || {}).getAttribute?.('src')) uiPlaceholder(n, 'Choose or upload an image', 'image');
      if (n.name === 'core/embed' && !n.attrs.url) uiPlaceholder(n, 'Paste a link to embed (YouTube, Vimeo, …) in the Block panel', 'embed');
      if (n.name === 'core/cover' && !n.attrs.url && !n.attrs.overlayColor && !n.attrs.customOverlayColor) el.setAttribute('data-rp-empty', '');
      return el;
    }

    function uiPlaceholder(n, text, act) {
      const ui = idoc.createElement('div');
      ui.setAttribute('data-rp-ui', '');
      ui.className = 'rp-ph';
      ui.innerHTML = '<button type="button" data-rp-act="' + act + '">' + icon(act === 'image' ? 'image' : 'video') + '<span>' + esc(text) + '</span></button>';
      n.el.prepend(ui);
    }

    function richOf(n) {
      const s = RICH[n.name];
      if (s === undefined || !n.el) return [];
      if (s === '') return [n.el];
      return [...n.el.querySelectorAll(s)].filter((x) => x.closest('[data-rp]') === n.el);
    }

    function editable(n) {
      const k = kind(n);
      const mark = (el, ph) => {
        el.setAttribute('contenteditable', 'true');
        el.setAttribute('data-rp-rich', '');
        if (ph) el.setAttribute('data-rp-ph', ph);
        if (!el.hasAttribute('role')) { el.setAttribute('role', 'textbox'); el.setAttribute('aria-multiline', 'true'); el.setAttribute('aria-label', title(n)); el.setAttribute('data-rp-a', 'role aria-multiline aria-label'); }
      };
      if (k === 'free') mark(n.el, 'Classic content');
      else if (k === 'source') { n.el.setAttribute('contenteditable', 'plaintext-only'); n.el.setAttribute('data-rp-rich', ''); n.el.setAttribute('data-rp-ph', n.name === 'core/html' ? 'Write HTML…' : '[shortcode]'); n.el.setAttribute('spellcheck', 'false'); }
      else if (k === 'static') {
        richOf(n).forEach((el) => mark(el, PLACEHOLDER[n.name] || (el.tagName === 'FIGCAPTION' ? 'Add caption' : '')));
        // Inner blocks of an editable element stay blocks of their own.
        if (RICH[n.name] === '') n.blocks.forEach((c) => c.el && c.el.setAttribute('contenteditable', 'false'));
      }
    }

    // The editor's own marks come off before HTML is read back.
    function clean(el) {
      el.querySelectorAll('[data-rp-ui]').forEach((x) => x.remove());
      const all = [el, ...el.querySelectorAll('*')];
      all.forEach((x) => {
        if (x.hasAttribute('data-rp-a')) x.getAttribute('data-rp-a').split(' ').forEach((a) => x.removeAttribute(a));
        [...x.attributes].forEach((a) => { if (a.name.startsWith('data-rp') || a.name === 'contenteditable' || (a.name === 'spellcheck' && x.classList.contains('rp-source'))) x.removeAttribute(a.name); });
        if (x.getAttribute('style') === '') x.removeAttribute('style');
        if (x.getAttribute('class') === '') x.removeAttribute('class');
      });
      [['b', 'strong'], ['i', 'em'], ['strike', 's']].forEach(([from, to]) => el.querySelectorAll(from + ':not([class]):not([style])').forEach((x) => { const y = x.ownerDocument.createElement(to); [...x.attributes].forEach((a) => y.setAttribute(a.name, a.value)); y.append(...x.childNodes); x.replaceWith(y); }));
      // A lone <br> is what browsers leave in an emptied text field.
      [el, ...el.querySelectorAll('*')].forEach((x) => { if (x.childNodes.length === 1 && x.firstChild.nodeName === 'BR' && !['TD', 'TH'].includes(x.nodeName) && x.nodeName !== 'BR') x.firstChild.remove(); });
      return el;
    }

    // Read a block's HTML back from the canvas after its text or classes changed.
    function sync(n) {
      if (!n.el || !n.el.isConnected) return;
      const k = kind(n);
      if (n.showHtml) return;
      if (k === 'source') { n.inner = ['\n' + n.el.textContent + '\n']; touch(n); return; }
      if (k === 'preview' || k === 'mark') return;
      n.blocks.forEach((c, i) => c.el && c.el.setAttribute('data-rp-slot', i));
      const copy = n.el.cloneNode(true);
      n.blocks.forEach((c) => c.el && c.el.removeAttribute('data-rp-slot'));
      copy.querySelectorAll('[data-rp-slot]').forEach((x) => x.replaceWith(idoc.createElement('rp-slot')));
      clean(copy);
      const wrap = copy.hasAttribute('data-rp-wrap') || n.el.hasAttribute('data-rp-wrap');
      const html = wrap ? copy.innerHTML : copy.outerHTML;
      const first = n.inner.find((s) => s !== null && s !== undefined), lastS = [...n.inner].reverse().find((s) => s !== null && s !== undefined);
      const lead = n.name === null || wrap ? '' : (first && /^\s*/.exec(first)[0]) || '\n';
      const trail = n.name === null || wrap ? '' : (lastS && /\s*$/.exec(lastS)[0]) || '\n';
      const parts = (lead + html + trail).split('<rp-slot></rp-slot>');
      const inner = [];
      parts.forEach((p, i) => { if (i) inner.push(null); if (p !== '') inner.push(p); });
      n.inner = inner;
      touch(n);
    }

    const pending = new Set();
    let histTimer = 0;
    let typingOpen = false;
    let syncTimer = 0;
    // Typing is read back after a pause and becomes one undo step; any other change first closes
    // the typing step, then is a step of its own.
    function dirty(n) { pending.add(n); clearTimeout(syncTimer); syncTimer = setTimeout(() => flush(true), 250); }
    function flush(typing) {
      clearTimeout(syncTimer);
      pending.forEach((n) => sync(n));
      if (!pending.size && !typingOpen) return;
      pending.clear();
      if (typing) { typingOpen = true; clearTimeout(histTimer); histTimer = setTimeout(() => remember(false), 600); } else remember(false);
    }

    function draw() {
      byId.clear();
      if (sel) { let x = sel; while (x.parent) x = x.parent; if (x !== root) sel = null; }
      canvas.replaceChildren(...root.blocks.map(render));
      after();
    }
    // Re-render one block in place (its settings or kind changed).
    function redraw(n) {
      if (n === root || !n.el) return draw();
      const old = n.el;
      const el = render(n);
      old.replaceWith(el);
      if (sel === n) el.setAttribute('data-rp-sel', '');
      after();
    }
    function after() { renderList(); counter(); requestAnimationFrame(() => { fit(); place(); }); }

    // ---------------------------------------------------------------- previews (dynamic + plugin blocks)
    const previewCache = new Map();
    function preview(n, el) {
      const markup = serialize(n);
      const fill = (html) => { if (n.el === el) { el.innerHTML = html || '<div class="rp-preview-label">' + esc(title(n)) + ' <small>(shows on the site)</small></div>'; el.querySelectorAll('a,button,input,select,textarea').forEach((x) => { x.setAttribute('tabindex', '-1'); x.setAttribute('data-rp-a', 'tabindex'); }); requestAnimationFrame(fit); } };
      if (previewCache.has(markup)) return fill(previewCache.get(markup));
      clearTimeout(n.ptimer);
      n.ptimer = setTimeout(() => {
        const body = new URLSearchParams({ action: 'rp-block-preview', _ajax_nonce: cfg.previewNonce || '', markup, post_id: cfg.postId || 0, post_type: cfg.postType || 'post' });
        fetch(cfg.ajaxUrl, { method: 'POST', credentials: 'same-origin', body }).then((r) => r.json()).then((r) => {
          const html = r.success ? r.data.html : '<div class="rp-preview-label is-error">' + esc((r.data && r.data.message) || 'The preview failed.') + '</div>';
          if (r.success) previewCache.set(markup, html);
          fill(html);
        }).catch(() => fill('<div class="rp-preview-label is-error">The preview failed; check your connection.</div>'));
      }, previewCache.size ? 300 : 0);
    }

    // ---------------------------------------------------------------- selection + toolbar
    function select(n, opts) {
      if (sel && sel.el) sel.el.removeAttribute('data-rp-sel');
      sel = n || null;
      if (sel && sel.el) sel.el.setAttribute('data-rp-sel', '');
      buildTools();
      buildPanel();
      markList();
      place();
      if (sel && opts && opts.scroll) sel.el.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    }
    function focusNode(n, atEnd) {
      const r = richOf(n)[0] || (kind(n) === 'source' || kind(n) === 'free' ? n.el : null);
      select(n);
      if (!r) { frame.focus(); return; }
      r.focus();
      const range = idoc.createRange();
      range.selectNodeContents(r);
      range.collapse(!atEnd);
      const s = idoc.getSelection(); s.removeAllRanges(); s.addRange(range);
    }
    function caretAt(el, node, offset) {
      el.focus();
      const range = idoc.createRange();
      if (node) range.setStart(node, offset); else { range.selectNodeContents(el); range.collapse(false); }
      range.collapse(true);
      const s = idoc.getSelection(); s.removeAllRanges(); s.addRange(range);
    }

    const tb = (label, ic, fn, attrs) => btn(label, ic, (e) => { e.preventDefault(); fn(e); }, Object.assign({ onmousedown: (e) => e.preventDefault() }, attrs || {}));
    function buildTools() {
      tools.replaceChildren();
      if (!sel || codeMode) { tools.hidden = true; return; }
      tools.hidden = false;
      const n = sel;
      const grp = (...kids) => h('div', { class: 'rp-be-grp' }, kids);
      if (n.parent && n.parent !== root) tools.append(grp(tb('Select parent: ' + title(n.parent), 'arrow-up-left', () => select(n.parent, { scroll: true }))));
      const handle = btn('Drag to move', 'grip-vertical', () => {}, { draggable: 'true', class: 'rp-be-btn rp-be-handle' });
      handle.addEventListener('dragstart', (e) => dragStart(e, { node: n }));
      handle.addEventListener('dragend', dragEnd);
      const sw = h('button', { type: 'button', class: 'rp-be-btn rp-be-type', title: 'Change block type', 'aria-label': title(n) + ': change block type', 'aria-haspopup': 'true', html: iconFor(n), onmousedown: (e) => e.preventDefault(), onclick: (e) => openSwitch(e.currentTarget, n) });
      tools.append(grp(sw, handle, tb('Move up', 'chevron-up', () => moveBy(n, -1)), tb('Move down', 'chevron-down', () => moveBy(n, 1))));
      if (n.name === 'core/heading') {
        const lv = h('select', { class: 'rp-be-sel', 'aria-label': 'Heading level', onchange: (e) => setLevel(n, +e.target.value) });
        [1, 2, 3, 4, 5, 6].forEach((i) => lv.append(h('option', { value: i, text: 'H' + i, selected: (n.attrs.level || 2) === i })));
        tools.append(grp(lv));
      }
      if (ALIGN_ATTR[n.name]) {
        const cur = n.attrs[ALIGN_ATTR[n.name]] || '';
        tools.append(grp(...['left', 'center', 'right'].map((a) => tb('Align text ' + a, 'align-' + a, () => setTextAlign(n, cur === a ? '' : a), { 'aria-pressed': String(cur === a) }))));
      }
      if (richOf(n).length && kind(n) === 'static' && !['core/code', 'core/preformatted'].includes(n.name)) {
        tools.append(grp(
          tb('Bold (' + (isMac ? '⌘' : 'Ctrl+') + 'B)', 'bold', () => fmt('bold')),
          tb('Italic (' + (isMac ? '⌘' : 'Ctrl+') + 'I)', 'italic', () => fmt('italic')),
          tb('Link (' + (isMac ? '⌘' : 'Ctrl+') + 'K)', 'link', (e) => linkUi(e.currentTarget)),
          tb('Inline code', 'code-xml', () => wrapInline('code')),
          tb('Strikethrough', 'strikethrough', () => fmt('strikeThrough')),
        ));
      }
      if (n.name === 'core/list') tools.append(grp(tb(n.attrs.ordered ? 'Bulleted list' : 'Numbered list', n.attrs.ordered ? 'list' : 'list-ordered', () => setOrdered(n, !n.attrs.ordered))));
      if (n.name === 'core/list-item') tools.append(grp(tb('Outdent', 'indent-decrease', () => outdent(n)), tb('Indent', 'indent-increase', () => indent(n))));
      if (n.name === 'core/table') tools.append(grp(tb('Add row', 'between-horizontal-end', () => tableOp(n, 'row+')), tb('Add column', 'between-vertical-end', () => tableOp(n, 'col+')), tb('Remove row', 'rows-2', () => tableOp(n, 'row-')), tb('Remove column', 'columns-2', () => tableOp(n, 'col-'))));
      if (n.name === 'core/image') tools.append(grp(tb('Replace image', 'image-up', () => chooseImage(n)), tb(richOf(n).length ? 'Remove caption' : 'Add caption', 'captions', () => toggleCaption(n))));
      if (n.name === 'core/cover') tools.append(grp(tb('Background image', 'image-up', () => chooseCover(n))));
      if (n.name === 'core/html') tools.append(grp(h('button', { type: 'button', class: 'rp-be-btn rp-be-text', text: n.showHtml ? 'Edit HTML' : 'Preview', onmousedown: (e) => e.preventDefault(), onclick: () => { flush(); n.showHtml = !n.showHtml; htmlPreview(n); buildTools(); } })));
      if (n.name === null) tools.append(grp(h('button', { type: 'button', class: 'rp-be-btn rp-be-text', text: 'Convert to blocks', onclick: () => convertFree(n) })));
      tools.append(grp(tb('More options', 'ellipsis-vertical', (e) => openMore(e.currentTarget, n), { 'aria-haspopup': 'true' })));
    }

    function place() {
      if (!sel || !sel.el || !sel.el.isConnected || codeMode) { tools.hidden = true; return; }
      tools.hidden = false;
      const r = sel.el.getBoundingClientRect();
      const fr = frame.getBoundingClientRect();
      const th = tools.offsetHeight || 40;
      let top = r.top - th - 8;
      // Stay in view while the block's top is scrolled away.
      const minTop = Math.max(0, (mount.classList.contains('is-full') ? 50 : 40) - fr.top);
      if (top < minTop && r.bottom > minTop + th - 10) top = Math.min(minTop, r.bottom - 4);
      tools.style.top = Math.max(-th, top) + 'px';
      tools.style.left = Math.max(0, Math.min(r.left, fr.width - tools.offsetWidth)) + 'px';
    }
    window.addEventListener('scroll', place, { passive: true });
    window.addEventListener('resize', () => fit());

    // ---------------------------------------------------------------- canvas events
    function nodeOf(el) { const b = el && el.closest ? el.closest('[data-rp]') : null; return b ? byId.get(+b.getAttribute('data-rp')) : null; }
    function richAt(el) { return el && el.closest ? el.closest('[data-rp-rich]') : null; }

    function wireCanvas() {
      idoc.addEventListener('mousedown', (e) => {
        const act = e.target.closest && e.target.closest('[data-rp-act]');
        if (act) { e.preventDefault(); const n = nodeOf(act); select(n); if (act.dataset.rpAct === 'image') chooseImage(n); if (act.dataset.rpAct === 'embed') { const f = panelIn.querySelector('input[name=embed-url]'); if (f) f.focus(); } return; }
        const n = nodeOf(e.target);
        if (n && n !== sel) select(n);
        closePop();
      });
      idoc.addEventListener('click', (e) => { const a = e.target.closest && e.target.closest('a'); if (a) e.preventDefault(); });
      idoc.addEventListener('focusin', (e) => { const n = nodeOf(e.target); if (n && n !== sel) select(n); });
      idoc.addEventListener('input', (e) => {
        const n = nodeOf(e.target);
        if (!n) return;
        dirty(n);
        if (n.name === 'core/paragraph') {
          slashCheck(n);
          const rich = richAt(e.target);
          const m = rich && /^(#{1,6}|[-*]|1[.)]|>)[\s\u00a0]/.exec(rich.textContent);
          if (m && e.inputType === 'insertText' && rich.textContent.length >= m[0].length) {
            const r = idoc.getSelection().getRangeAt(0);
            if (r.startContainer.nodeType === 3 && r.startOffset > 0 && fragText(rich, r, true) === m[0]) {
              // Drop the typed space, then shape the block as on Space.
              const sp = idoc.createRange(); sp.setStart(r.startContainer, r.startOffset - 1); sp.setEnd(r.startContainer, r.startOffset); sp.deleteContents();
              markdown(n, rich);
            }
          }
        }
        requestAnimationFrame(place);
      });
      idoc.addEventListener('keydown', canvasKey);
      idoc.addEventListener('keydown', globalKey);
      idoc.addEventListener('paste', onPaste);
      idoc.addEventListener('dragover', dragOver);
      idoc.addEventListener('dragleave', (e) => { if (!e.relatedTarget) line.hidden = true; });
      idoc.addEventListener('drop', onDrop);
      idoc.addEventListener('mousemove', hoverBetween);
      idoc.addEventListener('selectionchange', () => { if (pop.dataset.kind === 'slash' && !pop.hidden) slashCheck(sel); });
    }

    // Enter splits, Backspace joins, arrows move between blocks, "/" chooses a block.
    function canvasKey(e) {
      if (!pop.hidden && pop.dataset.kind === 'slash' && ['ArrowDown', 'ArrowUp', 'Enter', 'Escape', 'Tab'].includes(e.key)) { popKey(e); return; }
      const rich = richAt(e.target);
      const n = nodeOf(e.target);
      if (!n || !rich) { if (e.key === 'Escape' && sel && sel.parent !== root) select(sel.parent); return; }
      const s = idoc.getSelection();
      const r = s.rangeCount ? s.getRangeAt(0) : null;
      const isFlow = FLOW.includes(n.name) && richOf(n)[0] === rich;
      if (e.key === 'Escape') { e.preventDefault(); rich.blur(); select(n); frame.blur(); tools.querySelector('button') && tools.querySelector('button').focus(); return; }
      if (kind(n) === 'source') return;
      if (e.key === 'Enter' && !e.shiftKey && !mod(e)) {
        if (n.name === 'core/code' || n.name === 'core/preformatted' || n.name === 'core/verse') {
          // Two empty lines at the end leave the block.
          if (r && atEnd(rich, r) && /\n\n$/.test(rich.textContent)) { e.preventDefault(); rich.textContent = rich.textContent.replace(/\n+$/, ''); dirty(n); addAfter(n, 'core/paragraph'); return; }
          e.preventDefault(); idoc.execCommand('insertText', false, '\n'); return;
        }
        if (n.name === 'core/paragraph' && shortcutEnter(n, rich)) { e.preventDefault(); return; }
        if (isFlow) { e.preventDefault(); split(n, rich); return; }
        if (rich.tagName === 'FIGCAPTION' || rich.tagName === 'CITE' || rich.tagName === 'SUMMARY' || n.name === 'core/button' || rich.tagName === 'TD' || rich.tagName === 'TH') {
          e.preventDefault();
          if (n.name === 'core/button') { const b = fromMarkup('<!-- wp:button -->\n<div class="wp-block-button"><a class="wp-block-button__link wp-element-button"></a></div>\n<!-- /wp:button -->')[0]; insert(n.parent, n.parent.blocks.indexOf(n) + 1, b); refresh(n.parent, b); return; }
          if (rich.tagName === 'TD' || rich.tagName === 'TH') { idoc.execCommand('insertLineBreak'); return; }
          addAfter(n, 'core/paragraph');
          return;
        }
      }
      if (e.key === 'Enter' && e.shiftKey && rich) { e.preventDefault(); idoc.execCommand('insertLineBreak'); return; }
      if (e.key === 'Backspace' && r && r.collapsed && atStart(rich, r)) {
        if (isFlow && joinBack(n, rich)) { e.preventDefault(); return; }
      }
      if (e.key === 'Delete' && r && r.collapsed && atEnd(rich, r) && isFlow) {
        const next = nextFlow(n);
        if (next) { e.preventDefault(); flush(); join(n, next); return; }
      }
      if (e.key === ' ' && n.name === 'core/paragraph' && r && r.collapsed && markdown(n, rich)) { e.preventDefault(); return; }
      if (e.key === 'Tab' && n.name === 'core/list-item' && !mod(e)) { e.preventDefault(); e.shiftKey ? outdent(n) : indent(n); return; }
      if ((e.key === 'ArrowUp' || e.key === 'ArrowLeft') && r && r.collapsed && !e.shiftKey && (e.key === 'ArrowUp' ? onFirstLine(rich, r) : atStart(rich, r))) {
        const to = neighbourRich(rich, -1);
        if (to) { e.preventDefault(); to.focus(); const rr = idoc.createRange(); rr.selectNodeContents(to); rr.collapse(false); s.removeAllRanges(); s.addRange(rr); }
      }
      if ((e.key === 'ArrowDown' || e.key === 'ArrowRight') && r && r.collapsed && !e.shiftKey && (e.key === 'ArrowDown' ? onLastLine(rich, r) : atEnd(rich, r))) {
        const to = neighbourRich(rich, 1);
        if (to) { e.preventDefault(); to.focus(); const rr = idoc.createRange(); rr.selectNodeContents(to); rr.collapse(true); s.removeAllRanges(); s.addRange(rr); }
      }
      if (mod(e) && !e.shiftKey && !e.altKey) {
        const k = e.key.toLowerCase();
        if (k === 'b') { e.preventDefault(); fmt('bold'); } else if (k === 'i') { e.preventDefault(); fmt('italic'); } else if (k === 'k') { e.preventDefault(); linkUi(tools); } else if (k === 'u') e.preventDefault();
      }
    }
    const fragText = (rich, r, toStart) => { const x = idoc.createRange(); x.selectNodeContents(rich); if (toStart) x.setEnd(r.startContainer, r.startOffset); else x.setStart(r.endContainer, r.endOffset); const f = x.cloneContents(); return f.textContent + (f.querySelector && f.querySelector('img,br:not(:last-child)') ? 'x' : ''); };
    const atStart = (rich, r) => fragText(rich, r, true) === '';
    const atEnd = (rich, r) => fragText(rich, r, false) === '';
    function caretRect(r) { const rs = r.getClientRects(); if (rs.length) return rs[0]; const sp = idoc.createElement('span'); sp.textContent = '\u200b'; r.insertNode(sp); const rr = sp.getBoundingClientRect(); sp.remove(); return rr; }
    function onFirstLine(rich, r) { const c = caretRect(r.cloneRange()), b = rich.getBoundingClientRect(); return c.top - b.top < c.height * 0.9 + 4 || atStart(rich, r); }
    function onLastLine(rich, r) { const c = caretRect(r.cloneRange()), b = rich.getBoundingClientRect(); return b.bottom - c.bottom < c.height * 0.9 + 4 || atEnd(rich, r); }
    function neighbourRich(rich, d) { const all = [...canvas.querySelectorAll('[data-rp-rich]')].filter((x) => x.isContentEditable || x.getAttribute('contenteditable') === 'plaintext-only'); const i = all.indexOf(rich); return all[i + d] || null; }

    function refresh(parent, focusOn, atEnd) {
      if (parent === root || !parent.el) draw(); else redraw(parent);
      if (focusOn) {
        if (focusOn.clearText) { richOf(focusOn).forEach((x) => { x.innerHTML = ''; }); sync(focusOn); delete focusOn.clearText; }
        focusNode(focusOn, atEnd);
      }
      changed();
    }

    // Insert a new block after n (same parent), with text.
    function addAfter(n, name, html) {
      flush();
      const b = fromMarkup(name === 'core/list-item' ? '<!-- wp:list-item -->\n<li></li>\n<!-- /wp:list-item -->' : tpl(name))[0];
      insert(n.parent, n.parent.blocks.indexOf(n) + 1, b);
      place1(b);
      if (html) { richOf(b)[0].innerHTML = html; sync(b); }
      focusNode(b);
      changed();
      say(title(b) + ' block added');
      return b;
    }
    // Put a freshly inserted block's element into the canvas next to its siblings (no full redraw).
    function place1(b) {
      const p = b.parent, k = p.blocks.indexOf(b);
      const el = render(b);
      const prev = p.blocks[k - 1], next = p.blocks[k + 1];
      if (next && next.el && next.el.isConnected) next.el.before(el);
      else if (prev && prev.el && prev.el.isConnected) prev.el.after(el);
      else if (p === root) canvas.append(el);
      else { redraw(p); return; }
      if (p !== root && RICH[p.name] === '') el.setAttribute('contenteditable', 'false');
      after();
    }

    function split(n, rich) {
      const s = idoc.getSelection();
      const r = s.getRangeAt(0);
      r.deleteContents();
      // Enter on an empty last list item leaves the list (or goes up a level).
      if (n.name === 'core/list-item' && !rich.textContent.trim() && !n.blocks.length && n.parent.blocks[n.parent.blocks.length - 1] === n) {
        const list = n.parent;
        if (list.parent && list.parent.name === 'core/list-item') { outdent(n); return; }
        flush();
        const lp = list.parent, lk = lp.blocks.indexOf(list);
        detach(n);
        if (n.el) n.el.remove();
        if (!list.blocks.length) { detach(list); if (list.el) list.el.remove(); }
        const para = fromMarkup(P())[0];
        insert(lp, list.parent ? lk + 1 : lk, para);
        place1(para);
        focusNode(para);
        changed();
        return;
      }
      // Enter on an empty last paragraph in a quote leaves the quote.
      if (n.name === 'core/paragraph' && !rich.textContent.trim() && n.parent.name === 'core/quote' && n.parent.blocks.length > 1 && n.parent.blocks[n.parent.blocks.length - 1] === n) {
        flush();
        const q = n.parent;
        detach(n);
        if (n.el) n.el.remove();
        insert(q.parent, q.parent.blocks.indexOf(q) + 1, n);
        place1(n);
        focusNode(n);
        changed();
        return;
      }
      const tail = idoc.createRange();
      tail.setStart(r.endContainer, r.endOffset);
      // A list item's nested list stays with the first half.
      const nested = n.blocks.length && n.blocks[0].el && n.blocks[0].el.parentNode === rich ? n.blocks[0].el : null;
      if (nested) tail.setEndBefore(nested); else tail.setEnd(rich, rich.childNodes.length);
      const div = idoc.createElement('div');
      div.append(tail.extractContents());
      div.querySelectorAll('strong:empty,em:empty,b:empty,i:empty,a:empty,span:empty,code:empty,s:empty').forEach((x) => x.remove());
      const html = div.innerHTML;
      dirty(n);
      flush();
      // The second half keeps the block's settings; Enter at the end of a heading starts a paragraph.
      let b;
      if (n.name === 'core/list-item') b = fromMarkup('<!-- wp:list-item -->\n<li></li>\n<!-- /wp:list-item -->')[0];
      else if (html && (n.name === 'core/heading' || n.name === 'core/paragraph')) b = copyOf(n);
      else b = fromMarkup(P())[0];
      insert(n.parent, n.parent.blocks.indexOf(n) + 1, b);
      place1(b);
      const rb = richOf(b)[0];
      if (rb) { rb.innerHTML = html; sync(b); }
      focusNode(b);
      changed();
    }

    function prevFlow(n) {
      const p = n.parent, b = p.blocks[p.blocks.indexOf(n) - 1];
      if (!b) return null;
      if (b.name === 'core/list' && n.name === 'core/paragraph') return b.blocks[b.blocks.length - 1] || null;
      if (b.name === 'core/list-item') return n.name === 'core/list-item' ? b : null;
      return FLOW.includes(b.name) ? b : null;
    }
    function nextFlow(n) { const p = n.parent, b = p.blocks[p.blocks.indexOf(n) + 1]; return b && FLOW.includes(b.name) && (b.name !== 'core/list-item') === (n.name !== 'core/list-item') ? b : null; }
    // Backspace at the start of a text block.
    function joinBack(n, rich) {
      flush();
      const prev = prevFlow(n);
      if (prev) { join(prev, n); return true; }
      const p = n.parent, k = p.blocks.indexOf(n);
      if (n.name === 'core/list-item' && k === 0 && p.parent && p.parent.name === 'core/list-item') { outdent(n); return true; }
      if (n.name === 'core/list-item' && k === 0 && p.parent && !n.blocks.length) {
        const lp = p.parent, lk = lp.blocks.indexOf(p);
        const para = fromMarkup(P(rich.innerHTML))[0];
        detach(n);
        if (!p.blocks.length) detach(p);
        insert(lp, lk, para);
        refresh(lp, para);
        return true;
      }
      const empty = !rich.textContent && !rich.querySelector('img');
      if (empty && (p.blocks.length > 1)) { removeNode(n, true); return true; }
      if (k > 0) { select(p.blocks[k - 1], { scroll: true }); rich.blur(); return true; }
      return false;
    }
    // Move b's text onto the end of a, then remove b; the caret goes to the join.
    function join(a, b) {
      const ra = richOf(a)[0], rb = richOf(b)[0];
      if (!ra || !rb) return;
      const nestedA = a.blocks.length && a.blocks[0].el && a.blocks[0].el.parentNode === ra ? a.blocks[0].el : null;
      const marker = idoc.createElement('span');
      if (nestedA) ra.insertBefore(marker, nestedA); else ra.append(marker);
      marker.after(...[...rb.childNodes].filter((x) => !(x.nodeType === 1 && x.hasAttribute('data-rp'))));
      // b's nested list items move under a.
      const kids = b.blocks.slice();
      kids.forEach((list) => {
        detach(list);
        let sub = a.blocks.find((x) => x.name === 'core/list');
        if (a.name !== 'core/list-item') insert(a.parent, a.parent.blocks.indexOf(a) + 1, list);
        else if (!sub) insert(a, a.blocks.length, list);
        else list.blocks.slice().forEach((it) => { detach(it); insert(sub, sub.blocks.length, it); });
      });
      detach(b);
      if (b.el) b.el.remove();
      const holder = marker.parentNode, at = [...holder.childNodes].indexOf(marker);
      marker.remove();
      if (kids.length) { sync(a); redraw(a.parent); focusNode(a, true); }
      else { caretAt(ra, holder, at); sync(a); select(a); }
      after();
      changed();
    }

    // "# " heading, "- " list, "1. " numbered, "> " quote — typed at the start of a paragraph.
    function markdown(n, rich) {
      const map = { '#': 1, '##': 2, '###': 3, '####': 4, '#####': 5, '######': 6, '-': 'ul', '*': 'ul', '1.': 'ol', '1)': 'ol', '>': 'quote' };
      const r = idoc.getSelection().getRangeAt(0);
      const before = fragText(rich, r, true);
      const to = map[before];
      if (!to) return false;
      const pre = idoc.createRange();
      pre.selectNodeContents(rich);
      pre.setEnd(r.startContainer, r.startOffset);
      pre.deleteContents();
      const rest = rich.innerHTML;
      flush();
      let b;
      if (typeof to === 'number') b = fromMarkup('<!-- wp:heading' + (to !== 2 ? ' {"level":' + to + '}' : '') + ' -->\n<h' + to + ' class="wp-block-heading">' + rest + '</h' + to + '>\n<!-- /wp:heading -->')[0];
      else if (to === 'quote') b = fromMarkup(tpl('core/quote').replace('<p></p>', '<p>' + rest + '</p>'))[0];
      else b = fromMarkup('<!-- wp:list' + (to === 'ol' ? ' {"ordered":true}' : '') + ' -->\n<' + to + ' class="wp-block-list"><!-- wp:list-item -->\n<li>' + rest + '</li>\n<!-- /wp:list-item --></' + to + '>\n<!-- /wp:list -->')[0];
      replaceNode(n, [b]);
      focusNode(typeof to === 'number' ? b : b.blocks[0], false);
      return true;
    }
    function shortcutEnter(n, rich) {
      const t = rich.textContent.trim();
      if (t === '---' || t === '***') { flush(); const b = fromMarkup(tpl('core/separator'))[0]; replaceNode(n, [b]); addAfter(b, 'core/paragraph'); return true; }
      if (t === '```') { flush(); const b = fromMarkup(tpl('core/code'))[0]; replaceNode(n, [b]); focusNode(b); return true; }
      return false;
    }

    // ---------------------------------------------------------------- inline formats
    // Formats are real elements (<strong>, <em>, <s>, <code>), as WordPress saves them.
    function fmt(cmd) { wrapInline({ bold: 'strong', italic: 'em', strikeThrough: 's' }[cmd] || cmd); }
    function wrapInline(tag) {
      const s = idoc.getSelection();
      if (!s.rangeCount) return;
      const r = s.getRangeAt(0);
      const rich = richAt(r.commonAncestorContainer.nodeType === 1 ? r.commonAncestorContainer : r.commonAncestorContainer.parentElement);
      if (!rich) return;
      const alias = { strong: 'strong,b', em: 'em,i', s: 's,strike,del', code: 'code' }[tag] || tag;
      const start = r.startContainer.nodeType === 1 ? r.startContainer : r.startContainer.parentElement;
      const inside = start.closest(alias);
      const nr = idoc.createRange();
      if (inside && rich.contains(inside) && inside !== rich) {
        const kids = [...inside.childNodes];
        inside.replaceWith(...kids);
        if (kids.length) { nr.setStartBefore(kids[0]); nr.setEndAfter(kids[kids.length - 1]); }
      } else if (!r.collapsed) {
        const el = idoc.createElement(tag);
        const frag = r.extractContents();
        frag.querySelectorAll(alias).forEach((x) => x.replaceWith(...x.childNodes));
        el.append(frag);
        r.insertNode(el);
        nr.selectNodeContents(el);
      } else return;
      s.removeAllRanges();
      s.addRange(nr);
      if (sel) dirty(sel);
    }
    function linkUi(anchor) {
      const s = idoc.getSelection();
      if (!s.rangeCount || !sel) return;
      const saved = s.getRangeAt(0).cloneRange();
      const node = saved.commonAncestorContainer;
      const existing = (node.nodeType === 1 ? node : node.parentElement).closest('a');
      const url = h('input', { type: 'url', class: 'rp-be-input', placeholder: 'Paste URL or type to search', value: existing ? existing.getAttribute('href') || '' : '', 'aria-label': 'Link address' });
      const newTab = h('input', { type: 'checkbox', checked: !!(existing && existing.getAttribute('target') === '_blank') });
      const apply = () => {
        const v = url.value.trim();
        closePop();
        const ss = idoc.getSelection(); ss.removeAllRanges(); ss.addRange(saved);
        if (existing) {
          if (!v) existing.replaceWith(...existing.childNodes); else { existing.setAttribute('href', v); if (newTab.checked) { existing.setAttribute('target', '_blank'); existing.setAttribute('rel', 'noreferrer noopener'); } else { existing.removeAttribute('target'); existing.removeAttribute('rel'); } }
        } else if (v) {
          if (saved.collapsed) { const a = idoc.createElement('a'); a.href = v; a.textContent = v; saved.insertNode(a); } else idoc.execCommand('createLink', false, v);
          const made = [...richOf(sel)].flatMap((x) => [...x.querySelectorAll('a[href]')]).filter((a) => a.getAttribute('href') === v);
          if (newTab.checked) made.forEach((a) => { a.setAttribute('target', '_blank'); a.setAttribute('rel', 'noreferrer noopener'); });
        }
        dirty(sel);
        const rich = richOf(sel)[0]; if (rich) rich.focus();
      };
      url.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); apply(); } if (e.key === 'Escape') { e.preventDefault(); closePop(); } });
      openPop(anchor, 'link', [h('div', { class: 'rp-be-link' }, [url, h('button', { type: 'button', class: 'button button-primary', text: 'Apply', onclick: apply })]), h('label', { class: 'rp-be-check' }, [newTab, ' Open in new tab']), existing ? h('button', { type: 'button', class: 'button-link-delete', text: 'Remove link', onclick: () => { url.value = ''; apply(); } }) : null]);
      url.focus();
    }

    // ---------------------------------------------------------------- structure ops
    function removeNode(n, focusPrev) {
      flush();
      const p = n.parent, k = p.blocks.indexOf(n);
      detach(n);
      if (n.el) n.el.remove();
      if (p !== root && !p.blocks.length && ['core/list', 'core/buttons', 'core/quote'].includes(p.name) && p.parent) { removeNode(p, focusPrev); return; }
      if (p !== root && !p.blocks.length) redraw(p);
      if (!root.blocks.length) { insert(root, 0, fromMarkup(P())[0]); draw(); }
      const to = p.blocks[k - 1] || p.blocks[k] || (p === root ? null : p);
      if (focusPrev && to) focusNode(to, true); else select(to || null);
      after();
      changed();
      say(title(n) + ' block removed');
    }
    function replaceNode(n, list) {
      const p = n.parent, k = p.blocks.indexOf(n);
      detach(n);
      list.forEach((b, i) => insert(p, k + i, b));
      if (p === root && n.el) { const els = list.map(render); n.el.replaceWith(...els); after(); } else redraw(p);
      changed();
    }
    function moveBy(n, d) {
      flush();
      const p = n.parent, k = p.blocks.indexOf(n), j = k + d;
      if (j < 0 || j >= p.blocks.length) return;
      detach(n);
      insert(p, j, n);
      const other = p.blocks[d < 0 ? j + 1 : j - 1];
      if (n.el && other && other.el) { if (d < 0) other.el.before(n.el); else other.el.after(n.el); after(); } else refresh(p);
      select(n, { scroll: true });
      changed();
      say(title(n) + ' moved ' + (d < 0 ? 'up' : 'down') + ', position ' + (j + 1) + ' of ' + p.blocks.length);
    }
    function moveTo(n, p, k) {
      flush();
      for (let x = p; x; x = x.parent) if (x === n) return; // not into itself
      const from = n.parent;
      if (from === p && from.blocks.indexOf(n) < k) k--;
      detach(n);
      insert(p, k, n);
      if (n.el) n.el.remove();
      if (from !== root && !from.blocks.length) redraw(from);
      place1(n);
      select(n);
      changed();
      say(title(n) + ' moved');
    }
    function duplicate(n) { flush(); const b = copyOf(n); insert(n.parent, n.parent.blocks.indexOf(n) + 1, b); place1(b); select(b, { scroll: true }); changed(); say(title(n) + ' duplicated'); }
    function insertNew(item, target, replace) {
      flush();
      const blocks = fromMarkup(item.markup);
      let p, k;
      if (target) { p = target.parent; k = target.index; } else if (sel) { p = sel.parent; k = p.blocks.indexOf(sel) + 1; } else { p = root; k = root.blocks.length; }
      const name = blocks[0] ? blocks[0].name : '';
      // An empty paragraph is replaced by what is inserted.
      const empty = (replace || (sel && !target && sel.name === 'core/paragraph' && !(richOf(sel)[0] || {}).textContent)) && sel && fits(sel.parent, name);
      if (empty) { p = sel.parent; k = p.blocks.indexOf(sel); detach(sel); if (sel.el) sel.el.remove(); }
      while (!fits(p, name) && p !== root) { k = p.parent.blocks.indexOf(p) + 1; p = p.parent; }
      blocks.forEach((b, i) => { insert(p, k + i, b); place1(b); });
      const b = blocks[0];
      if (!b) return;
      const firstRich = (x) => { if (richOf(x).length) return x; for (const c of x.blocks) { const r = firstRich(c); if (r) return r; } return null; };
      const f = firstRich(b);
      if (f) focusNode(f); else select(b, { scroll: true });
      changed();
      say(item.title + (item.section ? ' section inserted' : ' block inserted'));
      if (b.name === 'core/image' && !item.section) chooseImage(b);
    }

    // Transforms between text blocks.
    function textOf(n) { const r = richOf(n)[0]; return r ? r.innerHTML : ''; }
    function transforms(n) {
      const out = [];
      const t = textOf(n);
      const tx = (name, label, fn) => out.push({ name, title: label, icon: iconFor({ name }), run: fn });
      const toPara = (html) => fromMarkup(P(html))[0];
      const allText = () => { const items = []; walk(n, (c) => { if (FLOW.includes(c.name) && richOf(c)[0]) items.push(richOf(c)[0].innerHTML.replace(/<ul[\s\S]*$|<ol[\s\S]*$/i, '')); }); if (FLOW.includes(n.name)) items.unshift(t); return items.length ? items : [t]; };
      if (['core/paragraph', 'core/heading', 'core/preformatted', 'core/verse', 'core/code'].includes(n.name)) {
        if (n.name !== 'core/paragraph') tx('core/paragraph', 'Paragraph', () => [toPara(n.name === 'core/code' ? esc(richOf(n)[0].textContent) : t.replace(/\n/g, '<br>'))]);
        if (n.name !== 'core/heading') tx('core/heading', 'Heading', () => fromMarkup('<!-- wp:heading -->\n<h2 class="wp-block-heading">' + t + '</h2>\n<!-- /wp:heading -->'));
        tx('core/list', 'List', () => fromMarkup('<!-- wp:list -->\n<ul class="wp-block-list">' + t.split(/<br\s*\/?>/).map((x) => '<!-- wp:list-item -->\n<li>' + x + '</li>\n<!-- /wp:list-item -->').join('') + '</ul>\n<!-- /wp:list -->'));
        tx('core/quote', 'Quote', () => fromMarkup(tpl('core/quote').replace('<p></p>', '<p>' + t + '</p>')));
        if (n.name !== 'core/code') tx('core/code', 'Code', () => fromMarkup('<!-- wp:code -->\n<pre class="wp-block-code"><code>' + esc(richOf(n)[0].textContent) + '</code></pre>\n<!-- /wp:code -->'));
        if (n.name !== 'core/preformatted') tx('core/preformatted', 'Preformatted', () => fromMarkup('<!-- wp:preformatted -->\n<pre class="wp-block-preformatted">' + t + '</pre>\n<!-- /wp:preformatted -->'));
      }
      if (n.name === 'core/list' || n.name === 'core/quote') tx('core/paragraph', 'Paragraphs', () => allText().map(toPara));
      if (n.name === 'core/group' && n.blocks.length) tx('core/group', 'Ungroup', () => n.blocks.map(copyOf));
      if (n.name !== 'core/group') tx('core/group', 'Group', () => { const g = fromMarkup('<!-- wp:group {"layout":{"type":"constrained"}} -->\n<div class="wp-block-group"></div>\n<!-- /wp:group -->')[0]; insert(g, 0, copyOf(n)); return [g]; });
      if (n.name === 'core/group' || n.name === 'core/columns') tx('core/columns', 'Columns (one per block)', () => { const c = fromMarkup('<!-- wp:columns -->\n<div class="wp-block-columns"></div>\n<!-- /wp:columns -->')[0]; n.blocks.forEach((x, i) => { const col = fromMarkup('<!-- wp:column -->\n<div class="wp-block-column"></div>\n<!-- /wp:column -->')[0]; insert(col, 0, copyOf(x)); insert(c, i, col); }); return [c]; });
      return out;
    }
    function openSwitch(anchor, n) {
      flush();
      const list = transforms(n);
      const items = list.map((t) => h('button', { type: 'button', class: 'rp-be-item', role: 'menuitem', html: t.icon + '<span>' + esc(t.title) + '</span>', onclick: () => { closePop(); const made = t.run(); replaceNode(n, made); const f = made[0]; focusNode(f.blocks.length && !richOf(f).length ? f.blocks[0] : f); say('Changed to ' + t.title); } }));
      openPop(anchor, 'menu', [h('div', { class: 'rp-be-pop-title', text: title(n) + (pluginTypes[n.name] && pluginTypes[n.name].description ? ' — ' + pluginTypes[n.name].description : '') }), items.length ? h('div', { role: 'menu', class: 'rp-be-menu' }, items) : h('p', { class: 'rp-be-muted', text: 'No other block types for this one.' })]);
      const b = pop.querySelector('.rp-be-item'); if (b) b.focus();
    }
    function openMore(anchor, n) {
      const k = isMac ? '⌘' : 'Ctrl+';
      const item = (label, keys, fn, cls) => h('button', { type: 'button', class: 'rp-be-item ' + (cls || ''), role: 'menuitem', onclick: () => { closePop(); fn(); } }, [h('span', { text: label }), keys ? h('kbd', { text: keys }) : null]);
      openPop(anchor, 'menu', [h('div', { role: 'menu', class: 'rp-be-menu' }, [
        item('Duplicate', k + 'Shift+D', () => duplicate(n)),
        item('Add before', k + 'Alt+T', () => openInserter(tools, { parent: n.parent, index: n.parent.blocks.indexOf(n) })),
        item('Add after', k + 'Alt+Y', () => openInserter(tools, { parent: n.parent, index: n.parent.blocks.indexOf(n) + 1 })),
        item('Copy block', '', () => { flush(); copyText(serialize(n)); say('Copied'); }),
        item('Edit as HTML', '', () => editHtml(n)),
        n.name !== 'core/group' ? item('Group', '', () => { const g = transforms(n).find((t) => t.title === 'Group'); replaceNode(n, g.run()); }) : null,
        item('Remove ' + title(n), 'Shift+Alt+Z', () => removeNode(n, true), 'is-danger'),
      ])]);
      const b = pop.querySelector('.rp-be-item'); if (b) b.focus();
    }
    function copyText(t) { if (navigator.clipboard) navigator.clipboard.writeText(t).catch(() => {}); }
    function editHtml(n) {
      flush();
      const area = h('textarea', { class: 'rp-be-code', rows: 14, spellcheck: 'false', 'aria-label': 'Block markup' });
      area.value = serialize(n);
      const msg = h('p', { class: 'rp-be-muted' });
      openPop(tools, 'html', [h('div', { class: 'rp-be-pop-title', text: 'Edit ' + title(n) + ' as HTML' }), area, msg, h('div', { class: 'rp-be-row' }, [h('button', { type: 'button', class: 'button button-primary', text: 'Apply', onclick: () => { const made = fromMarkup(area.value).filter((b) => b.name !== null || b.inner.join('').trim()); if (!made.length) { msg.textContent = 'Nothing to insert.'; return; } closePop(); replaceNode(n, made); select(made[0]); } }), h('button', { type: 'button', class: 'button', text: 'Cancel', onclick: closePop })])], true);
      area.focus();
    }

    // ---------------------------------------------------------------- block settings
    const setAttr = (n, k, v) => { if (v === '' || v === undefined || v === null || (typeof v === 'object' && !Array.isArray(v) && !Object.keys(v).length)) delete n.attrs[k]; else n.attrs[k] = v; touch(n); };
    function setStyleAttr(n, path, v) {
      const st = JSON.parse(JSON.stringify(n.attrs.style || {}));
      let o = st;
      for (let i = 0; i < path.length - 1; i++) o = o[path[i]] = o[path[i]] || {};
      if (v === '' || v === null || v === undefined) delete o[path[path.length - 1]]; else o[path[path.length - 1]] = v;
      const prune = (x) => { Object.keys(x).forEach((k) => { if (x[k] && typeof x[k] === 'object') { prune(x[k]); if (!Object.keys(x[k]).length) delete x[k]; } }); };
      prune(st);
      setAttr(n, 'style', st);
    }
    // Inline styles written as WordPress writes them ("color:#ff0000"), not as the browser rewrites them.
    function css(el, prop, v) {
      const parts = (el.getAttribute('style') || '').split(';').map((x) => x.trim()).filter(Boolean).filter((x) => x.split(':')[0].trim().toLowerCase() !== prop);
      if (v) parts.push(prop + ':' + String(v).replace(/[;"<>]/g, ''));
      if (parts.length) el.setAttribute('style', parts.join(';')); else el.removeAttribute('style');
    }
    // A change that shows in the saved HTML is made on the canvas element and read back.
    function onEl(n, fn) {
      if (kind(n) === 'static' && n.el) { fn(n.el); sync(n); } else { touch(n); redraw(n); }
      changed();
      place();
    }
    function setTextAlign(n, a) {
      flush();
      const key = ALIGN_ATTR[n.name];
      setAttr(n, key, a);
      onEl(n, (el) => { ['left', 'center', 'right'].forEach((x) => el.classList.remove('has-text-align-' + x)); if (a) el.classList.add('has-text-align-' + a); });
      buildTools();
    }
    function setLevel(n, lv) {
      flush();
      setAttr(n, 'level', lv === 2 ? '' : lv);
      const el = n.el, nn = idoc.createElement('h' + lv);
      [...el.attributes].forEach((a) => nn.setAttribute(a.name, a.value));
      nn.append(...el.childNodes);
      el.replaceWith(nn);
      n.el = nn;
      sync(n);
      changed();
      buildPanel();
    }
    function setOrdered(n, on) {
      flush();
      setAttr(n, 'ordered', on ? true : '');
      const el = n.el, nn = idoc.createElement(on ? 'ol' : 'ul');
      [...el.attributes].forEach((a) => nn.setAttribute(a.name, a.value));
      nn.append(...el.childNodes);
      el.replaceWith(nn);
      n.el = nn;
      sync(n);
      changed();
      buildTools();
    }
    function indent(n) {
      flush();
      const p = n.parent, k = p.blocks.indexOf(n), prev = p.blocks[k - 1];
      if (!prev) return;
      let sub = prev.blocks.find((b) => b.name === 'core/list');
      if (!sub) { sub = fromMarkup('<!-- wp:list' + (p.attrs.ordered ? ' {"ordered":true}' : '') + ' -->\n<' + (p.attrs.ordered ? 'ol' : 'ul') + ' class="wp-block-list"></' + (p.attrs.ordered ? 'ol' : 'ul') + '>\n<!-- /wp:list -->')[0]; insert(prev, prev.blocks.length, sub); }
      detach(n);
      insert(sub, sub.blocks.length, n);
      redraw(p);
      focusNode(n, true);
      changed();
    }
    function outdent(n) {
      flush();
      const list = n.parent, item = list.parent;
      if (!item || item.name !== 'core/list-item') return;
      const outer = item.parent, k = outer.blocks.indexOf(item);
      // Items after it move under it.
      const after1 = list.blocks.slice(list.blocks.indexOf(n) + 1);
      detach(n);
      insert(outer, k + 1, n);
      if (after1.length) { let sub = n.blocks.find((b) => b.name === 'core/list'); if (!sub) { const ol = !!list.attrs.ordered; sub = fromMarkup('<!-- wp:list' + (ol ? ' {"ordered":true}' : '') + ' -->\n<' + (ol ? 'ol' : 'ul') + ' class="wp-block-list"></' + (ol ? 'ol' : 'ul') + '>\n<!-- /wp:list -->')[0]; insert(n, n.blocks.length, sub); } after1.forEach((x) => { detach(x); insert(sub, sub.blocks.length, x); }); }
      if (!list.blocks.length) detach(list);
      redraw(outer);
      focusNode(n, true);
      changed();
    }
    function tableOp(n, op) {
      flush();
      onEl(n, (el) => {
        const rows = [...el.querySelectorAll('tbody tr')];
        if (!rows.length) return;
        const s = idoc.getSelection();
        const cell = s.rangeCount ? (s.anchorNode && (s.anchorNode.nodeType === 1 ? s.anchorNode : s.anchorNode.parentElement).closest('td,th')) : null;
        let ri = cell && cell.closest('tbody') ? rows.indexOf(cell.closest('tr')) : rows.length - 1;
        if (ri < 0) ri = rows.length - 1;
        const ci = cell && el.contains(cell) ? [...cell.parentNode.children].indexOf(cell) : rows[0].children.length - 1;
        const all = [...el.querySelectorAll('tr')];
        if (op === 'row+') { const r = rows[ri].cloneNode(true); [...r.children].forEach((c) => { c.innerHTML = ''; }); rows[ri].after(r); }
        if (op === 'row-' && rows.length > 1) rows[ri].remove();
        if (op === 'col+') all.forEach((r) => { const c = r.children[ci]; if (c) { const x = c.cloneNode(false); c.after(x); } });
        if (op === 'col-' && rows[0].children.length > 1) all.forEach((r) => { if (r.children[ci]) r.children[ci].remove(); });
      });
      redraw(n);
    }
    function toggleCaption(n) {
      flush();
      const caps = richOf(n);
      onEl(n, (el) => { if (caps.length) caps.forEach((c) => c.remove()); else { const c = idoc.createElement('figcaption'); c.className = 'wp-element-caption'; el.append(c); } });
      redraw(n);
      const c = richOf(n)[0];
      if (c) { c.focus(); }
      buildTools();
    }
    function rememberImage(m) { if (cfg.images && !cfg.images.some((x) => x.id === m.id)) cfg.images.unshift({ id: m.id, title: m.title, url: m.url, alt: m.alt }); }
    async function chooseImage(n) {
      if (!window.rpMedia) return;
      const m = await window.rpMedia.open({ type: 'image', title: 'Choose an image', button: 'Use this image' }).catch(() => null);
      if (!m) return;
      rememberImage(m);
      setImage(n, m);
    }
    function setImage(n, m) {
      flush();
      setAttr(n, 'id', m.id || '');
      if (!n.attrs.sizeSlug) n.attrs.sizeSlug = 'large';
      onEl(n, (el) => {
        el.querySelectorAll('[data-rp-ui]').forEach((x) => x.remove());
        let img = el.querySelector('img');
        if (!img) { img = idoc.createElement('img'); el.prepend(img); }
        img.setAttribute('src', m.url);
        if (!img.getAttribute('alt') && m.alt) img.setAttribute('alt', m.alt);
        if (!img.hasAttribute('alt')) img.setAttribute('alt', '');
        [...img.classList].filter((c) => c.startsWith('wp-image-')).forEach((c) => img.classList.remove(c));
        if (m.id) img.classList.add('wp-image-' + m.id);
        if (!el.classList.contains('size-' + n.attrs.sizeSlug)) el.classList.add('size-' + n.attrs.sizeSlug);
      });
      buildPanel();
    }
    async function chooseCover(n) {
      if (!window.rpMedia) return;
      const m = await window.rpMedia.open({ type: 'image', title: 'Choose a background image', button: 'Use this image' }).catch(() => null);
      if (!m) return;
      flush();
      setAttr(n, 'url', m.url);
      setAttr(n, 'id', m.id || '');
      onEl(n, (el) => {
        el.removeAttribute('data-rp-empty');
        let img = [...el.children].find((x) => x.classList.contains('wp-block-cover__image-background'));
        if (!img) { img = idoc.createElement('img'); img.className = 'wp-block-cover__image-background'; img.setAttribute('alt', ''); img.setAttribute('data-object-fit', 'cover'); const span = el.querySelector('.wp-block-cover__background'); if (span) span.after(img); else el.prepend(img); }
        img.setAttribute('src', m.url);
        [...img.classList].filter((c) => c.startsWith('wp-image-')).forEach((c) => img.classList.remove(c));
        if (m.id) img.classList.add('wp-image-' + m.id);
      });
    }
    function htmlPreview(n) {
      if (n.showHtml) {
        const box = idoc.createElement('div');
        box.className = 'rp-html-preview';
        box.setAttribute('data-rp-wrap', '');
        box.setAttribute('data-rp', n.id);
        box.innerHTML = n.inner.join('');
        n.el.replaceWith(box);
        n.el = box;
        box.setAttribute('data-rp-sel', '');
      } else redraw(n);
      fit();
    }
    function convertFree(n) {
      flush();
      const made = htmlToBlocks(n.inner.join(''), true);
      if (made.length) { replaceNode(n, made); select(made[0]); }
    }

    // Colours: the theme's palette (design tokens) first, any colour after; saved as WordPress does.
    function colorRow(label, cur, onpick) {
      const row = h('div', { class: 'rp-be-swatches', role: 'group', 'aria-label': label });
      (cfg.tokens && cfg.tokens.colors || []).forEach((c) => row.append(h('button', { type: 'button', class: 'rp-be-swatch' + (cur === c.css ? ' is-on' : ''), title: c.name.replace(/^--/, '') + ' ' + c.value, 'aria-label': c.name.replace(/^--/, ''), 'aria-pressed': String(cur === c.css), style: 'background:' + c.value, onclick: () => onpick(c.css) })));
      const custom = h('input', { type: 'color', 'aria-label': label + ': any colour', value: /^#[0-9a-f]{6}$/i.test(cur || '') ? cur : '#000000', onchange: (e) => onpick(e.target.value) });
      row.append(custom, h('button', { type: 'button', class: 'button-link', text: 'Clear', onclick: () => onpick('') }));
      return h('div', { class: 'rp-be-field' }, [h('span', { class: 'rp-be-label', text: label }), row]);
    }
    function setColor(n, which, v) {
      flush();
      setStyleAttr(n, ['color', which], v);
      const prop = which === 'text' ? 'color' : 'background-color';
      const cls = which === 'text' ? 'has-text-color' : 'has-background';
      const slug = which === 'text' ? 'textColor' : 'backgroundColor';
      onEl(n, (el) => {
        const t = n.name === 'core/button' ? el.querySelector('.wp-block-button__link') || el : el;
        if (n.attrs[slug]) { t.classList.remove('has-' + n.attrs[slug] + (which === 'text' ? '-color' : '-background-color')); delete n.attrs[slug]; }
        css(t, prop, v); if (v) t.classList.add(cls); else t.classList.remove(cls);
      });
      buildPanel();
    }
    function setFontSize(n, v) {
      flush();
      if (n.attrs.fontSize) { const old = n.attrs.fontSize; onEl(n, (el) => el.classList.remove('has-' + old + '-font-size')); delete n.attrs.fontSize; }
      setStyleAttr(n, ['typography', 'fontSize'], v);
      onEl(n, (el) => css(el, 'font-size', v));
      buildPanel();
    }
    function setPadding(n, v) {
      flush();
      setStyleAttr(n, ['spacing', 'padding'], v ? { top: v, right: v, bottom: v, left: v } : '');
      onEl(n, (el) => { const t = n.name === 'core/button' ? el.querySelector('.wp-block-button__link') || el : el; ['top', 'right', 'bottom', 'left'].forEach((side) => css(t, 'padding-' + side, v)); });
    }
    function setWide(n, a) {
      flush();
      setAttr(n, 'align', a);
      onEl(n, (el) => { ['wide', 'full', 'left', 'right', 'center'].forEach((x) => el.classList.remove('align' + x)); if (a) el.classList.add('align' + a); });
      buildPanel();
    }
    function setAnchor(n, v) {
      flush();
      v = v.trim().replace(/[^A-Za-z0-9_-]/g, '-');
      setAttr(n, 'anchor', v);
      onEl(n, (el) => { if (v) el.id = v; else el.removeAttribute('id'); });
    }
    function setClasses(n, v) {
      flush();
      const old = (n.attrs.className || '').split(/\s+/).filter(Boolean);
      const nw = v.split(/\s+/).filter((c) => /^[A-Za-z_-][A-Za-z0-9_-]*$/.test(c));
      setAttr(n, 'className', nw.join(' '));
      onEl(n, (el) => { old.forEach((c) => el.classList.remove(c)); nw.forEach((c) => el.classList.add(c)); });
    }

    function field(label, input, help) { return h('div', { class: 'rp-be-field' }, [h('label', { class: 'rp-be-label' }, [label, input]), help ? h('p', { class: 'rp-be-muted', text: help }) : null]); }
    function section(name, kids, open) { const d = h('details', { class: 'rp-be-sec', open: open !== false }, [h('summary', { text: name })].concat(kids)); return d; }

    function buildPanel() {
      panelIn.replaceChildren();
      const n = sel;
      // Another block chosen: back to the top of the side column, where its settings are.
      if (n !== panelFor) { panelFor = n; if (side && side.scrollTop > 0) side.scrollTop = 0; }
      if (!n) { panelIn.append(h('p', { class: 'rp-be-muted', text: 'Select a block to see its settings.' })); return; }
      const t = pluginTypes[n.name];
      panelIn.append(h('div', { class: 'rp-be-head', html: iconFor(n) + '<div><strong>' + esc(title(n)) + '</strong>' + (t && t.description ? '<p class="rp-be-muted">' + esc(t.description) + '</p>' : '') + '</div>' }));
      const st = n.attrs.style || {};
      if (n.name === 'core/heading') {
        const s = h('select', { onchange: (e) => setLevel(n, +e.target.value) });
        [1, 2, 3, 4, 5, 6].forEach((i) => s.append(h('option', { value: i, text: 'Heading ' + i, selected: (n.attrs.level || 2) === i })));
        panelIn.append(field('Level', s));
      }
      if (n.name === 'core/image') {
        const img = n.el && n.el.querySelector('img');
        const alt = h('textarea', { rows: 2, onchange: (e) => { flush(); onEl(n, (el) => { const i = el.querySelector('img'); if (i) i.setAttribute('alt', e.target.value); }); } });
        alt.value = img ? img.getAttribute('alt') || '' : '';
        panelIn.append(img && img.getAttribute('src') ? h('img', { src: img.getAttribute('src'), class: 'rp-be-thumb', alt: '' }) : null, h('button', { type: 'button', class: 'button', text: img && img.getAttribute('src') ? 'Replace image' : 'Choose image', onclick: () => chooseImage(n) }), field('Alternative text', alt, 'Describe the image for people who can\'t see it. Leave empty if it is decorative.'));
        const link = n.el && n.el.querySelector(':scope > a');
        const lk = h('input', { type: 'url', value: link ? link.getAttribute('href') || '' : '', placeholder: 'https://', onchange: (e) => { flush(); const v = e.target.value.trim(); setAttr(n, 'linkDestination', v ? 'custom' : 'none'); setAttr(n, 'href', v); onEl(n, (el) => { const i = el.querySelector('img'); const a = el.querySelector(':scope > a'); if (!v) { if (a) a.replaceWith(...a.childNodes); } else if (a) a.setAttribute('href', v); else if (i) { const x = idoc.createElement('a'); x.setAttribute('href', v); i.replaceWith(x); x.append(i); } }); } });
        panelIn.append(field('Link to', lk));
      }
      if (n.name === 'core/button') {
        const a = n.el && n.el.querySelector('.wp-block-button__link');
        const url = h('input', { type: 'url', value: a ? a.getAttribute('href') || '' : '', placeholder: 'https://', onchange: (e) => { flush(); onEl(n, (el) => { const x = el.querySelector('.wp-block-button__link'); if (x) { if (e.target.value.trim()) x.setAttribute('href', e.target.value.trim()); else x.removeAttribute('href'); } }); } });
        const nt = h('input', { type: 'checkbox', checked: !!(a && a.getAttribute('target') === '_blank'), onchange: (e) => { flush(); onEl(n, (el) => { const x = el.querySelector('.wp-block-button__link'); if (!x) return; if (e.target.checked) { x.setAttribute('target', '_blank'); x.setAttribute('rel', 'noreferrer noopener'); } else { x.removeAttribute('target'); x.removeAttribute('rel'); } }); } });
        panelIn.append(field('Link', url), h('label', { class: 'rp-be-check' }, [nt, ' Open in new tab']));
      }
      if (n.name === 'core/cover') {
        const dim = h('input', { type: 'range', min: 0, max: 100, step: 10, value: n.attrs.dimRatio === undefined ? 50 : n.attrs.dimRatio, oninput: (e) => { flush(); const v = +e.target.value; setAttr(n, 'dimRatio', v === 50 ? '' : v); n.attrs.dimRatio = v; onEl(n, (el) => { const s = el.querySelector('.wp-block-cover__background'); if (s) { [...s.classList].filter((c) => /^has-background-dim/.test(c)).forEach((c) => s.classList.remove(c)); if (v) { s.classList.add('has-background-dim'); if (v !== 50) s.classList.add('has-background-dim-' + v); } } }); } });
        const mh = h('input', { type: 'number', min: 0, step: 10, value: n.attrs.minHeight || '', onchange: (e) => { flush(); const v = +e.target.value; setAttr(n, 'minHeight', v || ''); setAttr(n, 'minHeightUnit', v ? 'px' : ''); onEl(n, (el) => css(el, 'min-height', v ? v + 'px' : '')); } });
        panelIn.append(h('button', { type: 'button', class: 'button', text: n.attrs.url ? 'Replace background' : 'Choose background', onclick: () => chooseCover(n) }), field('Overlay opacity', dim), field('Minimum height (px)', mh));
      }
      if (n.name === 'core/spacer') {
        const hv = h('input', { type: 'number', min: 1, step: 4, value: parseInt(n.attrs.height || '100', 10), onchange: (e) => { flush(); const v = Math.max(1, +e.target.value || 100) + 'px'; setAttr(n, 'height', v === '100px' ? '' : v); onEl(n, (el) => css(el, 'height', v)); } });
        panelIn.append(field('Height (px)', hv));
      }
      if (n.name === 'core/columns') {
        const stack = h('input', { type: 'checkbox', checked: n.attrs.isStackedOnMobile !== false, onchange: (e) => { flush(); setAttr(n, 'isStackedOnMobile', e.target.checked ? '' : false); onEl(n, (el) => el.classList.toggle('is-not-stacked-on-mobile', !e.target.checked)); } });
        panelIn.append(h('label', { class: 'rp-be-check' }, [stack, ' Stack on mobile']));
        const c = h('input', { type: 'number', min: 1, max: 6, value: n.blocks.length, onchange: (e) => setColumns(n, Math.max(1, Math.min(6, +e.target.value || 1))) });
        panelIn.append(field('Columns', c));
      }
      if (n.name === 'core/column') {
        const w = h('input', { type: 'text', value: n.attrs.width || '', placeholder: 'auto, 33.33%, 200px', onchange: (e) => { flush(); const v = e.target.value.trim(); setAttr(n, 'width', v); onEl(n, (el) => css(el, 'flex-basis', v)); } });
        panelIn.append(field('Width', w));
      }
      if (n.name === 'core/embed') {
        const u = h('input', { type: 'url', name: 'embed-url', value: n.attrs.url || '', placeholder: 'https://www.youtube.com/watch?v=…', onchange: (e) => setEmbed(n, e.target.value.trim()) });
        panelIn.append(field('Address', u, 'Shown as an embed on the site.'));
      }
      if (n.name === 'core/list') panelIn.append(h('label', { class: 'rp-be-check' }, [h('input', { type: 'checkbox', checked: !!n.attrs.ordered, onchange: (e) => setOrdered(n, e.target.checked) }), ' Numbered']));
      if (n.name === 'core/html' || n.name === 'core/shortcode') panelIn.append(h('p', { class: 'rp-be-muted', text: n.name === 'core/html' ? 'Type HTML in the canvas; use Preview to see it.' : 'Type the shortcode in the canvas, e.g. [gallery ids="1,2"].' }));
      if (t) panelIn.append(pluginForm(n, t));
      if (ALIGN_ATTR[n.name]) {
        const cur = n.attrs[ALIGN_ATTR[n.name]] || '';
        panelIn.append(field('Text alignment', segmented(['', 'left', 'center', 'right'], ['Default', 'Left', 'Center', 'Right'], cur, (v) => { setTextAlign(n, v); buildPanel(); })));
      }
      const widths = WIDE.includes(n.name) ? ['wide', 'full'] : ((t && t.aligns) || []);
      if (widths.length) panelIn.append(field('Width', segmented([''].concat(widths), ['Default'].concat(widths.map((w) => w === 'wide' ? 'Wide' : 'Full')), n.attrs.align || '', (v) => { setWide(n, v); if (t) redraw(n); })));
      if (COLOR.includes(n.name) && kind(n) === 'static') panelIn.append(section('Colour', [colorRow('Text', (st.color || {}).text || '', (v) => setColor(n, 'text', v)), colorRow('Background', (st.color || {}).background || '', (v) => setColor(n, 'background', v))]));
      if (['core/paragraph', 'core/heading', 'core/list', 'core/quote', 'core/button', 'core/pullquote', 'core/preformatted', 'core/details', 'core/verse'].includes(n.name)) {
        const cur = (st.typography || {}).fontSize || '';
        const sizes = [['', 'Default'], ['0.875rem', 'S'], ['1.125rem', 'M'], ['1.5rem', 'L'], ['2.25rem', 'XL'], ['3rem', 'XXL']];
        const custom = h('input', { type: 'text', class: 'small-text', value: sizes.some((s) => s[0] === cur) ? '' : cur, placeholder: 'e.g. 20px', 'aria-label': 'Custom size', onchange: (e) => setFontSize(n, e.target.value.trim()) });
        panelIn.append(section('Typography', [field('Size', segmented(sizes.map((s) => s[0]), sizes.map((s) => s[1]), cur, (v) => setFontSize(n, v))), field('Custom size', custom)], !!cur));
      }
      if (SPACING.includes(n.name) && kind(n) === 'static') {
        const pad = ((st.spacing || {}).padding || {}).top || '';
        panelIn.append(section('Spacing', [field('Padding', h('input', { type: 'text', class: 'small-text', value: pad, placeholder: 'e.g. 2rem', onchange: (e) => setPadding(n, e.target.value.trim()) }))], !!pad));
      }
      const adv = [];
      if (kind(n) === 'static' && n.name !== null) {
        adv.push(field('HTML anchor', h('input', { type: 'text', value: n.attrs.anchor || (n.el && n.el.id) || '', placeholder: 'section-name', onchange: (e) => setAnchor(n, e.target.value) }), 'Link to it with #section-name.'));
        adv.push(field('Additional CSS classes', h('input', { type: 'text', value: n.attrs.className || '', onchange: (e) => setClasses(n, e.target.value) })));
      }
      if (n.name !== null) {
        const raw = h('textarea', { rows: 4, class: 'rp-be-mono', spellcheck: 'false' });
        raw.value = JSON.stringify(n.attrs, null, 1);
        const err = h('p', { class: 'rp-be-muted' });
        raw.addEventListener('change', () => { try { const v = JSON.parse(raw.value || '{}'); if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('not an object'); flush(); n.attrs = v; touch(n); if (kind(n) === 'preview') redraw(n); changed(); err.textContent = 'Saved.'; } catch (e) { err.textContent = 'Not valid JSON: ' + e.message; } });
        adv.push(field('Attributes (JSON)', raw, 'Saved in the block comment. HTML changes come from the canvas.'), err);
      }
      panelIn.append(section('Advanced', adv, false));
    }
    function segmented(values, labels, cur, fn) {
      return h('div', { class: 'rp-be-seg', role: 'group' }, values.map((v, i) => h('button', { type: 'button', class: v === cur ? 'is-on' : '', 'aria-pressed': String(v === cur), text: labels[i], onclick: () => fn(v) })));
    }
    function setColumns(n, count) {
      flush();
      while (n.blocks.length < count) { const col = fromMarkup('<!-- wp:column -->\n<div class="wp-block-column">' + P() + '</div>\n<!-- /wp:column -->')[0]; insert(n, n.blocks.length, col); }
      while (n.blocks.length > count) { const last = n.blocks[n.blocks.length - 1]; const target = n.blocks[n.blocks.length - 2]; last.blocks.slice().forEach((b) => { detach(b); insert(target, target.blocks.length, b); }); detach(last); }
      redraw(n);
      select(n);
      changed();
    }
    function setEmbed(n, url) {
      flush();
      const prov = (/(?:^|\.)(youtube|youtu|vimeo|twitter|x|spotify|soundcloud|tiktok|instagram|flickr|ted|dailymotion)\.(?:com|be|tv)/i.exec(url.replace(/^https?:\/\//, '').split('/')[0]) || [])[1];
      const slug = prov ? ({ youtu: 'youtube', x: 'twitter' })[prov.toLowerCase()] || prov.toLowerCase() : '';
      const type = /youtube|vimeo|tiktok|dailymotion|ted/.test(slug) ? 'video' : 'rich';
      const attrs = { url };
      if (url) { attrs.type = type; if (slug) attrs.providerNameSlug = slug; attrs.responsive = true; }
      const cls = ['wp-block-embed'].concat(url ? ['is-type-' + type] : [], slug ? ['is-provider-' + slug, 'wp-block-embed-' + slug] : []).join(' ');
      const made = fromMarkup('<!-- wp:embed' + attrText(attrs) + ' -->\n<figure class="' + cls + '"><div class="wp-block-embed__wrapper">\n' + esc(url) + '\n</div></figure>\n<!-- /wp:embed -->')[0];
      replaceNode(n, [made]);
      select(made);
    }
    // A plugin block's settings: its own UI (rpBlocks.registerEdit) or a form from its attributes.
    function pluginForm(n, t) {
      const box = h('div', { class: 'rp-be-plugin' });
      const full = Object.assign(pluginDefaults(n.name), n.attrs);
      const commit = () => { const d = pluginDefaults(n.name); const out = {}; Object.keys(full).forEach((k) => { if (JSON.stringify(full[k]) !== JSON.stringify(d[k])) out[k] = full[k]; }); flush(); n.attrs = out; touch(n); redraw(n); changed(); };
      const edit = window.rpBlocks && window.rpBlocks.edits && window.rpBlocks.edits[n.name];
      if (edit) {
        try {
          edit(box, {
            name: n.name, postId: cfg.postId,
            get attributes() { return JSON.parse(JSON.stringify(full)); },
            setAttributes(o) { Object.assign(full, o || {}); commit(); },
            images: cfg.images || [],
            chooseMedia: (o) => window.rpMedia.open(o || { type: 'image' }).then((m) => { if (m) rememberImage(m); return m; }),
          });
        } catch (e) { box.textContent = 'This block\'s editor failed: ' + e.message; }
        return box;
      }
      const inputType = (f) => ({ number: 'number', url: 'url', email: 'email', date: 'date', time: 'time', datetime: 'datetime-local', color: 'color', file: 'number', post: 'number', user: 'number' })[f.type] || 'text';
      t.fields.filter((f) => f.type !== 'json').forEach((f) => {
        let input;
        const v = full[f.key];
        if (f.type === 'checkbox') { box.append(h('label', { class: 'rp-be-check' }, [h('input', { type: 'checkbox', checked: !!v, onchange: (e) => { full[f.key] = e.target.checked; commit(); } }), ' ' + f.label])); return; }
        if (f.type === 'textarea' || f.type === 'html') { input = h('textarea', { rows: 3, placeholder: f.placeholder || '', onchange: (e) => { full[f.key] = e.target.value; commit(); } }); input.value = v == null ? '' : v; }
        else if (f.type === 'select' || f.type === 'radio') { input = h('select', { onchange: (e) => { full[f.key] = e.target.value; commit(); } }); f.choices.forEach((o) => input.append(h('option', { value: o.value, text: o.label, selected: String(v) === o.value }))); }
        else if (f.type === 'image') {
          const m = (cfg.images || []).find((x) => String(x.id) === String(v));
          input = h('div', { class: 'rp-be-row' }, [m ? h('img', { src: m.url, class: 'rp-be-thumb-s', alt: '' }) : null, h('button', { type: 'button', class: 'button', text: v ? 'Replace image' : 'Choose image', onclick: async () => { const x = await window.rpMedia.open({ type: 'image' }).catch(() => null); if (x) { rememberImage(x); full[f.key] = x.id; commit(); buildPanel(); } } }), v ? h('button', { type: 'button', class: 'button-link-delete', text: 'Remove', onclick: () => { full[f.key] = 0; commit(); buildPanel(); } }) : null]);
        } else input = h('input', { type: inputType(f), value: v == null ? '' : v, placeholder: f.placeholder || '', min: f.min, max: f.max, step: f.step || (f.type === 'number' ? 'any' : undefined), onchange: (e) => { full[f.key] = f.type === 'number' ? (e.target.value === '' ? '' : +e.target.value) : e.target.value; commit(); } });
        box.append(field(f.label, input, f.description));
      });
      if (!t.fields.length) box.append(h('p', { class: 'rp-be-muted', text: 'This block has no settings.' }));
      return box;
    }

    // ---------------------------------------------------------------- inserter
    let popClose = null;
    function openPop(anchor, kindName, kids, wide) {
      closePop();
      pop.replaceChildren(...kids.filter(Boolean));
      pop.dataset.kind = kindName;
      pop.classList.toggle('is-wide', !!wide);
      pop.hidden = false;
      const a = anchor && anchor.getBoundingClientRect ? anchor.getBoundingClientRect() : mount.getBoundingClientRect();
      const m = mount.getBoundingClientRect();
      let top = a.bottom - m.top + 6, left = a.left - m.left;
      if (anchor === null || anchor.ownerDocument === idoc) { const f = frame.getBoundingClientRect(); top += f.top - m.top; left += f.left - m.left; }
      pop.style.top = top + 'px';
      pop.style.left = Math.max(0, Math.min(left, m.width - pop.offsetWidth - 4)) + 'px';
      const back = document.activeElement;
      const onDoc = (e) => { if (!pop.contains(e.target) && e.target !== anchor && !(anchor && anchor.contains && anchor.contains(e.target))) closePop(); };
      const onKey = (e) => { if (e.key === 'Escape') { e.preventDefault(); closePop(); if (back && back.focus) back.focus(); } };
      setTimeout(() => document.addEventListener('mousedown', onDoc), 0);
      pop.addEventListener('keydown', onKey);
      popClose = () => { document.removeEventListener('mousedown', onDoc); pop.removeEventListener('keydown', onKey); };
    }
    function closePop() { if (popClose) popClose(); popClose = null; pop.hidden = true; pop.dataset.kind = ''; }

    // Title matches first, then keywords.
    function rank(list, q) {
      q = q.trim().toLowerCase();
      const score = (i) => { const t = i.title.toLowerCase(); return t === q ? 0 : t.startsWith(q) ? 1 : t.includes(q) ? 2 : 3; };
      return list.filter((i) => matches(i, q)).sort((a, b) => score(a) - score(b));
    }
    function matches(item, q) { q = q.trim().toLowerCase(); if (!q) return true; const hay = (item.title + ' ' + item.name + ' ' + item.kw).toLowerCase(); return q.split(/\s+/).every((w) => hay.includes(w)); }
    let recent = [];
    try { recent = JSON.parse(localStorage.getItem('rp-be-recent') || '[]'); } catch (_) { recent = []; }
    // By name: a theme section may share a block's title. (Older lists held titles.)
    function used(item) { recent = [item.name].concat(recent.filter((x) => x !== item.name && x !== item.title)).slice(0, 6); try { localStorage.setItem('rp-be-recent', JSON.stringify(recent)); } catch (_) {} }
    const recentItem = (t) => catalogue.find((i) => i.name === t) || catalogue.find((i) => i.title === t);
    function itemsView(q, onPick) {
      const wrap = h('div', { class: 'rp-be-items', role: 'listbox', 'aria-label': 'Blocks' });
      const groups = q.trim() ? [['', rank(catalogue, q)]] : [['Most used', recent.map(recentItem).filter(Boolean)]].concat(Object.keys(CATS).map((c) => [CATS[c], catalogue.filter((i) => i.cat === c)]));
      let any = false;
      groups.forEach(([label, list]) => {
        if (!list.length) return;
        any = true;
        if (label) wrap.append(h('div', { class: 'rp-be-cat', text: label }));
        const grid = h('div', { class: 'rp-be-grid' });
        list.forEach((i) => {
          const b = h('button', { type: 'button', class: 'rp-be-tile', role: 'option', draggable: 'true', title: i.desc ? i.title + ': ' + i.desc : i.title, html: i.icon + '<span>' + esc(i.title) + '</span>', onclick: () => { used(i); onPick(i); } });
          b.addEventListener('dragstart', (e) => { dragStart(e, { item: i }); closePop(); });
          b.addEventListener('dragend', dragEnd);
          grid.append(b);
        });
        wrap.append(grid);
      });
      if (!any) wrap.append(h('p', { class: 'rp-be-muted', text: 'No blocks found.' }));
      return wrap;
    }
    function openInserter(anchor, target) {
      flush();
      const search = h('input', { type: 'search', class: 'rp-be-input', placeholder: 'Search blocks', 'aria-label': 'Search blocks' });
      const pick = (i) => { closePop(); insertNew(i, target); };
      let view = itemsView('', pick);
      search.addEventListener('input', () => { const v = itemsView(search.value, pick); view.replaceWith(v); view = v; });
      search.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') { e.preventDefault(); const f = rank(catalogue, search.value)[0]; if (f) { used(f); pick(f); } }
        if (e.key === 'ArrowDown') { e.preventDefault(); const b = pop.querySelector('.rp-be-tile'); if (b) b.focus(); }
      });
      openPop(anchor, 'inserter', [search, view], true);
      pop.addEventListener('keydown', gridKeys);
      search.focus();
    }
    function gridKeys(e) {
      const tiles = [...pop.querySelectorAll('.rp-be-tile')];
      const i = tiles.indexOf(document.activeElement);
      if (i < 0) return;
      const cols = 3;
      const to = { ArrowRight: i + 1, ArrowLeft: i - 1, ArrowDown: i + cols, ArrowUp: i - cols }[e.key];
      if (to === undefined) return;
      e.preventDefault();
      if (to < 0) { const s = pop.querySelector('input'); if (s) s.focus(); return; }
      if (tiles[to]) tiles[to].focus();
    }
    // "/" at the start of an empty paragraph: choose a block by typing its name.
    let slashIndex = 0;
    function slashCheck(n) {
      if (!n || n.name !== 'core/paragraph' || !n.el) { if (pop.dataset.kind === 'slash') closePop(); return; }
      const t = n.el.textContent;
      const m = /^\/([\w -]{0,30})$/.exec(t);
      if (!m) { if (pop.dataset.kind === 'slash') closePop(); return; }
      const found = rank(catalogue, m[1]).slice(0, 8);
      if (!found.length) { if (pop.dataset.kind === 'slash') closePop(); return; }
      slashIndex = Math.min(slashIndex, found.length - 1);
      const list = h('div', { class: 'rp-be-menu', role: 'listbox' }, found.map((i, k) => h('button', { type: 'button', class: 'rp-be-item' + (k === slashIndex ? ' is-on' : ''), role: 'option', 'aria-selected': String(k === slashIndex), html: i.icon + '<span>' + esc(i.title) + '</span>', onmousedown: (e) => { e.preventDefault(); slashPick(n, i); } })));
      list.items = found;
      openPop(n.el, 'slash', [list]);
    }
    function slashPick(n, i) { closePop(); slashIndex = 0; used(i); select(n); richOf(n)[0].innerHTML = ''; sync(n); insertNew(i, null, true); }
    function popKey(e) {
      const list = pop.querySelector('.rp-be-menu');
      if (!list || !list.items) return;
      e.preventDefault();
      if (e.key === 'Escape') { closePop(); return; }
      if (e.key === 'ArrowDown') slashIndex = (slashIndex + 1) % list.items.length;
      if (e.key === 'ArrowUp') slashIndex = (slashIndex - 1 + list.items.length) % list.items.length;
      if (e.key === 'Enter' || e.key === 'Tab') { slashPick(sel, list.items[slashIndex]); return; }
      slashCheck(sel);
    }

    // The "+" between blocks, shown where the pointer is.
    let betweenTarget = null;
    function hoverBetween(e) {
      if (dragging || codeMode) return;
      const n = nodeOf(e.target);
      if (!n) { between.hidden = true; return; }
      const r = n.el.getBoundingClientRect();
      const nearTop = e.clientY - r.top < 10, nearBottom = r.bottom - e.clientY < 10;
      if (!nearTop && !nearBottom) { between.hidden = true; return; }
      betweenTarget = { parent: n.parent, index: n.parent.blocks.indexOf(n) + (nearBottom ? 1 : 0) };
      between.hidden = false;
      between.style.top = (nearTop ? r.top : r.bottom) - 12 + 'px';
      between.style.left = r.left + r.width / 2 - 12 + 'px';
    }
    between.addEventListener('click', () => { if (betweenTarget) openInserter(between, betweenTarget); between.hidden = true; });
    frame.addEventListener('mouseleave', () => { setTimeout(() => { if (!between.matches(':hover')) between.hidden = true; }, 100); });

    // ---------------------------------------------------------------- drag and drop
    let dragging = null;
    let dropAt = null;
    function dragStart(e, what) {
      flush();
      dragging = what;
      what.name = what.node ? what.node.name : (fromMarkup(what.item.markup)[0] || {}).name;
      e.dataTransfer.effectAllowed = what.node ? 'move' : 'copy';
      e.dataTransfer.setData('text/plain', what.node ? serialize(what.node) : what.item.markup);
      const chip = h('div', { class: 'rp-be-chip', html: (what.node ? iconFor(what.node) : what.item.icon) + '<span>' + esc(what.node ? title(what.node) : what.item.title) + '</span>' });
      document.body.append(chip);
      e.dataTransfer.setDragImage(chip, 12, 12);
      setTimeout(() => chip.remove(), 0);
      mount.classList.add('is-dragging');
    }
    function dragEnd() { dragging = null; dropAt = null; line.hidden = true; mount.classList.remove('is-dragging'); }
    const horizontal = (p) => { const el = p === root ? canvas : p.el; if (!el) return false; const cs = idoc.defaultView.getComputedStyle(el); return (cs.display.includes('flex') && !cs.flexDirection.startsWith('column')) || (cs.display.includes('grid') && p.blocks.length > 1 && p.blocks[0].el && p.blocks[1].el && Math.abs(p.blocks[0].el.getBoundingClientRect().top - p.blocks[1].el.getBoundingClientRect().top) < 4); };
    const CONTAINERS = ['core/group', 'core/column', 'core/cover', 'core/quote', 'core/details', 'core/media-text', 'core/buttons', 'core/list', 'core/columns'];
    // Which blocks may hold which (WordPress's parent/allowedBlocks).
    const fits = (p, name) => {
      if (name === 'core/column') return p.name === 'core/columns';
      if (name === 'core/list-item') return p.name === 'core/list';
      if (name === 'core/button') return p.name === 'core/buttons';
      if (p.name === 'core/columns') return name === 'core/column';
      if (p.name === 'core/list') return name === 'core/list-item';
      if (p.name === 'core/buttons') return name === 'core/button';
      return p === root || CONTAINERS.includes(p.name) || !!pluginTypes[p.name];
    };
    function dragOver(e) {
      const files = e.dataTransfer && [...(e.dataTransfer.types || [])].includes('Files');
      if (!dragging && !files) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = dragging && dragging.node ? 'move' : 'copy';
      const name = dragging ? dragging.name : 'core/image';
      let t = nodeOf(e.target);
      let target = null;
      // Into an empty container under the pointer.
      if (t && !t.blocks.length && CONTAINERS.includes(t.name) && fits(t, name) && !(dragging && dragging.node && contains(dragging.node, t))) target = { parent: t, index: 0, el: t.el, inside: true };
      while (!target && t) {
        if (dragging && dragging.node && contains(dragging.node, t)) { t = t.parent === root ? null : t.parent; continue; }
        if (fits(t.parent, name)) {
          const r = t.el.getBoundingClientRect();
          const hz = horizontal(t.parent);
          const afterIt = hz ? e.clientX > r.left + r.width / 2 : e.clientY > r.top + r.height / 2;
          target = { parent: t.parent, index: t.parent.blocks.indexOf(t) + (afterIt ? 1 : 0), el: t.el, after: afterIt, hz };
        } else t = t.parent === root ? null : t.parent;
      }
      if (!target && fits(root, name)) {
        // Below or above everything.
        const last = root.blocks[root.blocks.length - 1];
        const r = last && last.el ? last.el.getBoundingClientRect() : null;
        target = r && e.clientY > r.bottom ? { parent: root, index: root.blocks.length, el: last.el, after: true } : { parent: root, index: 0, el: root.blocks[0] && root.blocks[0].el, after: false };
      }
      dropAt = target;
      if (!target || !target.el) { line.hidden = true; return; }
      const r = target.el.getBoundingClientRect();
      line.hidden = false;
      line.classList.toggle('is-v', !!target.hz);
      line.classList.toggle('is-in', !!target.inside);
      if (target.inside) Object.assign(line.style, { top: r.top + 'px', left: r.left + 'px', width: r.width + 'px', height: r.height + 'px' });
      else if (target.hz) Object.assign(line.style, { top: r.top + 'px', left: (target.after ? r.right : r.left) - 2 + 'px', width: '4px', height: r.height + 'px' });
      else Object.assign(line.style, { top: (target.after ? r.bottom : r.top) - 2 + 'px', left: r.left + 'px', width: r.width + 'px', height: '4px' });
    }
    const contains = (a, b) => { for (let x = b; x; x = x.parent) if (x === a) return true; return false; };
    function onDrop(e) {
      const files = e.dataTransfer ? [...e.dataTransfer.files] : [];
      if (!dragging && !files.length) return;
      e.preventDefault();
      const at = dropAt;
      const what = dragging;
      dragEnd();
      if (!at) return;
      if (what && what.node) moveTo(what.node, at.parent, at.index);
      else if (what && what.item) { used(what.item); insertNew(what.item, { parent: at.parent, index: at.index }); }
      else files.filter((f) => f.type.startsWith('image/')).forEach((f, i) => uploadImage(f, { parent: at.parent, index: at.index + i }));
    }
    function uploadImage(file, target) {
      if (!admin.mediaNonce) { say('You are not allowed to upload files.'); return; }
      const b = fromMarkup(tpl('core/image'))[0];
      insert(target.parent, target.index, b);
      place1(b);
      b.el.classList.add('rp-uploading');
      changed();
      const body = new FormData();
      body.append('action', 'upload-attachment');
      body.append('_wpnonce', admin.mediaNonce);
      body.append('async-upload', file);
      fetch(cfg.ajaxUrl, { method: 'POST', body, credentials: 'same-origin' }).then((r) => r.json()).then((r) => {
        if (!r.success) throw new Error((r.data && r.data.message) || 'Upload failed.');
        const m = { id: r.data.id, url: r.data.url, alt: '' };
        rememberImage({ id: m.id, title: r.data.title, url: m.url, alt: '' });
        if (b.el) b.el.classList.remove('rp-uploading');
        setImage(b, m);
      }).catch((err) => { say(err.message); if (b.el) b.el.classList.remove('rp-uploading'); });
    }

    // ---------------------------------------------------------------- paste
    // Block markup pastes as blocks; HTML from other pages becomes blocks; one line stays inline.
    function onPaste(e) {
      const rich = richAt(e.target);
      const n = nodeOf(e.target);
      if (!n || !rich) return;
      const cd = e.clipboardData;
      const files = [...(cd.files || [])].filter((f) => f.type.startsWith('image/'));
      if (files.length) { e.preventDefault(); files.forEach((f, i) => uploadImage(f, { parent: n.parent, index: n.parent.blocks.indexOf(n) + 1 + i })); return; }
      const html = cd.getData('text/html'), text = cd.getData('text/plain');
      if (kind(n) === 'source' || n.name === 'core/code' || n.name === 'core/preformatted') { e.preventDefault(); idoc.execCommand('insertText', false, text); return; }
      if (!(FLOW.includes(n.name) && richOf(n)[0] === rich) && n.name !== null) { e.preventDefault(); if (html) idoc.execCommand('insertHTML', false, inlineOnly(html)); else idoc.execCommand('insertText', false, text); dirty(n); return; }
      const markup = /<!--\s+wp:/.test(text) ? text : (/<!--\s+wp:/.test(html) ? html : '');
      let blocks = null;
      if (markup) blocks = fromMarkup(markup).filter((b) => b.name !== null || b.inner.join('').trim());
      else if (html && /<(p|h[1-6]|ul|ol|blockquote|pre|table|figure|img|hr)\b/i.test(html)) blocks = htmlToBlocks(html, false);
      else if (text && /\n\s*\n/.test(text.trim())) blocks = text.trim().split(/\n\s*\n/).map((p) => fromMarkup(P(esc(p.trim()).replace(/\n/g, '<br>')))[0]);
      if (blocks && blocks.length > 1 || (blocks && blocks.length === 1 && blocks[0].name !== 'core/paragraph')) {
        e.preventDefault();
        flush();
        let p = n.parent;
        let k = p.blocks.indexOf(n) + 1;
        if (n.name === 'core/paragraph' && !rich.textContent.trim()) { k--; detach(n); if (n.el) n.el.remove(); }
        blocks.forEach((b, i) => { let q = p, j = k + i; while (!fits(q, b.name) && q !== root) { j = q.parent.blocks.indexOf(q) + 1; q = q.parent; } if (q !== p) { k = j - i; p = q; } insert(p, k + i, b); place1(b); });
        select(blocks[blocks.length - 1], { scroll: true });
        changed();
        return;
      }
      e.preventDefault();
      if (blocks && blocks.length === 1) { idoc.execCommand('insertHTML', false, inlineOnly(textOfMarkupParagraph(blocks[0]))); return; }
      if (html) idoc.execCommand('insertHTML', false, inlineOnly(html)); else idoc.execCommand('insertText', false, text);
    }
    function textOfMarkupParagraph(b) { const m = /<p[^>]*>([\s\S]*)<\/p>/i.exec(b.inner.join('')); return m ? m[1] : b.inner.join(''); }
    // Pasted HTML keeps links and simple formatting only.
    function inlineOnly(html) {
      const t = document.createElement('template');
      t.innerHTML = html;
      const keep = { A: ['href'], STRONG: [], B: [], EM: [], I: [], CODE: [], S: [], SUB: [], SUP: [], BR: [], MARK: [], KBD: [] };
      const walkN = (el) => [...el.childNodes].forEach((x) => {
        if (x.nodeType === 3) return;
        if (x.nodeType !== 1) { x.remove(); return; }
        walkN(x);
        if (['SCRIPT', 'STYLE', 'META', 'LINK', 'TITLE'].includes(x.nodeName.toUpperCase())) { x.remove(); return; }
        if (!keep[x.nodeName]) { x.replaceWith(...x.childNodes); return; }
        [...x.attributes].forEach((a) => { if (!keep[x.nodeName].includes(a.name) || (a.name === 'href' && !safeHref(a.value))) x.removeAttribute(a.name); });
      });
      walkN(t.content);
      return t.innerHTML.replace(/\s*\n\s*/g, ' ');
    }
    // Classic or pasted HTML as blocks.
    function htmlToBlocks(html, autop) {
      if (autop && !/<(p|div|h[1-6]|ul|ol|blockquote|pre|table|figure)\b/i.test(html)) html = html.split(/\n\s*\n/).map((p) => '<p>' + p.trim().replace(/\n/g, '<br>') + '</p>').join('');
      const t = document.createElement('template');
      t.innerHTML = html;
      const out = [];
      const inline = [];
      const pushInline = () => { const s = inline.map((x) => x.nodeType === 3 ? esc(x.textContent) : x.outerHTML).join('').trim(); inline.length = 0; if (s) out.push(fromMarkup(P(inlineOnly(s)))[0]); };
      const li = (list) => [...list.children].filter((x) => x.nodeName === 'LI').map((x) => { const sub = x.querySelector(':scope > ul, :scope > ol'); if (sub) sub.remove(); return '<!-- wp:list-item -->\n<li>' + inlineOnly(x.innerHTML) + (sub ? listMarkup(sub) : '') + '</li>\n<!-- /wp:list-item -->'; }).join('');
      const listMarkup = (list) => { const ol = list.nodeName === 'OL'; return '<!-- wp:list' + (ol ? ' {"ordered":true}' : '') + ' -->\n<' + (ol ? 'ol' : 'ul') + ' class="wp-block-list">' + li(list) + '</' + (ol ? 'ol' : 'ul') + '>\n<!-- /wp:list -->'; };
      const visit = (nodes) => nodes.forEach((x) => {
        if (x.nodeType === 3 || (x.nodeType === 1 && ['A', 'STRONG', 'B', 'EM', 'I', 'SPAN', 'CODE', 'BR', 'S', 'SUB', 'SUP', 'MARK', 'KBD', 'SMALL', 'U'].includes(x.nodeName))) { inline.push(x); return; }
        if (x.nodeType !== 1) return;
        pushInline();
        const tag = x.nodeName.toUpperCase();
        if (tag === 'P') { const s = inlineOnly(x.innerHTML).trim(); if (s) out.push(fromMarkup(P(s))[0]); }
        else if (/^H[1-6]$/.test(tag)) { const lv = +tag[1]; out.push(fromMarkup('<!-- wp:heading' + (lv !== 2 ? ' {"level":' + lv + '}' : '') + ' -->\n<h' + lv + ' class="wp-block-heading">' + inlineOnly(x.innerHTML) + '</h' + lv + '>\n<!-- /wp:heading -->')[0]); }
        else if (tag === 'UL' || tag === 'OL') out.push(fromMarkup(listMarkup(x))[0]);
        else if (tag === 'BLOCKQUOTE') { const ps = [...x.querySelectorAll('p')]; out.push(fromMarkup('<!-- wp:quote -->\n<blockquote class="wp-block-quote">' + (ps.length ? ps.map((p) => P(inlineOnly(p.innerHTML))).join('\n\n') : P(inlineOnly(x.innerHTML))) + '</blockquote>\n<!-- /wp:quote -->')[0]); }
        else if (tag === 'PRE') out.push(fromMarkup('<!-- wp:code -->\n<pre class="wp-block-code"><code>' + esc(x.textContent) + '</code></pre>\n<!-- /wp:code -->')[0]);
        else if (tag === 'HR') out.push(fromMarkup(tpl('core/separator'))[0]);
        else if (tag === 'IMG' || (tag === 'FIGURE' && x.querySelector('img'))) {
          const img = tag === 'IMG' ? x : x.querySelector('img');
          const src = img.getAttribute('src') || '';
          if (/^https?:|^\//.test(src)) { const cap = tag === 'FIGURE' && x.querySelector('figcaption'); out.push(fromMarkup('<!-- wp:image {"sizeSlug":"large","linkDestination":"none"} -->\n<figure class="wp-block-image size-large"><img src="' + esc(src) + '" alt="' + esc(img.getAttribute('alt') || '') + '"/>' + (cap ? '<figcaption class="wp-element-caption">' + inlineOnly(cap.innerHTML) + '</figcaption>' : '') + '</figure>\n<!-- /wp:image -->')[0]); }
        } else if (tag === 'TABLE') {
          const rows = [...x.querySelectorAll('tr')].map((r) => '<tr>' + [...r.children].map((c) => '<' + (c.nodeName === 'TH' ? 'th' : 'td') + '>' + inlineOnly(c.innerHTML) + '</' + (c.nodeName === 'TH' ? 'th' : 'td') + '>').join('') + '</tr>').join('');
          out.push(fromMarkup('<!-- wp:table -->\n<figure class="wp-block-table"><table class="has-fixed-layout"><tbody>' + rows + '</tbody></table></figure>\n<!-- /wp:table -->')[0]);
        } else if (['DIV', 'SECTION', 'ARTICLE', 'MAIN', 'HEADER', 'FOOTER', 'ASIDE', 'FIGURE', 'BODY', 'CENTER'].includes(tag)) visit([...x.childNodes]);
        // Anything else keeps its text only (as Gutenberg's paste does): pasted markup never runs.
        else if (!['SCRIPT', 'STYLE', 'META', 'LINK', 'TITLE', 'IFRAME', 'OBJECT', 'EMBED', 'SVG', 'MATH', 'TEMPLATE', 'NOSCRIPT'].includes(tag)) { const t2 = inlineOnly(x.innerHTML).trim(); if (t2) out.push(fromMarkup(P(t2))[0]); }
      });
      visit([...t.content.childNodes]);
      pushInline();
      return out;
    }

    // ---------------------------------------------------------------- list view
    let listOpen = false;
    function toggleList() { listOpen = !listOpen; listPanel.hidden = !listOpen; bList.setAttribute('aria-pressed', String(listOpen)); renderList(); fit(); }
    function renderList() {
      if (!listOpen) return;
      listPanel.replaceChildren(h('div', { class: 'rp-be-cat', text: 'List view' }));
      const row = (n, depth) => {
        const r = h('div', { class: 'rp-be-row-l' + (n === sel ? ' is-on' : ''), role: 'treeitem', 'aria-level': depth + 1, tabindex: n === sel ? '0' : '-1', draggable: 'true', 'data-id': n.id, style: 'padding-inline-start:' + (6 + depth * 14) + 'px', html: iconFor(n) + '<span>' + esc(title(n)) + '</span><small>' + esc(snippet(n)) + '</small>' });
        r.addEventListener('click', () => select(n, { scroll: true }));
        r.addEventListener('keydown', (e) => {
          const rows = [...listPanel.querySelectorAll('[role=treeitem]')];
          const i = rows.indexOf(r);
          if (e.key === 'ArrowDown' && rows[i + 1]) { e.preventDefault(); rows[i + 1].focus(); }
          if (e.key === 'ArrowUp' && rows[i - 1]) { e.preventDefault(); rows[i - 1].focus(); }
          if (e.key === 'Enter') { e.preventDefault(); focusNode(n); }
          if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); removeNode(n, false); }
        });
        r.addEventListener('dragstart', (e) => dragStart(e, { node: n }));
        r.addEventListener('dragend', dragEnd);
        r.addEventListener('dragover', (e) => { if (!dragging || !dragging.node || contains(dragging.node, n) || !fits(n.parent, dragging.node.name)) return; e.preventDefault(); const b = r.getBoundingClientRect(); const afterIt = e.clientY > b.top + b.height / 2; r.classList.toggle('drop-after', afterIt); r.classList.toggle('drop-before', !afterIt); });
        r.addEventListener('dragleave', () => r.classList.remove('drop-after', 'drop-before'));
        r.addEventListener('drop', (e) => { if (!dragging || !dragging.node) return; e.preventDefault(); const afterIt = r.classList.contains('drop-after'); r.classList.remove('drop-after', 'drop-before'); const d = dragging.node; dragEnd(); moveTo(d, n.parent, n.parent.blocks.indexOf(n) + (afterIt ? 1 : 0)); });
        listPanel.append(r);
        n.blocks.forEach((c) => row(c, depth + 1));
      };
      root.blocks.forEach((n) => row(n, 0));
    }
    function markList() { if (!listOpen) return; listPanel.querySelectorAll('.is-on').forEach((x) => { x.classList.remove('is-on'); x.tabIndex = -1; }); const r = sel && listPanel.querySelector('[data-id="' + sel.id + '"]'); if (r) { r.classList.add('is-on'); r.tabIndex = 0; } }
    function snippet(n) { const r = richOf(n)[0]; const t = r ? r.textContent : (n.el && kind(n) === 'static' ? n.el.textContent : ''); return t.trim().slice(0, 40); }

    function counter() {
      let blocks = 0;
      walk(root, () => blocks++);
      const words = (canvas.innerText || '').trim().split(/\s+/).filter(Boolean).length;
      counts.textContent = words + ' words · ' + blocks + ' blocks';
    }

    // ---------------------------------------------------------------- history
    const hist = [];
    let pos = -1;

    function changed() { remember(false); }
    function path(n) { const p = []; for (let x = n; x && x.parent; x = x.parent) p.unshift(x.parent.blocks.indexOf(x)); return p; }
    function byPath(p) { let x = root; for (const i of p) { if (!x.blocks[i]) return x === root ? null : x; x = x.blocks[i]; } return x; }
    function remember(first) {
      clearTimeout(histTimer);
      typingOpen = false;
      const text = serialize(root);
      if (!first && hist[pos] && hist[pos].text === text) return;
      hist.splice(pos + 1);
      hist.push({ text, sel: sel ? path(sel) : null });
      let size = hist.reduce((a, x) => a + x.text.length, 0);
      while (hist.length > 100 || (size > 20e6 && hist.length > 2)) size -= hist.shift().text.length;
      pos = hist.length - 1;
      bUndo.disabled = pos <= 0;
      bRedo.disabled = true;
      counter();
    }
    function load(state) {
      root = parse(state.text);
      draw();
      const n = state.sel ? byPath(state.sel) : null;
      if (n) { const r = richOf(n)[0]; if (r) focusNode(n, true); else select(n); } else select(null);
      bUndo.disabled = pos <= 0;
      bRedo.disabled = pos >= hist.length - 1;
    }
    function undo() { flush(); remember(false); if (pos <= 0) return; pos--; load(hist[pos]); say('Undone'); }
    function redo() { flush(); if (pos >= hist.length - 1) return; pos++; load(hist[pos]); say('Redone'); }

    // ---------------------------------------------------------------- keyboard (both documents)
    function globalKey(e) {
      const k = e.key.toLowerCase();
      const inField = e.target.ownerDocument === document && /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.nodeName);
      if (mod(e) && k === 's') { e.preventDefault(); save(); return; }
      if (codeMode) return;
      if (mod(e) && k === 'z' && !inField) { e.preventDefault(); e.shiftKey ? redo() : undo(); return; }
      if (mod(e) && k === 'y' && !isMac && !inField) { e.preventDefault(); redo(); return; }
      if (e.altKey && e.shiftKey && k === 'o' || (e.code === 'KeyO' && e.altKey && e.ctrlKey && isMac)) { e.preventDefault(); toggleList(); return; }
      if (!sel || inField) return;
      if (mod(e) && e.shiftKey && k === 'd') { e.preventDefault(); duplicate(sel); }
      else if (e.shiftKey && e.altKey && (k === 'z' || e.code === 'KeyZ')) { e.preventDefault(); removeNode(sel, true); }
      else if (mod(e) && e.altKey && (k === 't' || e.code === 'KeyT') && !e.shiftKey) { e.preventDefault(); openInserter(tools, { parent: sel.parent, index: sel.parent.blocks.indexOf(sel) }); }
      else if (mod(e) && e.altKey && (k === 'y' || e.code === 'KeyY') && !e.shiftKey) { e.preventDefault(); openInserter(tools, { parent: sel.parent, index: sel.parent.blocks.indexOf(sel) + 1 }); }
      else if (mod(e) && e.altKey && e.shiftKey && e.code === 'KeyT') { e.preventDefault(); moveBy(sel, -1); }
      else if (mod(e) && e.altKey && e.shiftKey && e.code === 'KeyY') { e.preventDefault(); moveBy(sel, 1); }
      else if (e.altKey && e.key === 'F10') { e.preventDefault(); const b = tools.querySelector('button'); if (b) b.focus(); }
    }
    document.addEventListener('keydown', (e) => { if (mount.contains(e.target) || e.target === document.body || panel.contains(e.target)) globalKey(e); });
    // Arrow keys move along the block toolbar.
    tools.addEventListener('keydown', (e) => {
      const all = [...tools.querySelectorAll('button,select')];
      const i = all.indexOf(document.activeElement);
      if (e.key === 'ArrowRight' && all[i + 1]) { e.preventDefault(); all[i + 1].focus(); }
      if (e.key === 'ArrowLeft' && all[i - 1]) { e.preventDefault(); all[i - 1].focus(); }
      if (e.key === 'Escape' && sel) { e.preventDefault(); focusNode(sel, true); }
    });
    function showKeys() {
      const k = isMac ? '⌘' : 'Ctrl+';
      const rows = [['Save', k + 'S'], ['Undo / redo', k + 'Z / ' + k + 'Shift+Z'], ['Choose a block', '/ in an empty paragraph'], ['Heading, list, quote', '# , - , 1. , > then space'], ['Separator / code', '--- / ``` then Enter'], ['New line in a block', 'Shift+Enter'], ['Bold, italic, link', k + 'B, ' + k + 'I, ' + k + 'K'], ['Duplicate', k + 'Shift+D'], ['Remove block', 'Shift+Alt+Z'], ['Add before / after', k + 'Alt+T / ' + k + 'Alt+Y'], ['Move up / down', k + 'Shift+Alt+T / Y'], ['Indent list item', 'Tab / Shift+Tab'], ['Block toolbar', 'Alt+F10 or Esc'], ['List view', 'Shift+Alt+O']];
      openPop(bKeys, 'keys', [h('div', { class: 'rp-be-pop-title', text: 'Keyboard shortcuts' }), h('table', { class: 'rp-be-keys' }, rows.map(([a, b]) => h('tr', {}, [h('td', { text: a }), h('td', {}, [h('kbd', { text: b })])])))], true);
    }

    // ---------------------------------------------------------------- code editor + saving
    function toggleCode() {
      flush();
      if (!codeMode) {
        codeArea.value = serialize(root);
        codeMode = true;
        codeArea.hidden = false; stage.hidden = true; appender.hidden = true;
        bCode.textContent = 'Visual editor';
        [bAdd, bUndo, bRedo, bList].forEach((b) => { b.disabled = true; });
        select(null);
        codeArea.focus();
      } else {
        root = parse(codeArea.value);
        if (!root.blocks.length) insert(root, 0, fromMarkup(P())[0]);
        codeMode = false;
        codeArea.hidden = true; stage.hidden = false; appender.hidden = false;
        bCode.textContent = 'Code editor';
        [bAdd, bList].forEach((b) => { b.disabled = false; });
        draw();
        changed();
      }
    }
    // A post holding only an empty paragraph has no content.
    function value() {
      flush();
      if (codeMode) return codeArea.value;
      const only = root.blocks.length === 1 && root.blocks[0];
      if (only && only.name === 'core/paragraph' && !Object.keys(only.attrs).length && /^\s*<p>\s*<\/p>\s*$/.test(only.inner.join(''))) return '';
      return serialize(root);
    }
    function save() {
      const status = (document.getElementById('post_status_hidden') || {}).value;
      const form = ta.form;
      if (!form) return;
      const live1 = ['publish', 'private', 'future'].includes(status);
      const b = live1 ? form.querySelector('.button-primary[name=post_status_submit]') : form.querySelector('button[name=post_status_submit][value=draft]');
      if (b) b.click(); else form.requestSubmit();
    }
    let submitting = false;
    if (ta.form) ta.form.addEventListener('submit', () => { ta.value = value(); submitting = true; });
    window.addEventListener('beforeunload', (e) => { if (!submitting && initial !== undefined && value() !== initial) { e.preventDefault(); e.returnValue = ''; } });

    // For scripts and browser agents: read and change the post as block markup.
    window.rpEditor = {
      value,
      setValue(markup) { flush(); root = parse(markup); if (!root.blocks.length) insert(root, 0, fromMarkup(P())[0]); draw(); changed(); },
      blocks() { flush(); const out = (n) => n.blocks.map((b) => ({ name: b.name, attributes: b.attrs, html: b.inner.filter((s) => s !== null).join(''), innerBlocks: out(b) })); return out(root); },
      insert(markup, index) { flush(); fromMarkup(markup).forEach((b, i) => { insert(root, (index === undefined ? root.blocks.length : index) + i, b); }); draw(); changed(); },
      save,
    };
    buildPanel();
  }

  // The canvas's own styles: selection, placeholders, editor-only parts. Theme styles come first.
  // The stand-in layout, when the theme's own page isn't available.
  const CANVAS_LAYOUT = [
    ':where(html){--wp--style--global--content-size:740px;--wp--style--global--wide-size:1100px;--wp--style--block-gap:1.25em}',
    'html{background:#fff}body.rp-canvas{margin:0;padding:48px 24px 120px;box-sizing:border-box}',
    '.rp-doc>.alignfull{margin-inline:-24px !important;width:auto;max-width:none}',
    '.rp-doc>*+*{margin-block-start:var(--wp--style--block-gap)}',
  ].join('\n') + '\n';
  // The editor's own marks (selection, placeholders, previews), on either canvas.
  const CANVAS_CSS = [
    '[data-rp]{position:relative;outline:1px solid transparent;outline-offset:2px;transition:outline-color .12s}',
    '[data-rp]:hover{outline-color:color-mix(in srgb,var(--rp-sel,#3858e9) 30%,transparent)}',
    '[data-rp][data-rp-sel]{outline:1.5px solid var(--rp-sel,#3858e9)}',
    '[data-rp-rich]{cursor:text;caret-color:var(--rp-sel,#3858e9)}',
    '[data-rp-rich]:focus{outline:none}',
    '[data-rp-ph]:empty::before,[data-rp-ph]:has(>br:only-child)::before{content:attr(data-rp-ph);opacity:.45;pointer-events:none}',
    'p[data-rp-ph]:empty:not(:focus)::before,p[data-rp-ph]:has(>br:only-child):not(:focus)::before{content:""}',
    '.rp-doc>p[data-rp-ph]:only-child:empty::before{content:"Start writing, or type / to choose a block"}',
    'figcaption[data-rp-rich]:empty{min-height:1.2em}',
    '.wp-block-button__link[data-rp-rich]{min-width:3em;display:inline-block}',
    'a{cursor:text}',
    '.rp-ph{display:flex;align-items:center;justify-content:center;min-height:180px;background:#f6f7f9;border:1px dashed #a7aaad;border-radius:4px}',
    '.rp-ph button{display:flex;gap:8px;align-items:center;font:500 14px system-ui,sans-serif;padding:10px 16px;border:1px solid var(--rp-sel,#3858e9);color:var(--rp-sel,#3858e9);background:#fff;border-radius:4px;cursor:pointer}',
    '.wp-block-image:has(.rp-ph) img[src=""]{display:none}',
    '.rp-preview{min-height:44px;pointer-events:auto}.rp-preview *{pointer-events:none}',
    '.rp-preview-label{font:13px system-ui,sans-serif;color:#50575e;padding:12px;border:1px dashed #c3c4c7;border-radius:4px;background:#f6f7f9}.rp-preview-label.is-error{color:#b32d2e}',
    '.rp-source{font:13px/1.6 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:pre-wrap;background:#f6f7f9;color:#1e1e1e;padding:12px;border-radius:4px;border:1px solid #dcdcde;min-height:1.6em}',
    '.rp-source[data-rp-ph]:empty::before{content:attr(data-rp-ph);opacity:.45}',
    '.rp-mark{font:600 11px system-ui,sans-serif;letter-spacing:.08em;text-transform:uppercase;color:#757575;text-align:center;border-top:2px dashed #c3c4c7;padding-top:6px}',
    '.rp-free{border-left:3px solid #dcdcde;padding-left:12px}',
    '[data-rp-empty]{background:#1e1e1e;color:#fff}',
    '.rp-uploading{opacity:.5;animation:rp-pulse 1s infinite alternate}@keyframes rp-pulse{to{opacity:.25}}',
    '[contenteditable=false]{cursor:default}',
    '@media (prefers-reduced-motion:reduce){[data-rp]{transition:none}.rp-uploading{animation:none}}',
  ].join('\n');

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start); else start();
})();
