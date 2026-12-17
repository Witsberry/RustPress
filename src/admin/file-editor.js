/* Theme and Plugin File Editor: tabs, search in files, find and replace, quick open, format,
   autocomplete and VS Code's shortcuts, on CodeMirror 5. Settings come from #rp-fe-config
   (file_editor.rs); files are opened, checked, saved and searched through the same screen with
   X-RP-Ajax requests. Everything from the server is shown with textContent, never as HTML. */
// Formatting, kept apart so Node can test it (file-editor.test.js).
var rpFormat = (function () {
  'use strict';
  function trimTrailing(s) { return s.replace(/[ \t]+$/gm, '').replace(/\n*$/, s.length ? '\n' : ''); }
  // JSON re-indented token by token: numbers and strings stay exactly as written (no rounding of
  // big numbers, duplicate keys kept). Only valid JSON is touched.
  function fmtJson(src, ind) {
    try { JSON.parse(src); } catch (e) { return null; }
    var out = '', depth = 0, i = 0, n = src.length;
    var nl = function () { out += '\n' + ind.repeat(depth); };
    while (i < n) {
      var c = src[i];
      if (c === '"') {
        var j = i + 1;
        while (j < n && src[j] !== '"') { if (src[j] === '\\') j++; j++; }
        out += src.slice(i, j + 1); i = j + 1; continue;
      }
      if (/\s/.test(c)) { i++; continue; }
      if (c === '{' || c === '[') {
        var k = i + 1; while (k < n && /\s/.test(src[k])) k++;
        if (src[k] === (c === '{' ? '}' : ']')) { out += c + src[k]; i = k + 1; continue; }
        out += c; depth++; nl(); i++; continue;
      }
      if (c === '}' || c === ']') { depth--; nl(); out += c; i++; continue; }
      if (c === ',') { out += ','; nl(); i++; continue; }
      if (c === ':') { out += ': '; i++; continue; }
      out += c; i++;
    }
    return out + '\n';
  }
  // CSS: one declaration per line, blocks indented, "prop: value"; strings, comments and url(…)
  // stay as written.
  function fmtCss(src, ind) {
    var out = '', depth = 0, paren = 0, i = 0, n = src.length, space = false;
    var trimEnd = function () { out = out.replace(/[ \t\n]+$/, ''); };
    var nl = function () { trimEnd(); out += '\n' + ind.repeat(depth); };
    var flush = function () { if (space && out && !/[\s(]$/.test(out)) out += ' '; space = false; };
    // A ':' is a declaration's when ';' or '}' comes before the next '{'.
    var isDecl = function (from) {
      for (var j = from, q = null; j < n; j++) {
        var ch = src[j];
        if (q) { if (ch === '\\') j++; else if (ch === q) q = null; continue; }
        if (ch === '"' || ch === "'") q = ch;
        else if (ch === '{') return false;
        else if (ch === ';' || ch === '}') return true;
      }
      return true;
    };
    while (i < n) {
      var c = src[i];
      if (c === '/' && src[i + 1] === '*') {
        var e = src.indexOf('*/', i + 2), end = e < 0 ? n : e + 2;
        flush(); out += src.slice(i, end); i = end; continue;
      }
      if (c === '"' || c === "'") {
        var j = i + 1;
        while (j < n && src[j] !== c && src[j] !== '\n') { if (src[j] === '\\') j++; j++; }
        flush(); out += src.slice(i, Math.min(j + 1, n)); i = j + 1; continue;
      }
      if (/\s/.test(c)) { space = true; i++; continue; }
      if (paren > 0 || c === '(') {
        if (c === '(') paren++; else if (c === ')') paren--;
        flush(); out += c; i++; continue;
      }
      if (c === '{') { trimEnd(); out += ' {'; depth++; nl(); space = false; i++; continue; }
      if (c === '}') {
        depth = Math.max(0, depth - 1); nl(); out += '}';
        if (depth === 0) out += '\n';
        nl(); space = false; i++; continue;
      }
      if (c === ';') { trimEnd(); out += ';'; nl(); space = false; i++; continue; }
      if (c === ':' && depth > 0 && isDecl(i + 1)) { trimEnd(); out += ':'; space = true; i++; while (i < n && /[ \t]/.test(src[i])) i++; continue; }
      if (c === ',') { trimEnd(); out += ','; space = true; i++; continue; }
      flush(); out += c; i++;
    }
    return out.replace(/[ \t]+$/gm, '').replace(/\n{3,}/g, '\n\n').replace(/^\n+/, '').replace(/\s*$/, '\n');
  }
  return { css: fmtCss, json: fmtJson, trim: trimTrailing };
})();
if (typeof module === 'object' && module.exports) module.exports = rpFormat;
(function () {
  'use strict';
  if (typeof document === 'undefined') return;
  var cfgEl = document.getElementById('rp-fe-config');
  if (!cfgEl) return;
  var C = JSON.parse(cfgEl.textContent);
  var $ = function (id) { return document.getElementById(id); };
  var vs = $('rp-vs'), form = $('rp-ed-form'), ta = $('rp-ed-content'), stateEl = $('rp-vs-state');
  var tog = $('rp-vs-toggle'), undoBtn = $('rp-fe-undo'), edEl = $('rp-fe-ed');
  var mac = /Mac|iPhone|iPad|iPod/.test(navigator.platform || navigator.userAgent);
  var MOD = mac ? 'Cmd' : 'Ctrl';
  var MODL = mac ? '⌘' : 'Ctrl+';
  var store = {
    get: function (k) { try { return JSON.parse(localStorage.getItem(k)); } catch (_) { return null; } },
    set: function (k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch (_) {} }
  };
  var el = function (tag, attrs, text) {
    var e = document.createElement(tag);
    if (attrs) for (var k in attrs) { if (k === 'class') e.className = attrs[k]; else e.setAttribute(k, attrs[k]); }
    if (text != null) e.textContent = text;
    return e;
  };
  var mobile = function () { return window.matchMedia('(max-width:900px)').matches; };

  // ---- Side bar: show/hide, resize, filter (also without CodeMirror) ----
  function setTree(open) {
    if (mobile()) { vs.style.setProperty('--bar-h', vs.querySelector('.rp-vs-bar').offsetHeight + 'px'); vs.classList.toggle('drawer', open); }
    else { vs.classList.toggle('notree', !open); store.set('rp-vs-tree', open ? '1' : '0'); }
    tog.setAttribute('aria-pressed', String(open));
    if (cm) setTimeout(function () { cm.refresh(); }, 200);
  }
  function treeOpen() { return mobile() ? vs.classList.contains('drawer') : !vs.classList.contains('notree'); }
  var w = parseInt(store.get('rp-vs-tree-w') || '', 10);
  if (w >= 160 && w <= 600) vs.style.setProperty('--tree-w', w + 'px');
  if (!mobile() && store.get('rp-vs-tree') === '0') setTree(false);
  if (mobile()) tog.setAttribute('aria-pressed', 'false');
  tog.addEventListener('click', function () { setTree(!treeOpen()); });
  var rz = $('rp-vs-resize'), treeEl = $('rp-vs-tree');
  rz.addEventListener('pointerdown', function (e) {
    e.preventDefault(); rz.classList.add('drag');
    var x0 = e.clientX, w0 = treeEl.offsetWidth;
    function mv(ev) { vs.style.setProperty('--tree-w', Math.max(160, Math.min(600, w0 + ev.clientX - x0)) + 'px'); }
    function up() {
      rz.classList.remove('drag');
      document.removeEventListener('pointermove', mv); document.removeEventListener('pointerup', up);
      store.set('rp-vs-tree-w', String(treeEl.offsetWidth)); if (cm) cm.refresh();
    }
    document.addEventListener('pointermove', mv); document.addEventListener('pointerup', up);
  });
  rz.addEventListener('keydown', function (e) {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    var cur = Math.max(160, Math.min(600, treeEl.offsetWidth + (e.key === 'ArrowRight' ? 20 : -20)));
    vs.style.setProperty('--tree-w', cur + 'px'); store.set('rp-vs-tree-w', String(cur));
  });
  $('rp-vs-filter').addEventListener('input', function () {
    var q = this.value.trim().toLowerCase();
    vs.querySelectorAll('.rp-vs-tree nav li.f').forEach(function (li) { li.hidden = q && li.dataset.path.toLowerCase().indexOf(q) < 0; });
    vs.querySelectorAll('.rp-vs-tree nav details').forEach(function (d) {
      var any = d.querySelector('li.f:not([hidden])');
      d.parentElement.hidden = q && !any; if (q && any) d.open = true;
    });
  });

  var cm = null;
  // ---- Without CodeMirror: the plain text box, saved by posting the form ----
  if (!window.CodeMirror) {
    var plainDirty = !!C.dirty;
    ta.addEventListener('input', function () { plainDirty = true; stateEl.textContent = 'Unsaved changes'; });
    form.addEventListener('submit', function () { plainDirty = false; });
    document.addEventListener('keydown', function (e) {
      if ((mac ? e.metaKey : e.ctrlKey) && e.key.toLowerCase() === 's') { e.preventDefault(); plainDirty = false; form.submit(); }
    });
    window.addEventListener('beforeunload', function (e) { if (plainDirty) { e.preventDefault(); e.returnValue = ''; } });
    if (C.tooBig || C.notText) { stateEl.textContent = C.tooBig ? 'This file is too large to edit here.' : 'This file isn’t text (UTF-8), so it can’t be edited here.'; ta.readOnly = true; }
    $('rp-ed-slug').addEventListener('change', function () { location.href = C.picker + encodeURIComponent(this.value); });
    return;
  }

  // ---- Files and languages ----
  var fileSet = new Set(C.files);
  var ext = function (f) { var b = f.split('/').pop(); var i = b.lastIndexOf('.'); return i > 0 ? b.slice(i + 1).toLowerCase() : ''; };
  var base = function (f) { return f.split('/').pop(); };
  function modeOf(f) {
    switch (ext(f)) {
      case 'php': return 'application/x-httpd-php';
      case 'html': case 'htm': case 'twig': return C.kind === 'theme' ? 'jinja2' : 'htmlmixed';
      case 'css': return 'css';
      case 'scss': return 'text/x-scss';
      case 'js': case 'mjs': case 'cjs': return 'javascript';
      case 'json': return { name: 'javascript', json: true };
      case 'py': return 'python';
      case 'md': return 'markdown';
      case 'xml': case 'svg': return 'xml';
      default: return 'text/plain';
    }
  }
  var LANG = { php: 'PHP', html: C.kind === 'theme' ? 'Jinja HTML' : 'HTML', htm: 'HTML', css: 'CSS', scss: 'SCSS', js: 'JavaScript', mjs: 'JavaScript', cjs: 'JavaScript', json: 'JSON', py: 'Python', md: 'Markdown', xml: 'XML', svg: 'SVG', rs: 'Rust', toml: 'TOML' };
  var BADGE = { php: ['php', 'PHP'], js: ['js', 'JS'], mjs: ['js', 'JS'], css: ['css', 'CSS'], scss: ['css', 'CSS'], html: ['html', '<>'], htm: ['html', '<>'], json: ['json', '{}'], md: ['md', 'MD'], py: ['py', 'PY'], rs: ['rs', 'RS'], svg: ['svg', 'SVG'], toml: ['json', 'TML'], txt: ['md', 'TXT'] };
  // Files the server checks as they are typed (the same check the save runs).
  var CHECKED = { php: 1, js: 1, mjs: 1, py: 1, json: 1 };
  if (C.kind === 'theme') CHECKED.html = 1;
  var JINJA = ['block', 'endblock', 'extends', 'include', 'import', 'from', 'for', 'endfor', 'if', 'elif', 'else', 'endif', 'set', 'endset', 'macro', 'endmacro', 'call', 'endcall', 'filter', 'endfilter', 'with', 'endwith', 'raw', 'endraw', 'loop', 'super', 'safe', 'escape', 'default', 'length', 'lower', 'upper', 'title', 'trim', 'join', 'replace', 'striptags', 'truncate', 'date', 'excerpt', 'first', 'last', 'round', 'sort', 'unique'];

  // ---- Requests ----
  // Option+key types characters on a Mac (brackets on many layouts): tab keys use Control there.
  var CLOSE_KEY = mac ? '⌃W' : 'Alt+W', TABN_KEY = mac ? '⌃1 … 9' : 'Alt+1 … 9';
  function tabKey(e) { return mac ? (e.ctrlKey && !e.altKey && !e.metaKey) : (e.altKey && !e.ctrlKey && !e.metaKey); }
  function api(action, data, signal) {
    var fd = new FormData();
    fd.set('_wpnonce', C.nonce); fd.set('do', action); fd.set('slug', C.slug);
    for (var k in data) fd.set(k, data[k]);
    return fetch(C.base, { method: 'POST', body: fd, credentials: 'same-origin', headers: { 'X-RP-Ajax': '1' }, signal: signal })
      .then(function (r) { return r.json().catch(function () { return { ok: false, error: 'The server answered ' + r.status + '. Reload and try again.' }; }); })
      .catch(function (e) {
        if (e && e.name === 'AbortError') return { ok: false, aborted: true };
        return { ok: false, error: 'Couldn’t reach the server. Check your connection; your changes are still here.' };
      });
  }

  // ---- Messages and status bar ----
  var msgEl = el('div', { class: 'rp-fe-msg', role: 'status', 'aria-live': 'polite' }); msgEl.hidden = true;
  var msgT = null;
  function msg(text, err) {
    msgEl.textContent = text; msgEl.classList.toggle('err', !!err); msgEl.hidden = false;
    clearTimeout(msgT); msgT = setTimeout(function () { msgEl.hidden = true; }, err ? 7000 : 3500);
  }
  var emptyEl = el('div', { class: 'rp-fe-empty' }, 'No file open. Pick one from the list, or press ' + MODL + 'P.'); emptyEl.hidden = true;

  // ---- Editor ----
  var fmtOnSave = store.get('rp-fe-fmt') === true;
  var wrap = store.get('rp-fe-wrap') === true;
  var keys = {};
  var bind = function (k, f) { keys[k.replace(/Mod/g, MOD)] = f; };
  bind('Mod-D', 'selectNextOccurrence');
  bind('Shift-Mod-L', 'findAllUnder');
  bind('Shift-Mod-K', 'deleteLine');
  // On a Mac the browser cuts and copies only with ⌘; Ctrl+X/C/V work there too, as people coming
  // from Windows and Linux expect. Cut and copy go through the browser (the clipboard, a whole
  // line when nothing is selected); paste reads the clipboard where the browser allows it.
  if (mac) {
    keys['Ctrl-X'] = function (cm) {
      // Nothing selected: the whole line (VS Code's cut), selected first so the browser cuts it.
      if (!cm.somethingSelected()) {
        cm.setSelections(cm.listSelections().map(function (r) {
          var l = r.head.line, last = l >= cm.lastLine();
          return { anchor: CodeMirror.Pos(last && l > 0 ? l - 1 : l, last && l > 0 ? cm.getLine(l - 1).length : 0), head: last ? CodeMirror.Pos(l, cm.getLine(l).length) : CodeMirror.Pos(l + 1, 0) };
        }));
        // CodeMirror puts a selection into its hidden text box when the key is done; the cut
        // happens now, so put it there first.
        if (cm.display.input && cm.display.input.reset) cm.display.input.reset();
      }
      document.execCommand('cut');
    };
    keys['Ctrl-C'] = function () { document.execCommand('copy'); };
    keys['Ctrl-V'] = function (cm) {
      if (!navigator.clipboard || !navigator.clipboard.readText) return CodeMirror.Pass;
      navigator.clipboard.readText().then(function (t) { if (t) cm.replaceSelection(t, 'end', 'paste'); }, function () { msg('Paste with ⌘V (the browser didn’t allow reading the clipboard).'); });
    };
  }
  bind('Alt-Up', 'swapLineUp');
  bind('Alt-Down', 'swapLineDown');
  bind('Shift-Alt-Down', 'duplicateLine');
  bind('Shift-Alt-Up', 'duplicateLine');
  bind('Mod-/', 'toggleComment');
  bind('Mod-]', 'indentMore');
  bind('Mod-[', 'indentLess');
  bind('Mod-L', 'selectLine');
  bind('Mod-Enter', 'insertLineAfter');
  bind('Shift-Mod-Enter', 'insertLineBefore');
  bind('Mod-Alt-Up', 'addCursorToPrevLine');
  bind('Mod-Alt-Down', 'addCursorToNextLine');
  bind('Shift-Mod-[', 'fold');
  bind('Shift-Mod-]', 'unfold');
  bind('Mod-K Mod-0', 'foldAll');
  bind('Mod-K Mod-J', 'unfoldAll');
  bind('Shift-Mod-\\', 'goToBracket');
  bind('Mod-I', 'autocomplete');
  keys['Ctrl-Space'] = 'autocomplete';
  keys['Alt-Z'] = function () { setWrap(!wrap); };
  keys.Tab = function (c) {
    if (c.somethingSelected()) c.indentSelection('add');
    else if (c.getOption('indentWithTabs')) c.replaceSelection('\t', 'end');
    else c.execCommand('insertSoftTab');
  };
  keys['Shift-Tab'] = 'indentLess';
  var EMPTY = CodeMirror.Doc('', 'text/plain');
  ta.remove();
  var touch = window.matchMedia('(pointer:coarse)').matches;
  cm = CodeMirror(edEl, {
    value: EMPTY,
    // Phones and tablets: the editable-text input works with their keyboards and selection handles.
    inputStyle: touch ? 'contenteditable' : 'textarea', theme: 'material-darker', lineNumbers: true, tabSize: 4, lineWrapping: wrap,
    matchBrackets: true, autoCloseBrackets: true, autoCloseTags: true, matchTags: { bothTags: true },
    styleActiveLine: true, foldGutter: true, gutters: ['CodeMirror-linenumbers', 'CodeMirror-foldgutter'],
    highlightSelectionMatches: { minChars: 2, delay: 150, wordsOnly: true },
    extraKeys: CodeMirror.normalizeKeyMap(keys),
    // Alt+click adds a cursor, as in VS Code (Ctrl/Cmd+click too, as before).
    configureMouse: function (c, repeat, ev) { return { addNew: ev.altKey || (mac ? ev.metaKey : ev.ctrlKey) }; }
  });
  edEl.appendChild(msgEl); edEl.appendChild(emptyEl);
  function setWrap(on) { wrap = on; store.set('rp-fe-wrap', on); cm.setOption('lineWrapping', on); msg('Word wrap ' + (on ? 'on' : 'off') + ' (Alt+Z)'); }

  // ---- Tabs ----
  var KEY = 'rp-fe:' + C.kind + ':' + C.slug;
  var VIEWS = 'rp-fe-views';
  var saved = store.get(KEY) || {};
  var views = store.get(VIEWS) || {};
  var tabs = [], active = null, clock = 0;
  var tabsEl = $('rp-fe-tabs');
  tabsEl.textContent = '';
  var vkey = function (f) { return C.kind + ':' + C.slug + ':' + f; };
  var isDirty = function (t) { return !!t.doc && (t.forceDirty || !t.doc.isClean(t.clean)); };
  function newTab(f, preview) {
    return { file: f, doc: null, clean: 0, mtime: '', backups: 0, preview: !!preview, err: null, errLine: null, loading: null, used: 0, checkT: 0, checkN: 0, saving: null, forceDirty: false };
  }
  var persistT = 0;
  function persist() {
    clearTimeout(persistT);
    persistT = setTimeout(function () {
      store.set(KEY, { tabs: tabs.map(function (t) { return { f: t.file, p: t.preview }; }), active: active ? active.file : null });
      var keysV = Object.keys(views);
      if (keysV.length > 200) keysV.slice(0, keysV.length - 200).forEach(function (k) { delete views[k]; });
      store.set(VIEWS, views);
    }, 300);
  }
  function remember(t) {
    if (!t || !t.doc) return;
    var c = t.doc.getCursor(), info = t.doc === cm.getDoc() ? cm.getScrollInfo() : { left: t.doc.scrollLeft || 0, top: t.doc.scrollTop || 0 };
    var k = vkey(t.file);
    delete views[k];
    views[k] = { l: c.line, c: c.ch, x: info.left, y: info.top };
    persist();
  }
  function renderTabs() {
    var names = {};
    tabs.forEach(function (t) { var b = base(t.file); names[b] = (names[b] || 0) + 1; });
    var frag = document.createDocumentFragment();
    tabs.forEach(function (t, i) {
      var b = el('div', { class: 'rp-fe-tab', role: 'tab', tabindex: t === active ? '0' : '-1', 'aria-selected': String(t === active), title: C.slug + '/' + t.file + (t.preview ? ' (preview: edit or double-click to keep it open)' : ''), draggable: 'true' });
      b.dataset.i = i;
      if (t.preview) b.classList.add('preview');
      if (isDirty(t)) b.classList.add('dirty');
      if (t.err) b.classList.add('err');
      var bd = BADGE[ext(t.file)] || ['', '·'];
      b.appendChild(el('span', { class: 'ft ' + bd[0], 'aria-hidden': 'true' }, bd[1]));
      var dir = t.file.indexOf('/') > 0 ? t.file.slice(0, t.file.lastIndexOf('/')) : '';
      b.appendChild(el('span', { class: 'n' }, base(t.file) + (names[base(t.file)] > 1 && dir ? ' — ' + dir.split('/').pop() : '')));
      var x = el('span', { class: 'x', role: 'button', 'aria-label': 'Close ' + base(t.file) + (isDirty(t) ? ' (unsaved changes)' : ''), title: 'Close (' + CLOSE_KEY + ')' });
      x.appendChild(el('span', { 'aria-hidden': 'true' }, '×'));
      b.appendChild(x);
      frag.appendChild(b);
    });
    tabsEl.textContent = '';
    tabsEl.appendChild(frag);
    var a = tabsEl.querySelector('[aria-selected=true]');
    if (a) a.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }
  function updateTab(t) {
    var i = tabs.indexOf(t), b = tabsEl.children[i];
    if (!b) return;
    b.classList.toggle('dirty', isDirty(t));
    b.classList.toggle('preview', t.preview);
    b.classList.toggle('err', !!t.err);
  }
  tabsEl.addEventListener('click', function (e) {
    var b = e.target.closest('.rp-fe-tab'); if (!b) return;
    var t = tabs[+b.dataset.i]; if (!t) return;
    if (e.target.closest('.x')) closeTab(t); else activate(t);
  });
  tabsEl.addEventListener('auxclick', function (e) {
    if (e.button !== 1) return;
    var b = e.target.closest('.rp-fe-tab'); if (b) { e.preventDefault(); closeTab(tabs[+b.dataset.i]); }
  });
  tabsEl.addEventListener('mousedown', function (e) { if (e.button === 1) e.preventDefault(); });
  tabsEl.addEventListener('dblclick', function (e) {
    var b = e.target.closest('.rp-fe-tab'); if (!b) return;
    var t = tabs[+b.dataset.i]; if (t) { t.preview = false; updateTab(t); persist(); }
  });
  tabsEl.addEventListener('keydown', function (e) {
    var b = e.target.closest('.rp-fe-tab'); if (!b) return;
    var i = +b.dataset.i;
    if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      e.preventDefault();
      var n = tabsEl.children[(i + (e.key === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length];
      if (n) n.focus();
    } else if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); activate(tabs[i]); }
    else if (e.key === 'Delete') { e.preventDefault(); closeTab(tabs[i]); }
  });
  tabsEl.addEventListener('contextmenu', function (e) {
    var b = e.target.closest('.rp-fe-tab'); if (!b) return;
    e.preventDefault();
    var t = tabs[+b.dataset.i];
    menu(e.clientX, e.clientY, [
      ['Save', MODL + 'S', function () { save(t); }],
      ['Save all', mac ? '⌥⌘S' : '', saveAll],
      ['Close', CLOSE_KEY, function () { closeTab(t); }],
      ['Close others', '', function () { closeMany(tabs.filter(function (x) { return x !== t; })); }],
      ['Close to the right', '', function () { closeMany(tabs.slice(tabs.indexOf(t) + 1)); }],
      ['Close saved', '', function () { closeMany(tabs.filter(function (x) { return !isDirty(x); })); }],
      ['Close all', '', function () { closeMany(tabs.slice()); }],
      ['Keep open', '', function () { t.preview = false; updateTab(t); persist(); }],
      ['Copy path', '', function () { if (navigator.clipboard) navigator.clipboard.writeText(t.file).then(function () { msg('Copied ' + t.file); }); }]
    ]);
  });
  // Drag a tab to reorder.
  var dragI = -1;
  tabsEl.addEventListener('dragstart', function (e) { var b = e.target.closest('.rp-fe-tab'); if (b) { dragI = +b.dataset.i; e.dataTransfer.effectAllowed = 'move'; } });
  tabsEl.addEventListener('dragover', function (e) { if (dragI >= 0) e.preventDefault(); });
  tabsEl.addEventListener('drop', function (e) {
    var b = e.target.closest('.rp-fe-tab'); if (!b || dragI < 0) return;
    e.preventDefault();
    var to = +b.dataset.i, t = tabs.splice(dragI, 1)[0];
    tabs.splice(to, 0, t); dragI = -1; renderTabs(); persist();
  });
  tabsEl.addEventListener('dragend', function () { dragI = -1; });

  // Room for one more tab: the least recently used saved tab closes; tabs with unsaved
  // changes never close on their own.
  function room() {
    if (tabs.length < C.maxTabs) return true;
    var c = tabs.filter(function (t) { return t !== active && !isDirty(t); }).sort(function (a, b) { return a.used - b.used; })[0];
    if (!c) { msg('All ' + tabs.length + ' open files have unsaved changes. Save or close one first.', true); return false; }
    closeTab(c, true);
    return true;
  }
  function load(t) {
    if (t.doc) return Promise.resolve(null);
    if (!t.loading) {
      t.loading = (function () {
        if (t.file === C.file && !C.used && !C.tooBig && !C.notText) {
          // The first file comes inside the page (the text box), not in a second request.
          var j = { ok: true, content: ta.value, mtime: C.mtime, backups: C.backups };
          t.forceDirty = !!C.dirty;
          C.used = true;
          return Promise.resolve(j);
        }
        return api('open', { file: t.file });
      })().then(function (j) {
        t.loading = null;
        if (!j.ok) return j.error || 'Couldn’t open the file.';
        t.doc = CodeMirror.Doc(j.content, modeOf(t.file));
        t.clean = t.doc.changeGeneration();
        t.mtime = j.mtime; t.backups = j.backups;
        t.tabs = /\n\t/.test(j.content);
        t.doc.on('change', function () { onChange(t); });
        var v = views[vkey(t.file)];
        if (v) { t.doc.setCursor(v.l, v.c); t.doc.scrollTop = v.y; t.doc.scrollLeft = v.x; }
        return null;
      });
    }
    return t.loading;
  }
  function activate(t, then) {
    if (!t) return Promise.resolve();
    if (active && active !== t) remember(active);
    active = t; t.used = ++clock;
    renderTabs(); markTree(); syncUrl(); persist();
    emptyEl.hidden = true;
    return load(t).then(function (err) {
      if (active !== t) return;
      if (err) { msg(base(t.file) + ': ' + err, true); closeTab(t, true); return; }
      if (cm.getDoc() !== t.doc) cm.swapDoc(t.doc);
      cm.setOption('readOnly', false);
      cm.setOption('indentUnit', ext(t.file) === 'php' ? 4 : 2);
      cm.setOption('indentWithTabs', !!t.tabs);
      updateStatus(); refreshFind();
      if (then) then();
      if (!mobile() || !vs.classList.contains('drawer')) cm.focus();
    });
  }
  function open(f, opt) {
    opt = opt || {};
    if (!fileSet.has(f)) return Promise.resolve();
    var t = tabs.find(function (x) { return x.file === f; });
    if (t) { if (!opt.preview && t.preview) { t.preview = false; } }
    else {
      var reuse = opt.preview ? tabs.find(function (x) { return x.preview && !isDirty(x); }) : null;
      t = newTab(f, opt.preview);
      if (reuse) { remember(reuse); tabs[tabs.indexOf(reuse)] = t; }
      else {
        if (!room()) return Promise.resolve();
        var at = active ? tabs.indexOf(active) + 1 : tabs.length;
        tabs.splice(at, 0, t);
      }
    }
    return activate(t, function () {
      if (opt.line != null) {
        var a = CodeMirror.Pos(opt.line, opt.ch || 0), b = CodeMirror.Pos(opt.line, (opt.ch || 0) + (opt.len || 0));
        t.doc.setSelection(a, b);
        cm.scrollIntoView({ from: a, to: b }, Math.round(cm.getScrollInfo().clientHeight / 3));
      }
    });
  }
  function closeTab(t, force) {
    if (!t) return false;
    if (!force && isDirty(t) && !confirm('Discard your unsaved changes to ' + t.file + '?')) return false;
    remember(t);
    clearTimeout(t.checkT);
    var i = tabs.indexOf(t);
    if (i < 0) return false;
    tabs.splice(i, 1);
    if (active === t) {
      active = null;
      var next = tabs.slice().sort(function (a, b) { return b.used - a.used; })[0];
      if (next) activate(next);
      else { cm.swapDoc(EMPTY); cm.setOption('readOnly', 'nocursor'); emptyEl.hidden = false; renderTabs(); markTree(); updateStatus(); persist(); }
    } else { renderTabs(); persist(); }
    return true;
  }
  function closeMany(list) {
    var dirty = list.filter(isDirty);
    if (dirty.length && !confirm('Discard your unsaved changes to ' + dirty.map(function (t) { return t.file; }).join(', ') + '?')) return;
    list.forEach(function (t) { closeTab(t, true); });
  }
  function cycle(d) {
    if (!tabs.length) return;
    var i = active ? tabs.indexOf(active) : 0;
    activate(tabs[(i + d + tabs.length) % tabs.length]);
  }
  function syncUrl() {
    if (!active) return;
    try { history.replaceState(null, '', C.base + encodeURIComponent(active.file)); } catch (_) {}
  }

  // ---- Changes, checks, saving ----
  function onChange(t) {
    if (t.preview) { t.preview = false; persist(); }
    updateTab(t);
    if (t === active) updateStatus();
    if (CHECKED[ext(t.file)]) { clearTimeout(t.checkT); t.checkT = setTimeout(function () { runCheck(t); }, 700); }
  }
  function runCheck(t) {
    if (!t.doc || tabs.indexOf(t) < 0) return;
    var n = ++t.checkN;
    if (t.checkAbort) t.checkAbort.abort();
    t.checkAbort = window.AbortController ? new AbortController() : null;
    api('check', { file: t.file, content: t.doc.getValue() }, t.checkAbort && t.checkAbort.signal).then(function (j) {
      if (n !== t.checkN || j.aborted || (j.error && !('line' in j) && !j.ok && /server|reach/.test(j.error))) return;
      setErr(t, j.ok ? null : j.error, j.line);
    });
  }
  function setErr(t, e, line) {
    if (t.errLine) { t.doc.removeLineClass(t.errLine, 'background', 'rp-err-line'); t.errLine = null; }
    t.err = e || null;
    if (e && line && line <= t.doc.lineCount()) t.errLine = t.doc.addLineClass(line - 1, 'background', 'rp-err-line');
    t.errAt = line || null;
    updateTab(t);
    if (t === active) updateStatus();
  }
  function save(t, force) {
    t = t || active;
    if (!t || !t.doc) return Promise.resolve(false);
    if (t.saving) return t.saving;
    if (fmtOnSave) format(t, true);
    var gen = t.doc.changeGeneration();
    var content = t.doc.getValue();
    setState('Saving…');
    t.saving = api('save', { file: t.file, content: content, mtime: t.mtime, force: force ? '1' : '' }).then(function (j) {
      t.saving = null;
      if (j.ok) {
        t.clean = gen; t.forceDirty = false; t.mtime = j.mtime; t.backups = j.backups;
        setErr(t, null);
        updateTab(t); if (t === active) updateStatus();
        return true;
      }
      if (j.conflict) {
        updateStatus();
        if (confirm(t.file + ' changed on the server since you opened it (someone else, or an AI agent, may have saved it). Replace it with your version?')) return save(t, true);
        msg('Not saved. Copy your changes, then close and reopen the file to see the server’s version.', true);
        return false;
      }
      if (j.expired) { msg(j.error, true); updateStatus(); return false; }
      // Rolled back: the file was written again, so its time changed.
      if (j.reverted && j.mtime) t.mtime = j.mtime;
      if ('line' in j) setErr(t, j.error, j.line);
      msg((j.reverted ? '' : 'Not saved: ') + j.error, true);
      updateStatus();
      return false;
    });
    return t.saving;
  }
  function saveAll() {
    var list = tabs.filter(isDirty);
    if (!list.length) { msg('Nothing to save.'); return; }
    list.reduce(function (p, t) { return p.then(function () { return save(t); }); }, Promise.resolve()).then(function () {
      var left = tabs.filter(isDirty).length;
      msg(left ? left + ' file(s) not saved.' : 'Saved ' + list.length + ' file(s).', !!left);
    });
  }
  function undoSave() {
    var t = active; if (!t) return;
    if (isDirty(t) && !confirm('Your unsaved changes to ' + t.file + ' will be replaced. Restore the version before your last save?')) return;
    api('undo', { file: t.file, mtime: t.mtime || '' }).then(function (j) {
      if (j.conflict) { msg(t.file + ' changed on the server since you opened it: reopen it before restoring.', true); return; }
      if (!j.ok) { if (j.mtime) t.mtime = j.mtime; msg(j.error, true); return; }
      t.doc.setValue(j.content);
      t.clean = t.doc.changeGeneration(); t.forceDirty = false;
      t.mtime = j.mtime; t.backups = j.backups;
      setErr(t, null); updateTab(t); updateStatus();
      msg(j.message || 'Restored.');
    });
  }
  form.addEventListener('submit', function (e) {
    e.preventDefault();
    save();
  });
  // Undo is a button of its own here (the form's inline confirm is for pages without script).
  var undoBtn = $('rp-fe-undo');
  undoBtn.removeAttribute('onclick');
  undoBtn.addEventListener('click', function (e) { e.preventDefault(); if (active && (isDirty(active) || confirm('Restore the version before your last save?'))) undoSave(); });

  function setState(s) { stateEl.textContent = s; }
  var langEl = $('rp-vs-lang'), posEl = $('rp-vs-pos'), indEl = $('rp-vs-indent');
  var fmtBtn = el('button', { type: 'button', class: 'rp-fe-fmt', title: 'Format the file each time it is saved (Shift+Alt+F formats now)' });
  indEl.after(fmtBtn);
  fmtBtn.addEventListener('click', function () { fmtOnSave = !fmtOnSave; store.set('rp-fe-fmt', fmtOnSave); updateStatus(); });
  function updateStatus() {
    var t = active;
    fmtBtn.textContent = 'Format on save: ' + (fmtOnSave ? 'on' : 'off');
    if (!t || !t.doc) {
      langEl.textContent = ''; posEl.textContent = ''; indEl.textContent = '';
      setState(tabs.some(isDirty) ? 'Unsaved changes in other files' : ''); vs.classList.remove('haserr');
      undoBtn.hidden = true; return;
    }
    langEl.textContent = LANG[ext(t.file)] || 'Plain text';
    indEl.textContent = t.tabs ? 'Tabs' : 'Spaces: ' + (ext(t.file) === 'php' ? 4 : 2);
    updatePos();
    undoBtn.hidden = !(t.backups > 0);
    vs.classList.toggle('haserr', !!t.err);
    stateEl.title = t.err || '';
    if (t.saving) setState('Saving…');
    else if (t.err) setState('Error' + (t.errAt ? ' on line ' + t.errAt : '') + ': ' + t.err);
    else setState(isDirty(t) ? 'Unsaved changes' : 'Saved');
  }
  function updatePos() {
    if (!active || !active.doc) return;
    var c = cm.getCursor(), sel = cm.getSelection();
    var n = cm.listSelections().length;
    posEl.textContent = 'Ln ' + (c.line + 1) + ', Col ' + (c.ch + 1) + (n > 1 ? ' (' + n + ' cursors)' : sel ? ' (' + sel.length + ' selected)' : '');
  }
  var viewT = 0;
  cm.on('cursorActivity', function () { updatePos(); clearTimeout(viewT); viewT = setTimeout(function () { remember(active); }, 400); });
  cm.on('scroll', function () { clearTimeout(viewT); viewT = setTimeout(function () { remember(active); }, 400); });
  window.addEventListener('beforeunload', function (e) {
    remember(active);
    store.set(KEY, { tabs: tabs.map(function (t) { return { f: t.file, p: t.preview }; }), active: active ? active.file : null });
    store.set(VIEWS, views);
    if (tabs.some(isDirty)) { e.preventDefault(); e.returnValue = ''; }
  });

  function format(t, quiet) {
    t = t || active;
    if (!t || !t.doc) return;
    var text = t.doc.getValue(), x = ext(t.file), ind = t.tabs ? '\t' : ' '.repeat(x === 'php' ? 4 : 2), out;
    if (x === 'json') { out = rpFormat.json(text, ind); if (out == null) { if (!quiet) msg('Not formatted: the JSON has an error.', true); return; } }
    else if (x === 'css') out = rpFormat.css(text, ind);
    else if (x === 'md') out = text; // two trailing spaces are a line break in Markdown
    else out = rpFormat.trim(text);
    if (out === text) { if (!quiet) msg('Already formatted.'); return; }
    var c = t.doc.getCursor();
    t.doc.replaceRange(out, CodeMirror.Pos(t.doc.firstLine(), 0), CodeMirror.Pos(t.doc.lastLine()));
    t.doc.setCursor(Math.min(c.line, t.doc.lastLine()), c.ch);
    if (!quiet) msg(x === 'json' || x === 'css' ? 'Formatted.' : 'Removed trailing spaces (full formatting is for CSS and JSON).');
  }

  // ---- Autocomplete: the language's own list, then RustPress/WordPress functions in PHP, then
  // words from the file ----
  function hintAll(c) {
    var cur = c.getCursor(), line = c.getLine(cur.line).slice(0, cur.ch);
    var m = /[\w$]+$/.exec(line), pre = m ? m[0] : '';
    var from = CodeMirror.Pos(cur.line, cur.ch - pre.length);
    var mode = c.getModeAt(cur).name, baseH = null;
    try {
      var h = mode === 'css' ? CodeMirror.hint.css : mode === 'xml' ? CodeMirror.hint.html : mode === 'javascript' && !c.getModeAt(cur).jsonMode ? CodeMirror.hint.javascript : null;
      baseH = h ? h(c, { completeSingle: false }) : null;
    } catch (_) { baseH = null; }
    if (baseH && baseH.list && baseH.list.length && CodeMirror.cmpPos(baseH.from, from) !== 0) return baseH;
    var seen = new Set(), list = [];
    var add = function (w) { var s = typeof w === 'string' ? w : w.text; if (!s || s === pre || seen.has(s)) return; seen.add(s); list.push(w); };
    if (baseH && baseH.list) baseH.list.forEach(add);
    if (pre) {
      var p = pre.toLowerCase();
      if (mode === 'clike' || mode === 'php') (window.rpFeWords || []).forEach(function (w) { if (w.indexOf(p) === 0) add(w); });
      if (mode === 'jinja2') JINJA.forEach(function (w) { if (w.indexOf(p) === 0) add(w); });
      var any = CodeMirror.hint.anyword(c, { word: /[\w$]+/, range: 400 });
      if (any && any.list) any.list.forEach(add);
    }
    if (!list.length) return null;
    return { list: list.slice(0, 60), from: from, to: cur };
  }
  hintAll.supportsSelection = false;
  cm.setOption('hintOptions', { hint: hintAll, completeSingle: false });
  var hintT = 0;
  cm.on('inputRead', function (c, ch) {
    if (ch.origin !== '+input' || c.state.completionActive || c.somethingSelected()) return;
    var last = ch.text[ch.text.length - 1];
    if (!/[\w$]$/.test(last)) return;
    clearTimeout(hintT);
    hintT = setTimeout(function () {
      if (c.state.completionActive) return;
      var cur = c.getCursor(), m = /[\w$]+$/.exec(c.getLine(cur.line).slice(0, cur.ch));
      if (m && m[0].length >= 2 && !/^\d/.test(m[0])) c.showHint({ hint: hintAll, completeSingle: false });
    }, 60);
  });

  // ---- Find and replace in the file ----
  var fopt = { case: false, word: false, regex: false };
  var find = el('div', { class: 'rp-fe-find', role: 'search', 'aria-label': 'Find in file' }); find.hidden = true;
  var fTg = el('button', { type: 'button', class: 'tg', 'aria-label': 'Show replace', 'aria-expanded': 'false', title: 'Replace (' + (mac ? '⌥⌘F' : 'Ctrl+H') + ')' }, '›');
  var fRow = el('div', { class: 'row' }), fBox = el('div', { class: 'box' });
  var fIn = el('input', { type: 'text', 'aria-label': 'Find', placeholder: 'Find', spellcheck: 'false' });
  var optBtn = function (k, label, title) {
    var b = el('button', { type: 'button', class: 'rp-fe-opt', 'aria-pressed': 'false', title: title }, label);
    b.addEventListener('click', function () { fopt[k] = !fopt[k]; b.setAttribute('aria-pressed', String(fopt[k])); refreshFind(); });
    return b;
  };
  fBox.append(fIn, optBtn('case', 'Aa', 'Match case (' + (mac ? '⌥⌘C' : 'Alt+C') + ')'), optBtn('word', 'ab', 'Whole word (' + (mac ? '⌥⌘W' : 'Alt+W') + ')'), optBtn('regex', '.*', 'Regular expression (' + (mac ? '⌥⌘R' : 'Alt+R') + ')'));
  var fCnt = el('span', { class: 'cnt', 'aria-live': 'polite' });
  var fb = function (label, title, fn) { var b = el('button', { type: 'button', class: 'b', title: title, 'aria-label': title }, label); b.addEventListener('click', fn); return b; };
  fRow.append(fBox, fCnt, fb('↑', 'Previous match (Shift+Enter)', function () { findStep(-1); }), fb('↓', 'Next match (Enter)', function () { findStep(1); }), fb('×', 'Close (Escape)', closeFind));
  var rRow = el('div', { class: 'row rrow' }), rBox = el('div', { class: 'box' });
  var rIn = el('input', { type: 'text', 'aria-label': 'Replace', placeholder: 'Replace', spellcheck: 'false' });
  rBox.append(rIn);
  rRow.append(rBox, fb('Replace', 'Replace (Enter)', function () { replaceOne(); }), fb('All', 'Replace all (' + MODL + 'Alt+Enter)', replaceAll));
  find.append(fTg, fRow, rRow);
  edEl.appendChild(find);
  fTg.addEventListener('click', function () { setReplace(!find.classList.contains('rep')); });
  function setReplace(on) { find.classList.toggle('rep', on); fTg.setAttribute('aria-expanded', String(on)); fTg.textContent = on ? '⌄' : '›'; }
  function buildRe(global) {
    var src = fIn.value;
    if (!src) return null;
    var s = fopt.regex ? src : src.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    if (fopt.word) s = '\\b(?:' + s + ')\\b';
    try { return new RegExp(s, (fopt.case ? '' : 'i') + (global ? 'g' : '') + 'm'); } catch (e) { return e; }
  }
  var overlay = null, countT = 0;
  function refreshFind() {
    if (overlay) { cm.removeOverlay(overlay); overlay = null; }
    if (find.hidden || !active || !active.doc) return;
    var re = buildRe(true);
    fCnt.classList.remove('none');
    if (re instanceof Error) { fCnt.textContent = 'Invalid'; fCnt.classList.add('none'); return; }
    if (!re) { fCnt.textContent = ''; return; }
    overlay = { token: function (stream) {
      re.lastIndex = stream.pos;
      var m = re.exec(stream.string);
      if (m && m.index === stream.pos) {
        if (!m[0].length) { stream.next(); return null; }
        stream.pos += m[0].length; return 'searching';
      }
      if (m) stream.pos = m.index; else stream.skipToEnd();
      return null;
    } };
    cm.addOverlay(overlay, { opaque: false });
    clearTimeout(countT); countT = setTimeout(countMatches, 120);
  }
  function countMatches() {
    var re = buildRe(false);
    if (!re || re instanceof Error || !active || !active.doc) return;
    var sc = cm.getSearchCursor(re, CodeMirror.Pos(cm.firstLine(), 0)), n = 0, at = 0, from = cm.getCursor('from');
    while (sc.findNext() && n < 20000) {
      if (CodeMirror.cmpPos(sc.from(), sc.to()) === 0) continue;
      n++;
      if (!at && CodeMirror.cmpPos(sc.from(), from) === 0) at = n;
    }
    fCnt.textContent = n ? (at ? at + ' of ' : '') + (n >= 20000 ? '20000+' : n) : 'No results';
    fCnt.classList.toggle('none', !n);
  }
  function findStep(dir) {
    var re = buildRe(false);
    if (!re || re instanceof Error || !active || !active.doc) return;
    var start = dir > 0 ? cm.getCursor('to') : cm.getCursor('from');
    var sc = cm.getSearchCursor(re, start);
    var ok = dir > 0 ? sc.findNext() : sc.findPrevious();
    if (!ok) {
      sc = cm.getSearchCursor(re, dir > 0 ? CodeMirror.Pos(cm.firstLine(), 0) : CodeMirror.Pos(cm.lastLine()));
      ok = dir > 0 ? sc.findNext() : sc.findPrevious();
    }
    if (!ok) { countMatches(); return; }
    cm.setSelection(sc.from(), sc.to());
    cm.scrollIntoView({ from: sc.from(), to: sc.to() }, 60);
    countMatches();
  }
  function replacement(text) {
    if (!fopt.regex) return rIn.value;
    var re = buildRe(false);
    return text.replace(re, rIn.value);
  }
  function replaceOne() {
    var re = buildRe(false);
    if (!re || re instanceof Error) return;
    var sel = cm.getSelection(), m = sel && re.exec(sel);
    if (m && m.index === 0 && m[0] === sel) cm.replaceSelection(replacement(sel), 'end');
    findStep(1);
  }
  function replaceAll() {
    var re = buildRe(false);
    if (!re || re instanceof Error) return;
    var n = 0;
    cm.operation(function () {
      var sc = cm.getSearchCursor(re, CodeMirror.Pos(cm.firstLine(), 0));
      while (sc.findNext()) {
        if (CodeMirror.cmpPos(sc.from(), sc.to()) === 0) continue;
        sc.replace(replacement(cm.getRange(sc.from(), sc.to()))); n++;
      }
    });
    msg(n ? 'Replaced ' + n + ' match' + (n === 1 ? '' : 'es') + '.' : 'Nothing to replace.');
    countMatches();
  }
  function openFind(rep) {
    if (!active || !active.doc) return;
    var sel = cm.getSelection();
    if (sel && sel.indexOf('\n') < 0 && sel.length < 200) fIn.value = fopt.regex ? sel.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') : sel;
    find.hidden = false; setReplace(!!rep);
    (rep && fIn.value ? rIn : fIn).focus(); (rep && fIn.value ? rIn : fIn).select();
    refreshFind();
  }
  function closeFind() { find.hidden = true; refreshFind(); cm.focus(); }
  var fInT = 0;
  fIn.addEventListener('input', function () { clearTimeout(fInT); fInT = setTimeout(function () { refreshFind(); var re = buildRe(false); if (re && !(re instanceof Error)) { var sc = cm.getSearchCursor(re, cm.getCursor('from')); if (sc.findNext() || (sc = cm.getSearchCursor(re, CodeMirror.Pos(cm.firstLine(), 0))).findNext()) { cm.setSelection(sc.from(), sc.to()); cm.scrollIntoView({ from: sc.from(), to: sc.to() }, 60); } } countMatches(); }, 80); });
  find.addEventListener('keydown', function (e) {
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeFind(); }
    else if (e.key === 'Enter' && e.target === fIn) { e.preventDefault(); findStep(e.shiftKey ? -1 : 1); }
    else if (e.key === 'Enter' && e.target === rIn) { e.preventDefault(); if ((mac ? e.metaKey : e.ctrlKey) && e.altKey) replaceAll(); else replaceOne(); }
    else if (e.altKey && !e.ctrlKey && e.metaKey === mac && /^Key[CWR]$/.test(e.code)) {
      e.preventDefault(); e.stopPropagation();
      var k = { KeyC: 'case', KeyW: 'word', KeyR: 'regex' }[e.code];
      fBox.querySelectorAll('.rp-fe-opt')[['case', 'word', 'regex'].indexOf(k)].click();
    }
  });

  // ---- Pickers: quick open, go to line, shortcuts ----
  var pick = null;
  function closePick() { if (pick) { pick.remove(); pick = null; if (active && active.doc) cm.focus(); } }
  function picker(placeholder, items, onPick, render) {
    closePick();
    pick = el('div', { class: 'rp-fe-pick', role: 'dialog', 'aria-label': placeholder });
    var inp = el('input', { type: 'text', placeholder: placeholder, 'aria-label': placeholder, spellcheck: 'false', role: 'combobox', 'aria-expanded': 'true', 'aria-controls': 'rp-fe-pick-list', 'aria-autocomplete': 'list' });
    var ul = el('ul', { role: 'listbox', id: 'rp-fe-pick-list' });
    pick.append(inp, ul);
    vs.appendChild(pick);
    var sel = 0, shown = [];
    function draw() {
      shown = items(inp.value);
      ul.textContent = '';
      if (!shown.length) { ul.appendChild(el('li', { class: 'hint' }, inp.value ? 'Nothing matches.' : '')); return; }
      sel = Math.min(sel, shown.length - 1);
      shown.forEach(function (it, i) {
        var li = el('li', { role: 'option', id: 'rp-fe-o' + i, 'aria-selected': String(i === sel) });
        render(li, it);
        li.addEventListener('mousedown', function (e) { e.preventDefault(); var v = inp.value; closePick(); onPick(it, v); });
        ul.appendChild(li);
      });
      inp.setAttribute('aria-activedescendant', 'rp-fe-o' + sel);
      var a = ul.children[sel]; if (a) a.scrollIntoView({ block: 'nearest' });
    }
    inp.addEventListener('input', function () { sel = 0; draw(); });
    inp.addEventListener('keydown', function (e) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); if (shown.length) { sel = (sel + (e.key === 'ArrowDown' ? 1 : -1) + shown.length) % shown.length; draw(); } }
      else if (e.key === 'Enter') { e.preventDefault(); var it = shown[sel], v = inp.value; closePick(); if (it) onPick(it, v); }
      else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closePick(); }
    });
    inp.addEventListener('blur', function () { setTimeout(function () { if (pick && !pick.contains(document.activeElement)) closePick(); }, 100); });
    draw(); inp.focus();
    return inp;
  }
  // Letters in order, best when they start words or sit in the file name.
  function fuzzy(q, s) {
    var sl = s.toLowerCase(), qi = 0, score = 0, last = -2, idx = [], b = sl.lastIndexOf('/') + 1;
    for (var i = 0; i < sl.length && qi < q.length; i++) {
      if (sl[i] !== q[qi]) continue;
      score += 1 + (i === last + 1 ? 5 : 0) + (i >= b ? 2 : 0) + (i === b || '/-_.'.indexOf(sl[i - 1]) >= 0 ? 3 : 0);
      idx.push(i); last = i; qi++;
    }
    return qi === q.length ? { s: score - s.length * 0.01, idx: idx } : null;
  }
  function quickOpen() {
    var recent = tabs.slice().sort(function (a, b) { return b.used - a.used; }).map(function (t) { return t.file; });
    picker('Go to file (type :12 to go to a line)', function (v) {
      var q = v.replace(/:\d*(:\d*)?$/, '').trim().toLowerCase().replace(/\s+/g, '');
      if (v.trim().charAt(0) === ':') return [{ line: true }];
      if (!q) return recent.concat(C.files.filter(function (f) { return recent.indexOf(f) < 0; })).slice(0, 50).map(function (f) { return { f: f, idx: [] }; });
      var out = [];
      C.files.forEach(function (f) { var m = fuzzy(q, f); if (m) out.push({ f: f, s: m.s, idx: m.idx }); });
      return out.sort(function (a, b) { return b.s - a.s; }).slice(0, 50);
    }, function (it, v) {
      var m = /:(\d+)(?::(\d+))?$/.exec(v.trim());
      if (it.line) { if (m) gotoLine(+m[1], +(m[2] || 1)); return; }
      open(it.f).then(function () { if (m) gotoLine(+m[1], +(m[2] || 1)); });
    }, function (li, it) {
      if (it.line) { li.textContent = 'Go to line'; return; }
      var name = el('span'), b = it.f.lastIndexOf('/') + 1, set = new Set(it.idx);
      for (var i = b; i < it.f.length; i++) { if (set.has(i)) name.appendChild(el('b', null, it.f[i])); else name.appendChild(document.createTextNode(it.f[i])); }
      li.append(name, el('span', { class: 'p' }, b ? it.f.slice(0, b - 1) : ''));
    });
  }
  function gotoLine(l, c) {
    if (!active || !active.doc) return;
    var p = CodeMirror.Pos(Math.max(0, Math.min(l - 1, cm.lastLine())), Math.max(0, (c || 1) - 1));
    cm.setCursor(p); cm.scrollIntoView(p, Math.round(cm.getScrollInfo().clientHeight / 3)); cm.focus();
  }
  function goToLinePrompt() {
    if (!active || !active.doc) return;
    var inp = picker('Line number (or line:column), 1 to ' + cm.lineCount(), function () { return []; }, function () {}, function () {});
    inp.addEventListener('keydown', function (e) {
      if (e.key !== 'Enter') return;
      var m = /^\s*:?(\d+)(?::(\d+))?\s*$/.exec(inp.value);
      closePick(); if (m) gotoLine(+m[1], +(m[2] || 1));
    }, true);
  }
  var SHORTCUTS = [
    [MODL + 'S', 'Save'], [mac ? '⌥⌘S' : 'Right-click a tab', 'Save all'], [MODL + 'P', 'Go to file'], [MODL + 'G', 'Go to line'],
    [MODL + 'Shift+F', 'Search in files'], [MODL + 'Shift+E', 'Files'], [MODL + 'B', 'Show or hide the side bar'],
    [MODL + 'F', 'Find'], [mac ? '⌥⌘F' : 'Ctrl+H', 'Replace'], ['F3 / Shift+F3', 'Next / previous match'],
    [CLOSE_KEY, 'Close file'], ['Alt+PageDown / PageUp', 'Next / previous file'], [TABN_KEY, 'Go to file 1 … 9'],
    [MODL + 'D', 'Select next match'], [MODL + 'Shift+L', 'Select all matches'], ['Alt+click', 'Add a cursor'],
    [MODL + 'Alt+↑ / ↓', 'Add a cursor above / below'], ['Alt+↑ / ↓', 'Move line'], ['Shift+Alt+↑ / ↓', 'Copy line'],
    [MODL + 'Shift+K', 'Delete line'], [MODL + 'L', 'Select line'], [MODL + '/', 'Toggle comment'],
    [MODL + '] / [', 'Indent / outdent'], [MODL + 'Enter', 'New line below'], [MODL + 'Shift+[ / ]', 'Fold / unfold'],
    [MODL + 'K ' + MODL + '0 / J', 'Fold all / unfold all'], ['Ctrl+Space', 'Suggestions'], ['Shift+Alt+F', 'Format file'],
    ['Alt+Z', 'Word wrap'], [MODL + 'Z / ' + MODL + 'Shift+Z', 'Undo / redo'], ['F1', 'This list']
  ];
  function help() {
    closePick();
    pick = el('div', { class: 'rp-fe-pick', role: 'dialog', 'aria-label': 'Keyboard shortcuts', tabindex: '-1' });
    var h = el('div', { class: 'hint' }, 'Keyboard shortcuts (Escape to close)');
    var k = el('div', { class: 'rp-fe-keys' });
    SHORTCUTS.forEach(function (s) { var d = el('div'); d.append(el('span', null, s[1]), el('kbd', null, s[0])); k.appendChild(d); });
    pick.append(h, k);
    pick.addEventListener('keydown', function (e) { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closePick(); } });
    vs.appendChild(pick); pick.focus();
  }
  $('rp-vs-hint').textContent = MODL + 'S save · ' + MODL + 'P open · ' + MODL + 'Shift+F search · F1 shortcuts';

  // ---- Menu (tab right-click) ----
  var menuEl = null;
  function closeMenu() { if (menuEl) { menuEl.remove(); menuEl = null; } }
  function menu(x, y, items) {
    closeMenu();
    menuEl = el('div', { class: 'rp-fe-menu', role: 'menu' });
    items.forEach(function (it) {
      var b = el('button', { type: 'button', role: 'menuitem' });
      b.append(el('span', null, it[0]), el('kbd', null, it[1]));
      b.addEventListener('click', function () { closeMenu(); it[2](); });
      menuEl.appendChild(b);
    });
    document.body.appendChild(menuEl);
    var r = menuEl.getBoundingClientRect();
    menuEl.style.left = Math.max(8, Math.min(x, innerWidth - r.width - 8)) + 'px';
    menuEl.style.top = Math.max(8, Math.min(y, innerHeight - r.height - 8)) + 'px';
    menuEl.firstChild.focus();
    menuEl.addEventListener('keydown', function (e) {
      var bs = Array.prototype.slice.call(menuEl.children), i = bs.indexOf(document.activeElement);
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); bs[(i + (e.key === 'ArrowDown' ? 1 : -1) + bs.length) % bs.length].focus(); }
      else if (e.key === 'Escape') { e.preventDefault(); closeMenu(); }
    });
  }
  document.addEventListener('mousedown', function (e) { if (menuEl && !menuEl.contains(e.target)) closeMenu(); });

  // ---- File tree ----
  var nav = treeEl.querySelector('nav');
  function markTree() {
    var cur = nav.querySelector('a.cur');
    if (cur) { cur.classList.remove('cur'); cur.removeAttribute('aria-current'); }
    if (!active) return;
    var li = nav.querySelector('li.f[data-path="' + CSS.escape(active.file) + '"]');
    if (!li) return;
    var a = li.querySelector('a'); a.classList.add('cur'); a.setAttribute('aria-current', 'page');
    for (var d = li.parentElement; d && d !== nav; d = d.parentElement) if (d.tagName === 'DETAILS') d.open = true;
    a.scrollIntoView({ block: 'nearest' });
  }
  nav.addEventListener('click', function (e) {
    var a = e.target.closest('a'); if (!a || e.ctrlKey || e.metaKey || e.shiftKey) return;
    e.preventDefault();
    open(a.parentElement.dataset.path, { preview: true });
    if (mobile()) setTree(false);
  });
  nav.addEventListener('dblclick', function (e) {
    var a = e.target.closest('a'); if (!a) return;
    e.preventDefault(); open(a.parentElement.dataset.path);
  });

  // ---- Side bar views and search in files ----
  var views2 = treeEl.querySelector('.rp-fe-views'), vFiles = $('rp-fe-v-files'), vSearch = $('rp-fe-v-search');
  var paneFiles = $('rp-fe-explorer'), paneSearch = $('rp-fe-search');
  views2.hidden = false;
  function showView(which) {
    var s = which === 'search';
    paneFiles.hidden = s; paneSearch.hidden = !s;
    vFiles.setAttribute('aria-selected', String(!s)); vSearch.setAttribute('aria-selected', String(s));
    if (!treeOpen()) setTree(true);
    if (s) { var sel = active && active.doc ? cm.getSelection() : ''; if (sel && sel.indexOf('\n') < 0 && sel.length < 200) sIn.value = sel; sIn.focus(); sIn.select(); if (sIn.value) runSearch(); }
    else $('rp-vs-filter').focus();
  }
  vFiles.addEventListener('click', function () { showView('files'); });
  vSearch.addEventListener('click', function () { showView('search'); });
  var sopt = { case: false, word: false, regex: false };
  var sq = el('div', { class: 'rp-fe-sq' });
  var sIn = el('input', { type: 'text', placeholder: 'Search', 'aria-label': 'Search in files', spellcheck: 'false' });
  sq.appendChild(sIn);
  [['case', 'Aa', 'Match case'], ['word', 'ab', 'Whole word'], ['regex', '.*', 'Regular expression']].forEach(function (o) {
    var b = el('button', { type: 'button', class: 'rp-fe-opt', 'aria-pressed': 'false', title: o[2], 'aria-label': o[2] }, o[1]);
    b.addEventListener('click', function () { sopt[o[0]] = !sopt[o[0]]; b.setAttribute('aria-pressed', String(sopt[o[0]])); runSearch(); });
    sq.appendChild(b);
  });
  var incIn = el('input', { type: 'text', placeholder: 'Files to include (e.g. templates/, .css)', 'aria-label': 'Files to include', spellcheck: 'false' });
  var sNote = el('p', { class: 'rp-fe-snote', 'aria-live': 'polite' });
  var sRes = el('div', { class: 'rp-fe-results' });
  paneSearch.append(sq, incIn, sNote, sRes);
  var sCtl = null, sT = 0, sN = 0;
  function runSearch() {
    clearTimeout(sT);
    sT = setTimeout(function () {
      if (sCtl) sCtl.abort();
      var q = sIn.value, n = ++sN;
      if (!q) { sRes.textContent = ''; sNote.textContent = ''; return; }
      sCtl = typeof AbortController === 'function' ? new AbortController() : null;
      sNote.classList.remove('err'); sNote.textContent = 'Searching…';
      api('search', { q: q, case: sopt.case ? '1' : '', word: sopt.word ? '1' : '', regex: sopt.regex ? '1' : '', include: incIn.value }, sCtl && sCtl.signal).then(function (j) {
        if (n !== sN || j.aborted) return;
        if (!j.ok) { sNote.textContent = j.error; sNote.classList.add('err'); sRes.textContent = ''; return; }
        drawResults(j);
      });
    }, 250);
  }
  sIn.addEventListener('input', runSearch); incIn.addEventListener('input', runSearch);
  sIn.addEventListener('keydown', function (e) { if (e.key === 'Enter') { e.preventDefault(); runSearch(); } });
  function drawResults(j) {
    var unsaved = tabs.filter(isDirty).length;
    sNote.textContent = (j.total ? j.total + ' result' + (j.total === 1 ? '' : 's') + ' in ' + j.files.length + ' file' + (j.files.length === 1 ? '' : 's') + '.' : 'No results.') +
      (j.truncated ? ' Stopped early: narrow the search.' : '') + (j.skipped ? ' Skipped ' + j.skipped + ' file' + (j.skipped === 1 ? '' : 's') + ' over 1 MB.' : '') + (unsaved ? ' Searches saved files; ' + unsaved + ' open file' + (unsaved === 1 ? ' has' : 's have') + ' unsaved changes.' : '');
    var frag = document.createDocumentFragment();
    j.files.forEach(function (f) {
      var d = el('details'); d.open = j.files.length <= 30;
      var s = el('summary'), bd = BADGE[ext(f.file)] || ['', '·'], dir = f.file.lastIndexOf('/');
      s.append(el('span', { class: 'ft ' + bd[0], 'aria-hidden': 'true' }, bd[1]), el('span', null, base(f.file)), el('span', { class: 'dir' }, dir > 0 ? f.file.slice(0, dir) : ''), el('span', { class: 'cnt' }, String(f.matches.length)));
      d.appendChild(s);
      f.matches.forEach(function (m) {
        var b = el('button', { type: 'button', class: 'rp-fe-hit', title: f.file + ':' + (m.line + 1) });
        b.appendChild(el('span', { class: 'ln' }, String(m.line + 1)));
        var t = m.text, a = m.at, lead = t.slice(0, a).replace(/^\s+/, '');
        if (lead.length > 14) lead = '…' + lead.slice(-14); else if (m.prefix) lead = '…' + lead;
        b.appendChild(document.createTextNode(lead));
        b.appendChild(el('mark', null, t.slice(a, a + m.len)));
        b.appendChild(document.createTextNode(t.slice(a + m.len)));
        b.addEventListener('click', function () { open(f.file, { line: m.line, ch: m.ch, len: m.len, preview: true }); if (mobile()) setTree(false); });
        d.appendChild(b);
      });
      frag.appendChild(d);
    });
    sRes.textContent = ''; sRes.appendChild(frag);
  }

  // ---- Keys for the whole editor (VS Code's where the browser allows them) ----
  document.addEventListener('keydown', function (e) {
    if (!vs.isConnected) return;
    var m = mac ? e.metaKey : e.ctrlKey, k = (e.key || '').toLowerCase(), code = e.code || '';
    var stop = function () { e.preventDefault(); e.stopPropagation(); };
    // Ctrl+Alt is AltGr on many keyboards (it types letters): Save all is ⌥⌘S on Macs only.
    if (m && !e.shiftKey && code === 'KeyS' && (!e.altKey || mac)) { stop(); if (e.altKey) saveAll(); else save(); }
    else if (m && !e.shiftKey && !e.altKey && k === 'p') { stop(); quickOpen(); }
    else if (m && e.shiftKey && !e.altKey && code === 'KeyF') { stop(); showView('search'); }
    else if (m && e.shiftKey && !e.altKey && code === 'KeyE') { stop(); showView('files'); }
    else if (m && !e.shiftKey && !e.altKey && k === 'b') { stop(); setTree(!treeOpen()); }
    else if (m && !e.shiftKey && !e.altKey && k === 'g') { stop(); goToLinePrompt(); }
    else if (e.key === 'F1') { stop(); help(); }
    else if (tabKey(e) && !e.shiftKey && code === 'KeyW' && !find.contains(e.target)) { stop(); if (active) closeTab(active); }
    else if (e.altKey && !m && (e.key === 'PageDown' || e.key === 'PageUp')) { stop(); cycle(e.key === 'PageDown' ? 1 : -1); }
    else if (tabKey(e) && !e.shiftKey && /^Digit[1-9]$/.test(code)) { stop(); var n = +code.slice(5); activate(n === 9 ? tabs[tabs.length - 1] : tabs[n - 1]); }
    else if (e.altKey && e.shiftKey && !m && code === 'KeyF') { stop(); format(); }
    else if (e.key === 'F3' && !find.hidden) { stop(); findStep(e.shiftKey ? -1 : 1); }
    else if (m && !e.shiftKey && !e.altKey && k === 'f' && active && active.doc && !paneSearch.contains(e.target)) { stop(); openFind(false); }
    else if ((!mac && m && !e.shiftKey && !e.altKey && k === 'h') || (mac && m && e.altKey && code === 'KeyF')) { if (active && active.doc) { stop(); openFind(true); } }
    else if (e.key === 'Escape') { if (menuEl) { stop(); closeMenu(); } else if (pick) { stop(); closePick(); } else if (!find.hidden && edEl.contains(e.target)) { stop(); closeFind(); } else if (mobile() && treeOpen()) setTree(false); }
  }, true);

  $('rp-ed-slug').addEventListener('change', function () {
    var dirty = tabs.filter(isDirty);
    if (dirty.length && !confirm('You have unsaved changes in ' + dirty.length + ' file(s). Leave them?')) { this.value = C.slug; return; }
    tabs.forEach(function (t) { t.forceDirty = false; if (t.doc) t.clean = t.doc.changeGeneration(); });
    location.href = C.picker + encodeURIComponent(this.value);
  });

  // ---- Full screen (phones start in it), staying above the on-screen keyboard ----
  var fullBtn = $('rp-fe-full'), moreBtn = $('rp-fe-more');
  fullBtn.hidden = false; moreBtn.hidden = false;
  var vv = window.visualViewport;
  function fitViewport() {
    if (!vs.classList.contains('full') || !vv) { vs.style.removeProperty('--vvh'); vs.style.removeProperty('--vvt'); return; }
    vs.style.setProperty('--vvh', vv.height + 'px');
    vs.style.setProperty('--vvt', vv.offsetTop + 'px');
  }
  function setFull(on) {
    vs.classList.toggle('full', on);
    document.documentElement.classList.toggle('rp-fe-noscroll', on);
    fullBtn.setAttribute('aria-pressed', String(on));
    fullBtn.title = on ? 'Leave full screen' : 'Full screen';
    store.set('rp-fe-full-' + (mobile() ? 'm' : 'd'), on);
    fitViewport();
    setTimeout(function () { cm.refresh(); }, 50);
  }
  fullBtn.addEventListener('click', function () { setFull(!vs.classList.contains('full')); });
  if (vv) { vv.addEventListener('resize', fitViewport); vv.addEventListener('scroll', fitViewport); }
  var fullPref = store.get('rp-fe-full-' + (mobile() ? 'm' : 'd'));
  if (fullPref === true || (fullPref == null && mobile())) setFull(true);
  // The files drawer closes when the code is touched.
  edEl.addEventListener('pointerdown', function () { if (mobile() && treeOpen()) setTree(false); });

  // ---- Coding keys above the on-screen keyboard ----
  var keybar = $('rp-fe-keybar');
  var KEYS = [
    ['⇥', 'Tab', function () { keys.Tab(cm); }], ['⇤', 'Outdent', function () { cm.execCommand('indentLess'); }],
    ['{', null, '{'], ['}', null, '}'], ['(', null, '('], [')', null, ')'], ['[', null, '['], [']', null, ']'],
    ['<', null, '<'], ['>', null, '>'], ['/', null, '/'], ['=', null, '='], ['"', null, '"'], ["'", null, "'"],
    [';', null, ';'], [':', null, ':'], ['$', null, '$'], ['-', null, '-'], ['_', null, '_'], ['!', null, '!'], ['&', null, '&'], ['|', null, '|'], ['#', null, '#'], ['`', null, '`'],
    ['←', 'Left', function () { cm.execCommand('goCharLeft'); }], ['→', 'Right', function () { cm.execCommand('goCharRight'); }],
    ['↑', 'Up', function () { cm.execCommand('goLineUp'); }], ['↓', 'Down', function () { cm.execCommand('goLineDown'); }],
    ['↶', 'Undo', function () { cm.undo(); }], ['↷', 'Redo', function () { cm.redo(); }],
    ['//', 'Toggle comment', function () { cm.execCommand('toggleComment'); }], ['⌕', 'Find', function () { openFind(false); }]
  ];
  KEYS.forEach(function (k) {
    var b = el('button', { type: 'button', 'aria-label': k[1] || k[0] }, k[0]);
    // Keep the keyboard open: the editor never loses focus.
    b.addEventListener('pointerdown', function (e) { e.preventDefault(); });
    b.addEventListener('click', function () {
      if (!active || !active.doc) return;
      if (typeof k[2] === 'string') cm.replaceSelection(k[2], 'end', '+input'); else k[2]();
      if (k[1] !== 'Find') cm.focus();
    });
    keybar.appendChild(b);
  });
  keybar.hidden = !touch;

  // ---- More actions (and the same on phones, where there are no shortcuts) ----
  moreBtn.addEventListener('click', function () {
    var r = moreBtn.getBoundingClientRect();
    var t = active;
    menu(r.right - 220, r.bottom + 4, [
      ['Go to file', MODL + 'P', quickOpen],
      ['Search in files', MODL + 'Shift+F', function () { showView('search'); }],
      ['Find', MODL + 'F', function () { openFind(false); }],
      ['Replace', mac ? '⌥⌘F' : 'Ctrl+H', function () { openFind(true); }],
      ['Go to line', MODL + 'G', goToLinePrompt],
      ['Format file', 'Shift+Alt+F', function () { format(); }],
      ['Format on save: ' + (fmtOnSave ? 'on' : 'off'), '', function () { fmtOnSave = !fmtOnSave; store.set('rp-fe-fmt', fmtOnSave); updateStatus(); msg('Format on save ' + (fmtOnSave ? 'on' : 'off') + '.'); }],
      ['Word wrap: ' + (wrap ? 'on' : 'off'), 'Alt+Z', function () { setWrap(!wrap); }],
      ['Save all', mac ? '⌥⌘S' : '', saveAll],
      ['Undo last save', '', function () { if (t && t.backups > 0 && confirm('Restore the version before your last save?')) undoSave(); else if (t) msg('There is no earlier version to restore.'); }],
      ['Close file', CLOSE_KEY, function () { if (t) closeTab(t); }],
      ['Close saved files', '', function () { closeMany(tabs.filter(function (x) { return !isDirty(x); })); }],
      ['Keyboard shortcuts', 'F1', help]
    ]);
  });

  // ---- Start: reopen the tabs from last time (contents load when a tab is shown) ----
  var start = (saved.tabs || []).filter(function (x) { return x && fileSet.has(x.f); }).slice(0, C.maxTabs);
  start.forEach(function (x) { tabs.push(newTab(x.f, x.p)); });
  var first = C.asked || !saved.active || !fileSet.has(saved.active) ? C.file : saved.active;
  if (first && !tabs.some(function (t) { return t.file === first; })) {
    if (tabs.length >= C.maxTabs) tabs.shift();
    tabs.push(newTab(first, false));
  }
  if (first) activate(tabs.find(function (t) { return t.file === first; }));
  else { cm.setOption('readOnly', 'nocursor'); emptyEl.hidden = false; renderTabs(); updateStatus(); }
})();
