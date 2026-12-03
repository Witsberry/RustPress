// RustPress admin behaviour, written as Alpine.js components.
// Every component talks to wp-admin/admin-ajax.php and answers {success, data}.
document.addEventListener('alpine:init', () => {
  const cfg = window.rpAdmin || {};

  // POST to admin-ajax.php; resolves to `data` or throws with the server's message.
  const ajax = async (action, fields = {}) => {
    const body = new FormData();
    body.append('action', action);
    for (const [k, v] of Object.entries(fields)) body.append(k, v);
    const res = await fetch(cfg.ajaxUrl, { method: 'POST', body, credentials: 'same-origin' });
    const json = await res.json().catch(() => ({ success: false, data: { message: 'Unexpected answer from the server.' } }));
    if (!json.success) throw new Error((json.data && json.data.message) || 'Request failed.');
    return json.data;
  };

  // Upload with progress (fetch can't report upload progress; XMLHttpRequest can).
  const upload = (action, fields, onProgress) =>
    new Promise((resolve, reject) => {
      const body = new FormData();
      body.append('action', action);
      for (const [k, v] of Object.entries(fields)) body.append(k, v);
      const xhr = new XMLHttpRequest();
      xhr.open('POST', cfg.ajaxUrl);
      xhr.upload.onprogress = (e) => e.lengthComputable && onProgress(Math.round((e.loaded / e.total) * 100));
      xhr.onload = () => {
        let json;
        try { json = JSON.parse(xhr.responseText); } catch (_) { json = { success: false, data: { message: 'Unexpected answer from the server.' } }; }
        json.success ? resolve(json.data) : reject(new Error((json.data && json.data.message) || 'Upload failed.'));
      };
      xhr.onerror = () => reject(new Error('The connection was lost during the upload.'));
      xhr.send(body);
    });

  window.rpAjax = ajax;

  // Media › Add New: drag and drop, several files at once, a progress bar each.
  Alpine.data('mediaUploader', (nonce) => ({
    items: [],
    dragging: false,
    pick(e) { this.add(e.target.files); e.target.value = ''; },
    drop(e) { this.dragging = false; this.add(e.dataTransfer.files); },
    add(files) {
      for (const file of files) {
        const item = Alpine.reactive({ name: file.name, size: file.size, progress: 0, state: 'uploading', error: '', result: null });
        this.items.unshift(item);
        upload('upload-attachment', { _ajax_nonce: nonce, 'async-upload': file }, (p) => (item.progress = p))
          .then((data) => { item.progress = 100; item.state = 'done'; item.result = data; })
          .catch((err) => { item.state = 'error'; item.error = err.message; });
      }
    },
    size(n) { return n > 1048576 ? (n / 1048576).toFixed(1) + ' MB' : Math.max(1, Math.round(n / 1024)) + ' KB'; },
  }));

  // Plugins › Add New: upload a .zip with a progress bar.
  Alpine.data('pluginUploader', (nonce) => ({
    file: null,
    activate: true,
    replace: false,
    progress: 0,
    state: 'idle',
    message: '',
    warning: '',
    result: null,
    choose(e) { this.file = e.target.files[0] || null; this.state = 'idle'; this.message = ''; },
    async send() {
      if (!this.file) return;
      this.state = 'uploading'; this.progress = 0; this.message = ''; this.warning = '';
      const fields = { _ajax_nonce: nonce, pluginzip: this.file };
      if (this.activate) fields.activate = '1';
      if (this.replace) fields.replace = '1';
      try {
        const data = await upload('install-plugin', fields, (p) => (this.progress = p));
        this.result = data;
        this.state = 'done';
        this.warning = data.warning || '';
        this.message = (data.package ? `Package installed: ${data.name}.` : `Plugin “${data.name}” ${data.replaced ? 'updated' : 'installed'} successfully.${data.signed ? ' ' + data.signed + '.' : ''}`) +
          (data.activated ? ' It is now active.' : data.activation_error ? ` It could not be activated: ${data.activation_error}` : '');
      } catch (err) {
        this.state = 'error';
        this.message = err.message;
      }
    },
  }));

  // Plugins list: activate / deactivate without reloading.
  Alpine.data('pluginRow', (slug, active, nonce) => ({
    active, busy: false, error: '',
    async toggle() {
      this.busy = true; this.error = '';
      try {
        const data = await ajax('toggle-plugin', { _ajax_nonce: nonce, plugin: slug, status: this.active ? 'inactive' : 'active' });
        this.active = data.active;
      } catch (err) { this.error = err.message; }
      this.busy = false;
    },
  }));

  // Comments list: approve, unapprove, spam, trash, restore, remove in place.
  Alpine.data('commentRow', (id, status, nonce) => ({
    status, busy: false, error: '', gone: false,
    async set(next) {
      this.busy = true; this.error = '';
      try {
        const data = await ajax('moderate-comment', { _ajax_nonce: nonce, id, status: next });
        this.status = data.status;
        const badge = document.querySelector('#adminmenu .awaiting');
        if (badge) { badge.textContent = data.pending; badge.style.display = data.pending > 0 ? '' : 'none'; }
        const view = new URLSearchParams(location.search).get('comment_status') || 'all';
        const visible = { all: ['0', '1'], moderated: ['0'], approved: ['1'], spam: ['spam'], trash: ['trash'] }[view] || ['0', '1'];
        if (!visible.includes(this.status)) this.gone = true;
      } catch (err) { this.error = err.message; }
      this.busy = false;
    },
  }));

  // Posts list: trash and restore in place.
  Alpine.data('postRow', (id, nonce) => ({
    gone: false, busy: false, error: '', undo: false,
    async trash() {
      this.busy = true;
      try { await ajax('trash-post', { _ajax_nonce: nonce, id }); this.gone = true; this.undo = true; }
      catch (err) { this.error = err.message; }
      this.busy = false;
    },
    async restore() {
      try { await ajax('untrash-post', { _ajax_nonce: nonce, id }); this.gone = false; this.undo = false; }
      catch (err) { this.error = err.message; }
    },
  }));

  // Dashboard: which boxes show (Screen Options) and where they are, saved for this user.
  const saveDashboard = async (nonce, hidden) => {
    const order = {};
    document.querySelectorAll('#dashboard-widgets .dash-col[data-col]').forEach((c) => {
      order[c.dataset.col] = [...c.querySelectorAll(':scope > .postbox[data-widget]')].map((b) => b.dataset.widget);
    });
    const fields = { _ajax_nonce: nonce, order: JSON.stringify(order) };
    if (hidden) fields.hidden = JSON.stringify(hidden);
    return ajax('dashboard-prefs', fields);
  };
  let dashboardNonce = '';
  Alpine.data('dashboardPrefs', (nonce, hidden) => ({
    open: false, hidden, error: '',
    init() { dashboardNonce = nonce; },
    shown(id) { return !this.hidden.includes(id); },
    async toggle(id, on) {
      this.hidden = on ? this.hidden.filter((x) => x !== id) : [...new Set([...this.hidden, id])];
      const box = id === 'welcome' ? document.querySelector('.welcome-panel') : document.getElementById('dw-' + id);
      if (box && !on) box.hidden = true;
      if (box && on) box.hidden = false;
      try {
        this.error = '';
        await saveDashboard(nonce, this.hidden);
        // A box that was hidden wasn't drawn at all: draw it now.
        if (on && !box) location.reload();
      } catch (err) { this.error = err.message; }
    },
  }));
  Alpine.data('dashboardBoxes', () => ({
    dragged: null,
    // Names unique to this component: boxes inside (Quick Draft) have their own save().
    saveLayout() { saveDashboard(dashboardNonce).catch(() => {}); },
    move(el, dir) {
      const box = el.closest('.postbox');
      const col = box.parentElement;
      if (dir === 'up' && box.previousElementSibling) col.insertBefore(box, box.previousElementSibling);
      else if (dir === 'down' && box.nextElementSibling) col.insertBefore(box.nextElementSibling, box);
      else if (dir === 'other') {
        const other = [...document.querySelectorAll('#dashboard-widgets .dash-col[data-col]')].find((c) => c !== col);
        if (other) other.prepend(box);
      } else return;
      el.focus();
      this.saveLayout();
    },
    start(e) {
      this.dragged = e.target.closest('.postbox');
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', this.dragged.dataset.widget);
      this.dragged.classList.add('dragging');
    },
    over(e) {
      if (!this.dragged) return;
      const col = e.target.closest('.dash-col[data-col]');
      if (!col) return;
      const after = [...col.querySelectorAll(':scope > .postbox:not(.dragging)')].find((b) => e.clientY < b.getBoundingClientRect().top + b.offsetHeight / 2);
      if (after) col.insertBefore(this.dragged, after); else col.appendChild(this.dragged);
    },
    drop() { this.saveLayout(); },
    end() { if (this.dragged) this.dragged.classList.remove('dragging'); this.dragged = null; },
  }));

  // Dashboard: Quick Draft saves in the background and lists the new draft.
  Alpine.data('quickDraft', (nonce, drafts) => ({
    title: '', content: '', drafts, saving: false, error: '', saved: false,
    async save() {
      this.saving = true; this.error = ''; this.saved = false;
      try {
        const d = await ajax('save-draft', { _ajax_nonce: nonce, post_title: this.title, content: this.content });
        this.drafts.unshift(d);
        this.drafts = this.drafts.slice(0, 3);
        this.title = ''; this.content = ''; this.saved = true;
      } catch (err) { this.error = err.message; }
      this.saving = false;
    },
  }));

  // Categories / Tags: add a term and show it at the top of the table.
  Alpine.data('termForm', (taxonomy, nonce) => ({
    name: '', slug: '', description: '', parent: '-1', added: [], error: '', busy: false,
    async add() {
      this.busy = true; this.error = '';
      try {
        const t = await ajax('add-term', { _ajax_nonce: nonce, taxonomy, 'tag-name': this.name, slug: this.slug, description: this.description, parent: this.parent });
        this.added.unshift(t);
        this.name = ''; this.slug = ''; this.description = '';
      } catch (err) { this.error = err.message; }
      this.busy = false;
    },
  }));

  // The block editor. Reads and writes WordPress block markup (<!-- wp:paragraph --> …).
  Alpine.data('blockEditor', () => ({
    visibility: 'public',
    blocks: [],
    codeMode: false,
    code: '',
    images: [],
    icons: {},
    types: { paragraph: 'Paragraph', heading: 'Heading', list: 'List', quote: 'Quote', image: 'Image', code: 'Code', separator: 'Separator', shortcode: 'Shortcode', html: 'Custom HTML' },
    seq: 0,
    // Blocks from plugins: name -> {title, fields, preview, icon}.
    pluginTypes: {},
    blockCfg: {},
    init() {
      this.images = JSON.parse(document.getElementById('media-data').textContent || '[]');
      this.icons = window.RP_ICONS || {};
      const bt = document.getElementById('block-types');
      this.blockCfg = bt ? JSON.parse(bt.textContent || '{}') : {};
      (this.blockCfg.types || []).forEach((t) => {
        t.fields.forEach((f) => { f.choices = (f.options || []).map((o) => (o !== null && typeof o === 'object') ? { value: String(o.value), label: String(o.label || o.value) } : { value: String(o), label: String(o) }); });
        this.pluginTypes[t.name] = t;
      });
      const raw = this.$refs.content.value;
      this.blocks = this.parse(raw).map((b) => this.withId(b));
      if (!this.blocks.length) this.blocks.push(this.withId({ type: 'paragraph', text: '' }));
      // Layouts this editor doesn't know (columns, groups, nested list items) open as code.
      const core = ['paragraph', 'heading', 'list', 'quote', 'image', 'code', 'separator', 'shortcode', 'html'];
      const names = [...raw.matchAll(/<!--\s+wp:([a-z][a-z0-9_\/-]*)\s/g)].map((m) => m[1].replace(/^core\//, ''));
      if (names.some((n) => !core.includes(n) && !this.pluginTypes[n])) {
        this.codeMode = true;
        this.code = raw;
      }
      this.blocks.forEach((b) => { if (this.isPlugin(b)) this.preview(b); });
    },
    isPlugin(b) { return !!this.pluginTypes[b.type]; },
    pluginTitle(b) { const t = this.pluginTypes[b.type]; return t ? t.title : ''; },
    pluginFields(b) { const t = this.pluginTypes[b.type]; return t ? t.fields.filter((f) => f.type !== 'json') : []; },
    hasCustomEdit(b) { return !!(window.rpBlocks && window.rpBlocks.edits[b.type]); },
    defaults(name) {
      const a = {};
      (this.pluginTypes[name] ? this.pluginTypes[name].fields : []).forEach((f) => { a[f.key] = f['default'] !== undefined && f['default'] !== null ? JSON.parse(JSON.stringify(f['default'])) : (f.type === 'checkbox' ? false : (f.type === 'json' ? null : '')); });
      return a;
    },
    // Saved attributes over the defaults; a choice that's no longer offered shows the default (as rendered).
    loadAttrs(name, attrs) {
      const a = Object.assign(this.defaults(name), attrs || {});
      this.pluginTypes[name].fields.forEach((f) => { if ((f.type === 'select' || f.type === 'radio') && !f.choices.some((c) => c.value === String(a[f.key]))) a[f.key] = this.defaults(name)[f.key]; });
      return a;
    },
    inputType(f) { return ({ number: 'number', url: 'url', email: 'email', date: 'date', time: 'time', datetime: 'datetime-local', color: 'color', file: 'number', post: 'number', user: 'number' })[f.type] || 'text'; },
    imageUrl(id) { const m = this.images.find((x) => String(x.id) === String(id)); return m ? m.url : ''; },
    // The plugin's own editing UI: rpBlocks.registerEdit('shop/card', (el, ctx) => { … }).
    mountEdit(el, b) {
      const fn = window.rpBlocks && window.rpBlocks.edits[b.type];
      if (!fn) return;
      const self = this;
      try {
        fn(el, {
          name: b.type,
          postId: this.blockCfg.postId,
          get attributes() { return JSON.parse(JSON.stringify(b.attrs)); },
          setAttributes(obj) { Object.assign(b.attrs, obj || {}); self.preview(b); },
          images: this.images,
          // The media library dialog: await ctx.chooseMedia({type: 'image'}) → {id, url, alt, …} or null.
          chooseMedia: (o) => rpMedia.open(o || { type: 'image' }).then((m) => { if (m) self.remember(m); return m; }),
        });
      } catch (e) { el.textContent = 'This block\'s editor failed: ' + e.message; }
    },
    // Rendered by the plugin exactly as on the site, shown in a frame that can't run scripts.
    preview(b) {
      const t = this.pluginTypes[b.type];
      if (!t || !t.preview) return;
      clearTimeout(b.timer);
      b.timer = setTimeout(() => {
        const body = new URLSearchParams({ action: 'rp-block-preview', _ajax_nonce: this.blockCfg.previewNonce, name: b.type, attributes: JSON.stringify(b.attrs), post_id: this.blockCfg.postId || 0, post_type: this.blockCfg.postType || 'post' });
        b.loading = true;
        fetch(this.blockCfg.ajaxUrl, { method: 'POST', credentials: 'same-origin', body })
          .then((r) => r.json())
          .then((r) => { b.previewError = r.success ? '' : ((r.data && r.data.message) || 'The preview failed.'); if (r.success) b.html = r.data.html; })
          .catch(() => { b.previewError = 'The preview failed; check your connection.'; })
          .finally(() => { b.loading = false; });
      }, 350);
    },
    srcdoc(b) {
      const css = this.blockCfg.themeCss ? '<link rel="stylesheet" href="' + this.esc(this.blockCfg.themeCss) + '">' : '';
      return '<!DOCTYPE html><html><head><meta charset="utf-8"><base target="_blank">' + css + '<style>body{margin:12px;background:#fff}</style></head><body>' + (b.html || '') + '</body></html>';
    },
    fitFrame(el) { try { el.style.height = Math.min(800, Math.max(60, el.contentDocument.documentElement.scrollHeight + 4)) + 'px'; } catch (_) {} },
    // Attributes as WordPress saves them: no "--", "<", ">" or "&" that could end the comment.
    attrJson(b) {
      const d = this.defaults(b.type), out = {};
      Object.keys(b.attrs || {}).forEach((k) => { if (JSON.stringify(b.attrs[k]) !== JSON.stringify(d[k])) out[k] = b.attrs[k]; });
      if (!Object.keys(out).length) return '';
      return ' ' + JSON.stringify(out).replace(/--/g, '\\u002d\\u002d').replace(/</g, '\\u003c').replace(/>/g, '\\u003e').replace(/&/g, '\\u0026').replace(/\\"/g, '\\u0022');
    },
    withId(b) { b.id = ++this.seq; return b; },
    esc(s) { return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;'); },
    unesc(s) { const t = document.createElement('textarea'); t.innerHTML = s; return t.value; },
    inner(html, tag) { const m = new RegExp('<' + tag + '[^>]*>([\\s\\S]*?)</' + tag + '>', 'i').exec(html); return m ? m[1] : html; },
    parse(content) {
      const out = [];
      if (content.indexOf('<!-- wp:') === -1) {
        content.split(/\n\s*\n/).forEach((p) => { if (p.trim()) out.push({ type: /^\s*</.test(p) ? 'html' : 'paragraph', text: p.trim().replace(/\n/g, '<br>') }); });
        return out;
      }
      const re = /<!--\s+wp:([a-z][a-z0-9_\/-]*)\s+(\{[\s\S]*?\}\s+)?(\/)?-->([\s\S]*?)(?:<!--\s+\/wp:\1\s+-->|(?=<!--\s+wp:)|$)/g;
      let m;
      while ((m = re.exec(content))) {
        const name = m[1].replace(/^core\//, '');
        let attrs = {};
        try { attrs = m[2] ? JSON.parse(m[2]) : {}; } catch (_) {}
        const html = (m[4] || '').trim();
        if (name === 'paragraph') out.push({ type: 'paragraph', text: this.inner(html, 'p') });
        else if (name === 'heading') out.push({ type: 'heading', level: attrs.level || 2, text: this.inner(html, 'h' + (attrs.level || 2)) });
        else if (name === 'list') {
          const items = []; const li = /<li[^>]*>([\s\S]*?)<\/li>/gi; let x;
          while ((x = li.exec(html))) items.push(x[1].replace(/<!--[\s\S]*?-->/g, '').trim());
          out.push({ type: 'list', ordered: !!attrs.ordered, text: items.join('\n') });
        } else if (name === 'quote') out.push({ type: 'quote', text: this.inner(this.inner(html, 'blockquote'), 'p') });
        else if (name === 'image') {
          const src = /src="([^"]*)"/.exec(html), alt = /alt="([^"]*)"/.exec(html), cap = /<figcaption[^>]*>([\s\S]*?)<\/figcaption>/.exec(html);
          out.push({ type: 'image', mediaId: attrs.id || 0, src: src ? this.unesc(src[1]) : '', alt: alt ? this.unesc(alt[1]) : '', caption: cap ? cap[1] : '' });
        } else if (name === 'code') out.push({ type: 'code', text: this.unesc(this.inner(this.inner(html, 'pre'), 'code')) });
        else if (name === 'separator') out.push({ type: 'separator', text: '' });
        else if (name === 'shortcode') out.push({ type: 'shortcode', text: html });
        else if (name === 'html') out.push({ type: 'html', text: html });
        else if (this.pluginTypes[name]) out.push({ type: name, attrs: this.loadAttrs(name, attrs), inner: m[3] ? '' : html, html: '', loading: false, previewError: '' });
        else out.push({ type: 'html', text: m[0] });
      }
      return out;
    },
    serialize() {
      return this.blocks.map((b) => {
        switch (b.type) {
          case 'paragraph': return '<!-- wp:paragraph -->\n<p>' + (b.text || '') + '</p>\n<!-- /wp:paragraph -->';
          case 'heading': { const lv = b.level || 2; return '<!-- wp:heading' + (lv !== 2 ? ' {"level":' + lv + '}' : '') + ' -->\n<h' + lv + ' class="wp-block-heading">' + (b.text || '') + '</h' + lv + '>\n<!-- /wp:heading -->'; }
          case 'list': { const tag = b.ordered ? 'ol' : 'ul'; const items = (b.text || '').split('\n').filter((l) => l.trim()).map((l) => '<li>' + l + '</li>').join(''); return '<!-- wp:list' + (b.ordered ? ' {"ordered":true}' : '') + ' -->\n<' + tag + ' class="wp-block-list">' + items + '</' + tag + '>\n<!-- /wp:list -->'; }
          case 'quote': return '<!-- wp:quote -->\n<blockquote class="wp-block-quote"><p>' + (b.text || '') + '</p></blockquote>\n<!-- /wp:quote -->';
          case 'image': { const cap = b.caption ? '<figcaption class="wp-element-caption">' + b.caption + '</figcaption>' : ''; return '<!-- wp:image' + (b.mediaId ? ' {"id":' + b.mediaId + '}' : '') + ' -->\n<figure class="wp-block-image"><img src="' + this.esc(b.src || '') + '" alt="' + this.esc(b.alt || '') + '"' + (b.mediaId ? ' class="wp-image-' + b.mediaId + '"' : '') + '/>' + cap + '</figure>\n<!-- /wp:image -->'; }
          case 'code': return '<!-- wp:code -->\n<pre class="wp-block-code"><code>' + this.esc(b.text || '') + '</code></pre>\n<!-- /wp:code -->';
          case 'separator': return '<!-- wp:separator -->\n<hr class="wp-block-separator has-alpha-channel-opacity"/>\n<!-- /wp:separator -->';
          case 'shortcode': return '<!-- wp:shortcode -->\n' + (b.text || '') + '\n<!-- /wp:shortcode -->';
          default:
            if (this.isPlugin(b)) return b.inner ? '<!-- wp:' + b.type + this.attrJson(b) + ' -->\n' + b.inner + '\n<!-- /wp:' + b.type + ' -->' : '<!-- wp:' + b.type + this.attrJson(b) + ' /-->';
            return /^\s*<!--\s+wp:/.test(b.text || '') ? b.text : '<!-- wp:html -->\n' + (b.text || '') + '\n<!-- /wp:html -->';
        }
      }).join('\n\n');
    },
    add(type, at) {
      const b = this.withId(this.pluginTypes[type] ? { type, attrs: this.defaults(type), inner: '', html: '', loading: false, previewError: '' } : (type === 'heading' ? { type, level: 2, text: '' } : { type, text: '' }));
      const i = at === undefined ? this.blocks.length : at;
      this.blocks.splice(i, 0, b);
      if (this.isPlugin(b)) this.$nextTick(() => this.preview(this.blocks[i]));
      this.focus(b.id);
    },
    move(i, d) { const j = i + d; if (j < 0 || j >= this.blocks.length) return; this.blocks.splice(j, 0, this.blocks.splice(i, 1)[0]); },
    remove(i) { this.blocks.splice(i, 1); if (!this.blocks.length) this.add('paragraph'); },
    focus(id) { this.$nextTick(() => { const el = this.$root.querySelector('[data-block="' + id + '"] [contenteditable], [data-block="' + id + '"] textarea, [data-block="' + id + '"] input'); if (el) el.focus(); }); },
    // contenteditable keeps its own DOM; the model only follows it, so typing never jumps.
    keydown(e, b, i) {
      if (e.key === 'Enter' && !e.shiftKey && (b.type === 'paragraph' || b.type === 'heading')) { e.preventDefault(); this.add('paragraph', i + 1); }
      if (e.key === 'Backspace' && b.type === 'paragraph' && !e.target.textContent && this.blocks.length > 1) { e.preventDefault(); this.blocks.splice(i, 1); const prev = this.blocks[Math.max(0, i - 1)]; if (prev) this.focus(prev.id); }
    },
    pickImage(b, id) { const m = this.images.find((x) => String(x.id) === String(id)); if (m) { b.mediaId = m.id; b.src = m.url; b.alt = b.alt || m.alt; } },
    // The media library dialog (choose or upload); what is picked joins the editor's list.
    remember(m) { if (!this.images.some((x) => x.id === m.id)) this.images.unshift({ id: m.id, title: m.title, url: m.url, alt: m.alt }); },
    async chooseImage(b) {
      const m = await rpMedia.open({ type: 'image', title: 'Choose an image', button: 'Use this image' }).catch(() => null);
      if (m) { this.remember(m); b.mediaId = m.id; b.src = m.url; b.alt = b.alt || m.alt; }
    },
    async chooseAttrImage(b, key) {
      const m = await rpMedia.open({ type: 'image', title: 'Choose an image', button: 'Use this image' }).catch(() => null);
      if (m) { this.remember(m); b.attrs[key] = m.id; this.preview(b); }
    },
    toggleCode() {
      if (!this.codeMode) { this.code = this.serialize(); this.codeMode = true; }
      else { this.blocks = this.parse(this.code).map((b) => this.withId(b)); this.codeMode = false; }
    },
    beforeSubmit() { this.$refs.content.value = this.codeMode ? this.code : this.serialize(); },
  }));
  // An image setting (site icon, logo): upload a new one or choose from the media library; the form
  // sends the attachment's ID.
  // ---------------------------------------------------------------- media library dialog
  // One dialog for the whole admin, like WordPress's: upload (drag and drop, progress) or pick
  // from the library (search, type filter, more on demand), see and edit the details, select.
  //   const m = await rpMedia.open({type: 'image', title: 'Choose an image', button: 'Use this image'});
  //   // m: null when closed, or {id, url, thumb, title, alt, mime, filename, width, height, isImage}
  const toItem = (m) => {
    const sizes = (m.media_details && m.media_details.sizes) || {};
    const mime = m.mime_type || m.mime || '';
    const url = m.source_url || m.url || '';
    const file = url.split('/').pop() || '';
    return {
      id: m.id, url, mime, isImage: mime.startsWith('image/'),
      thumb: mime.startsWith('image/') ? ((sizes.medium && sizes.medium.source_url) || (sizes.thumbnail && sizes.thumbnail.source_url) || url) : '',
      title: (m.title && (m.title.raw !== undefined ? m.title.raw : m.title.rendered)) || m.title || file,
      alt: m.alt_text || m.alt || '', filename: file, ext: (file.split('.').pop() || '').toUpperCase(),
      width: (m.media_details && m.media_details.width) || 0, height: (m.media_details && m.media_details.height) || 0,
      date: m.date || '', edit: cfg.editBase ? cfg.editBase + m.id + '&action=edit' : '',
    };
  };
  window.rpMedia = {
    open(opts = {}) {
      if (!cfg.mediaNonce) return Promise.reject(new Error('You are not allowed to upload or choose media.'));
      return new Promise((resolve) => window.dispatchEvent(new CustomEvent('rp-media-open', { detail: { opts, resolve } })));
    },
  };
  Alpine.data('mediaModal', () => ({
    open: false, tab: 'library', opts: {}, resolve: null, back: null,
    items: [], page: 1, more: false, loading: false, q: '', filter: '', sel: null, error: '', drag: false, uploads: [], saving: '',
    get fixedType() { return this.opts.type === 'image' ? 'image' : ''; },
    get accept() { return this.opts.type === 'image' ? 'image/*' : ''; },
    allowed(m) { return !!m && (this.opts.type !== 'image' || m.isImage); },
    start({ opts, resolve }) {
      if (this.resolve) this.resolve(null);
      this.opts = opts || {}; this.resolve = resolve; this.back = document.activeElement;
      this.sel = null; this.error = ''; this.uploads = []; this.q = ''; this.filter = this.fixedType;
      this.open = true; this.tab = 'library'; document.body.classList.add('rp-mm-lock');
      this.reload();
      this.$nextTick(() => { const f = this.$root.querySelector('.rp-mm-search'); if (f) f.focus(); });
    },
    finish(value) {
      const r = this.resolve; this.resolve = null; this.open = false;
      document.body.classList.remove('rp-mm-lock');
      if (r) r(value);
      if (this.back && this.back.focus) this.back.focus();
    },
    close() { this.finish(null); },
    done() { if (this.allowed(this.sel)) this.finish(this.sel); },
    async fetchPage(p) {
      const params = new URLSearchParams({ per_page: '40', page: String(p), context: 'edit', _fields: 'id,title,source_url,media_details,mime_type,alt_text,date' });
      if (this.q.trim()) params.set('search', this.q.trim());
      if (this.filter) params.set('media_type', this.filter);
      const r = await fetch(cfg.restRoot + 'wp/v2/media?' + params, { headers: { 'X-WP-Nonce': cfg.restNonce }, credentials: 'same-origin' });
      if (!r.ok) throw new Error('The media library didn\'t load.');
      const list = await r.json();
      this.more = p < Number(r.headers.get('X-WP-TotalPages') || 1);
      return (Array.isArray(list) ? list : []).map(toItem);
    },
    async reload() {
      this.loading = true; this.error = ''; this.page = 1;
      try { this.items = await this.fetchPage(1); } catch (e) { this.items = []; this.error = e.message; }
      this.loading = false;
    },
    async loadMore() {
      this.loading = true;
      try { this.page++; this.items = this.items.concat(await this.fetchPage(this.page)); } catch (e) { this.error = e.message; }
      this.loading = false;
    },
    select(m) { this.sel = m; },
    // Arrow keys move through the grid; Enter selects (and Enter again uses it).
    gridKey(e, i) {
      const cols = Math.max(1, Math.round(this.$root.querySelector('.rp-mm-grid').clientWidth / 130));
      const to = { ArrowRight: i + 1, ArrowLeft: i - 1, ArrowDown: i + cols, ArrowUp: i - cols }[e.key];
      if (to === undefined || to < 0 || to >= this.items.length) return;
      e.preventDefault();
      const btns = this.$root.querySelectorAll('.rp-mm-grid button');
      if (btns[to]) { btns[to].focus(); this.sel = this.items[to]; }
    },
    files(e) { this.send([...e.target.files]); e.target.value = ''; },
    dropped(e) { this.drag = false; this.send([...(e.dataTransfer && e.dataTransfer.files) || []]); },
    async send(list) {
      for (const f of list) {
        if (this.opts.type === 'image' && !f.type.startsWith('image/')) { this.uploads.push({ name: f.name, pct: 0, error: 'Not an image.' }); continue; }
        const u = Alpine.reactive({ name: f.name, pct: 0, error: '', done: false });
        this.uploads.push(u);
        try {
          const d = await upload('upload-attachment', { _wpnonce: cfg.mediaNonce, 'async-upload': f }, (p) => { u.pct = p; });
          u.done = true; u.pct = 100;
          const m = toItem({ id: d.id, source_url: d.url, mime_type: d.mime, title: { rendered: d.title }, alt_text: '' });
          this.items.unshift(m); this.sel = m; this.tab = 'library';
        } catch (err) { u.error = err.message; }
      }
    },
    async saveDetails(field) {
      if (!this.sel) return;
      const m = this.sel; this.saving = 'Saving…';
      try {
        const r = await fetch(cfg.restRoot + 'wp/v2/media/' + m.id, { method: 'POST', headers: { 'X-WP-Nonce': cfg.restNonce, 'Content-Type': 'application/json' }, credentials: 'same-origin', body: JSON.stringify(field === 'alt' ? { alt_text: m.alt } : { title: m.title }) });
        this.saving = r.ok ? 'Saved.' : 'Couldn\'t save.';
      } catch (_) { this.saving = 'Couldn\'t save.'; }
      setTimeout(() => { this.saving = ''; }, 1500);
    },
    // Keep Tab inside the dialog while it is open.
    trap(e) {
      const f = [...this.$root.querySelectorAll('.rp-mm-dialog button:not([disabled]), .rp-mm-dialog input, .rp-mm-dialog select, .rp-mm-dialog textarea, .rp-mm-dialog a[href]')].filter((x) => x.offsetParent !== null);
      if (!f.length) return;
      const first = f[0], last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    },
  }));

  // A form field holding a media item's id: preview, Choose/Replace, Remove.
  Alpine.data('mediaField', (id, item, type) => ({
    id, item: item || null, type: type || 'image', error: '',
    async choose() {
      try {
        const m = await rpMedia.open({ type: this.type, title: this.type === 'image' ? 'Choose an image' : 'Choose a file', button: this.type === 'image' ? 'Use this image' : 'Use this file' });
        if (m) { this.id = m.id; this.item = m; this.changed(); }
      } catch (e) { this.error = e.message; }
    },
    clear() { this.id = 0; this.item = null; this.changed(); },
    // Forms that react to edits (live previews, unsaved-changes notes) hear about it.
    changed() {
      const input = this.$root.querySelector('input[type=hidden]');
      input.value = this.id ? String(this.id) : '';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
    },
  }));

  // WordPress's wp.media() for ported plugins: frame.on('select', …), frame.open(),
  // frame.state().get('selection').first().toJSON().
  window.wp = window.wp || {};
  if (!window.wp.media) {
    window.wp.media = (o = {}) => {
      const on = {}; let chosen = null;
      const lib = (o.library && o.library.type) || '';
      const json = (m) => m && ({ id: m.id, url: m.url, alt: m.alt, title: m.title, filename: m.filename, mime: m.mime, type: (m.mime || '').split('/')[0], subtype: (m.mime || '').split('/')[1] || '', width: m.width, height: m.height, sizes: { full: { url: m.url, width: m.width, height: m.height } } });
      const selection = { first: () => ({ toJSON: () => json(chosen) }), toJSON: () => (chosen ? [json(chosen)] : []), map: (fn) => (chosen ? [fn({ toJSON: () => json(chosen) })] : []) };
      const frame = {
        on(ev, cb) { (on[ev] = on[ev] || []).push(cb); return frame; },
        off(ev) { delete on[ev]; return frame; },
        open() {
          rpMedia.open({ type: String(lib).startsWith('image') ? 'image' : '', title: o.title, button: o.button && o.button.text }).then((m) => {
            chosen = m;
            (on[m ? 'select' : 'close'] || []).forEach((cb) => cb());
            if (m) (on.close || []).forEach((cb) => cb());
          });
          (on.open || []).forEach((cb) => cb());
          return frame;
        },
        close() { return frame; },
        state: () => ({ get: () => selection }),
      };
      return frame;
    };
  }

  // Appearance › Menus: build a menu from pages, posts, categories, tags and custom links.
  let menuSeq = 0;
  Alpine.data('menuEditor', (items, sources) => ({
    items: items.map((i) => ({ ...i, key: ++menuSeq, open: false, fresh: false })),
    // Every source item gets a key ("group:index") for picking and search.
    sources: sources.map((b, g) => ({ ...b, items: b.items.map((it, n) => ({ ...it, k: g + ':' + n })) })),
    tab: 0,
    q: '',
    picked: [],
    customUrl: '',
    customText: '',
    nextId: -1,
    dirty: false,
    drag: null,
    dropAt: null,
    dropDepth: 0,
    icons: window.RP_ICONS || {},
    init() {
      window.addEventListener('beforeunload', (e) => { if (this.dirty) { e.preventDefault(); e.returnValue = ''; } });
    },
    // Searching looks through every source; otherwise the open tab.
    found() {
      const q = this.q.trim().toLowerCase();
      if (q) return this.sources.flatMap((b) => b.items).filter((s) => (s.title || '').toLowerCase().includes(q)).slice(0, 100);
      return typeof this.tab === 'number' ? this.sources[this.tab].items : [];
    },
    byKey(k) { const [g, n] = k.split(':').map(Number); return this.sources[g].items[n]; },
    blank(src) { return { id: this.nextId--, kind: src.kind, object: src.object, object_id: src.object_id || 0, url: src.url || '', link: src.link || src.url || '', title: src.title, type_label: src.type_label, target: '', classes: '', depth: 0, key: ++menuSeq, open: false, fresh: true }; },
    add(list) {
      const added = list.map((s) => this.blank(s));
      this.items.push(...added);
      this.dirty = true;
      setTimeout(() => added.forEach((a) => { a.fresh = false; }), 1200);
      this.$nextTick(() => { const el = this.$refs.list && this.$refs.list.lastElementChild; if (el) el.scrollIntoView({ block: 'nearest', behavior: 'smooth' }); });
    },
    addPicked() { this.add(this.picked.map((k) => this.byKey(k))); this.picked = []; },
    addCustom() {
      if (!this.customUrl || !this.customText) return;
      this.add([{ kind: 'custom', object: 'custom', url: this.customUrl, title: this.customText, type_label: 'Link' }]);
      this.customUrl = ''; this.customText = '';
    },
    // This site's own addresses as paths; other sites with their domain.
    shortUrl(it) { const u = (it.kind === 'custom' ? it.url : it.link) || ''; return u.startsWith(location.origin) ? (u.slice(location.origin.length) || '/') : u.replace(/^https?:\/\//, ''); },
    hasKids(it) { const i = this.items.indexOf(it); return i >= 0 && i + 1 < this.items.length && this.items[i + 1].depth > it.depth; },
    parentTitle(i) { for (let j = i - 1; j >= 0; j--) if (this.items[j].depth < this.items[i].depth) return this.items[j].title || '(no label)'; return ''; },
    // An item and everything nested under it.
    blockEnd(i) { let e = i + 1; while (e < this.items.length && this.items[e].depth > this.items[i].depth) e++; return e; },
    moveBlock(from, to, depth) {
      const end = this.blockEnd(from);
      if (to > from && to <= end) return; // into itself
      const block = this.items.splice(from, end - from);
      if (to > from) to -= block.length;
      const delta = depth - block[0].depth;
      block.forEach((b) => { b.depth = Math.max(0, b.depth + delta); });
      this.items.splice(to, 0, ...block);
      this.normalize();
      this.dirty = true;
    },
    move(i, d) {
      if (d < 0) {
        if (i === 0) return;
        let j = i - 1; while (j > 0 && this.items[j].depth > this.items[i].depth) j--;
        this.moveBlock(i, j, this.items[i].depth);
      } else {
        const end = this.blockEnd(i); if (end >= this.items.length) return;
        this.moveBlock(i, this.blockEnd(end), this.items[i].depth);
      }
    },
    indent(i) { if (i > 0 && this.items[i].depth <= this.items[i - 1].depth) { const e = this.blockEnd(i); for (let j = i; j < e; j++) this.items[j].depth++; this.dirty = true; } },
    // Out one level, placed after its former parent's group so its siblings stay where they are.
    outdent(i) {
      const d = this.items[i].depth; if (!d) return;
      let p = i - 1; while (p > 0 && this.items[p].depth >= d) p--;
      this.moveBlock(i, this.blockEnd(p), d - 1);
    },
    remove(i) {
      const d = this.items[i].depth;
      for (let j = i + 1; j < this.items.length && this.items[j].depth > d; j++) this.items[j].depth--;
      this.items.splice(i, 1);
      this.dirty = true;
    },
    normalize() { this.items.forEach((it, i) => { const max = i === 0 ? 0 : this.items[i - 1].depth + 1; if (it.depth > max) it.depth = max; }); },
    // Drag and drop: where the pointer is decides the position (above or below an item) and
    // how far right it is the depth (one level per 28 px, at most one deeper than the item above).
    start(e, i) { this.drag = i; e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', String(i)); },
    end() { this.drag = null; this.dropAt = null; },
    over(e) {
      if (this.drag === null) return;
      const lis = [...this.$refs.list.children].filter((el) => el.matches('li.rpm-item'));
      let at = lis.length;
      for (let k = 0; k < lis.length; k++) { const r = lis[k].getBoundingClientRect(); if (e.clientY < r.top + r.height / 2) { at = k; break; } }
      const left = this.$refs.list.getBoundingClientRect().left;
      let prev = at - 1;
      while (prev >= this.drag && prev < this.blockEnd(this.drag)) prev--;
      const max = prev < 0 ? 0 : this.items[prev].depth + 1;
      this.dropDepth = Math.max(0, Math.min(max, Math.round((e.clientX - left - 40) / 28)));
      this.dropAt = at;
    },
    leave(e) { if (!this.$refs.list.contains(e.relatedTarget)) this.dropAt = null; },
    drop() { if (this.drag !== null && this.dropAt !== null) this.moveBlock(this.drag, this.dropAt, this.dropDepth); this.end(); },
    // Depths become parent links, the way WordPress stores menu trees.
    payload() {
      this.normalize();
      const stack = [];
      return JSON.stringify(this.items.map((it) => {
        stack[it.depth] = it.id;
        return { id: it.id, kind: it.kind, object: it.object, object_id: it.object_id, url: it.url, title: it.title, parent: it.depth > 0 ? stack[it.depth - 1] : 0, target: it.target, classes: it.classes };
      }));
    },
  }));

  // Appearance › Widgets: block widgets with friendly fields for text and titles.
  let widgetSeq = 0;
  const widgetLabel = (c) => {
    const names = { search: 'Search', 'latest-posts': 'Recent Posts', 'latest-comments': 'Recent Comments', archives: 'Archives', categories: 'Categories', 'tag-cloud': 'Tag Cloud', html: 'Custom HTML', paragraph: 'Text', navigation: 'Navigation Menu' };
    const blocks = [...c.matchAll(/<!--\s+wp:([a-z-]+)/g)].map((m) => m[1]).filter((n) => n !== 'heading');
    return names[blocks[0]] || (blocks[0] ? blocks[0].replace(/-/g, ' ') : 'Block');
  };
  const TITLE_RE = /^<!-- wp:heading \{"level":2,"className":"widget-title"\} -->\n<h2 class="wp-block-heading widget-title">([\s\S]*?)<\/h2>\n<!-- \/wp:heading -->\n([\s\S]*)$/;
  const TEXT_RE = /^<!-- wp:paragraph -->\n<p>([\s\S]*?)<\/p>\n<!-- \/wp:paragraph -->$/;
  const toWidget = (content) => {
    const w = { key: ++widgetSeq, content, label: widgetLabel(content), mode: 'raw', title: '', rest: '', text: '' };
    let m;
    if ((m = TITLE_RE.exec(content))) { w.mode = 'titled'; w.title = m[1]; w.rest = m[2]; }
    else if ((m = TEXT_RE.exec(content))) { w.mode = 'text'; w.text = m[1]; }
    return w;
  };
  Alpine.data('widgetEditor', (contents, presets) => ({
    widgets: contents.map(toWidget),
    presets,
    icons: window.RP_ICONS || {},
    add(p) { this.widgets.push(toWidget(p.content)); },
    move(i, d) { const j = i + d; if (j < 0 || j >= this.widgets.length) return; this.widgets.splice(j, 0, this.widgets.splice(i, 1)[0]); },
    serialize(w) {
      if (w.mode === 'titled') return '<!-- wp:heading {"level":2,"className":"widget-title"} -->\n<h2 class="wp-block-heading widget-title">' + w.title + '</h2>\n<!-- /wp:heading -->\n' + w.rest;
      if (w.mode === 'text') return '<!-- wp:paragraph -->\n<p>' + w.text + '</p>\n<!-- /wp:paragraph -->';
      return w.content;
    },
    payload() { return JSON.stringify(this.widgets.map((w) => this.serialize(w))); },
  }));
});

// Admin menu: flyouts sit next to the hovered group (fixed, so the scrolling menu can't clip them),
// kept inside the window; on touch screens the first tap on a group opens it, the second follows.
(function () {
  var menu = document.getElementById('adminmenu');
  if (!menu) return;
  function place(li) {
    var sub = li.querySelector(':scope>.sub');
    if (!sub) return;
    var top = li.getBoundingClientRect().top;
    li.style.setProperty('--fly-top', top + 'px');
    requestAnimationFrame(function () {
      var h = sub.offsetHeight, max = window.innerHeight - 8;
      if (h && top + h > max) li.style.setProperty('--fly-top', Math.max(40, max - h) + 'px');
    });
  }
  menu.querySelectorAll(':scope>li.has-sub').forEach(function (li) {
    li.addEventListener('mouseenter', function () { place(li); });
    li.addEventListener('focusin', function () { place(li); });
    var a = li.querySelector(':scope>a');
    a.addEventListener('click', function (e) {
      var touch = window.matchMedia('(hover: none), (max-width: 782px)').matches;
      if (!touch || li.classList.contains('current') || li.classList.contains('open')) return;
      e.preventDefault();
      menu.querySelectorAll(':scope>li.open').forEach(function (o) { o.classList.remove('open'); });
      li.classList.add('open');
    });
  });
})();

// Live admin: notifications (bell), badge counts and chat refreshes, pushed over the site's own
// realtime WebSocket (Pusher protocol); polls instead when no socket can be held open.
(function () {
  var cfg = window.rpAdmin || {};
  var bell = document.getElementById('rp-bell');
  if (!bell || !cfg.restRoot) return;
  var panel = document.getElementById('rp-bell-panel'), list = document.getElementById('rp-bell-list'), count = document.getElementById('rp-bell-n');
  var api = function (path, opts) {
    opts = opts || {};
    return fetch(cfg.restRoot + path, { method: opts.method || 'GET', credentials: 'same-origin', headers: Object.assign({ 'X-RP-Nonce': cfg.restNonce }, opts.body ? { 'Content-Type': 'application/json' } : {}), body: opts.body ? JSON.stringify(opts.body) : undefined })
      .then(function (r) { return r.json().catch(function () { return {}; }).then(function (d) { if (!r.ok) throw new Error(d.message || r.status); return d; }); });
  };
  var esc = function (t) { return String(t == null ? '' : t).replace(/[&<>"']/g, function (c) { return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]; }); };
  var ago = function (ts) { var s = Math.max(0, Date.now() / 1000 - ts); return s < 60 ? 'just now' : s < 3600 ? Math.round(s / 60) + ' min ago' : s < 86400 ? Math.round(s / 3600) + ' h ago' : Math.round(s / 86400) + ' d ago'; };
  var items = [];
  var unreadN = 0;
  function setCount(n) { unreadN = n || 0; count.hidden = !n; count.textContent = n > 99 ? '99+' : String(n); bell.title = n ? n + ' unread notification' + (n > 1 ? 's' : '') : 'Notifications'; }
  function draw() {
    list.innerHTML = items.length ? items.map(function (n) {
      return '<li class="k-' + esc(n.kind) + (n.read ? '' : ' unread') + '"><a href="' + esc(n.url || '#') + '" data-id="' + esc(n.id) + '"><span class="dot"></span><span style="margin:0;min-width:0"><b>' + esc(n.title) + '</b>' + (n.body ? '<span>' + esc(n.body) + '</span>' : '') + '<small>' + ago(n.created) + '</small></span></a></li>';
    }).join('') : '<li class="empty">Nothing new. Approvals, agent replies and other updates show up here.</li>';
  }
  function load() { return api('rp/v1/notifications').then(function (d) { items = d.notifications || []; setCount(d.unread || 0); draw(); badges({ pending_changes: d.pending_changes }); }).catch(function () {}); }
  function openPanel(o) { panel.hidden = !o; bell.setAttribute('aria-expanded', String(o)); if (o) load(); }
  bell.addEventListener('click', function (e) { e.stopPropagation(); openPanel(panel.hidden); });
  document.addEventListener('click', function (e) { if (!panel.hidden && !panel.contains(e.target) && e.target !== bell) openPanel(false); });
  document.addEventListener('keydown', function (e) { if (e.key === 'Escape' && !panel.hidden) { openPanel(false); bell.focus(); } });
  list.addEventListener('click', function (e) { var a = e.target.closest('a[data-id]'); if (a) api('rp/v1/notifications/read', { method: 'POST', body: { id: a.dataset.id } }).catch(function () {}); });
  document.getElementById('rp-bell-readall').onclick = function () { api('rp/v1/notifications/read', { method: 'POST', body: {} }).then(load); };
  document.getElementById('rp-bell-clear').onclick = function () { api('rp/v1/notifications', { method: 'DELETE' }).then(load); };
  // Badges: the AI menu count and the chat's Changes button.
  function badges(d) {
    if (d.pending_changes == null) return;
    if (window.rpSetPending) window.rpSetPending(d.pending_changes);
    var ai = document.querySelector('#adminmenu>li>a[href$="/ai"]');
    if (ai && d.unread_chats != null) {
      var b = ai.querySelector('.awaiting'), n = d.pending_changes + d.unread_chats;
      if (!b && n) { b = document.createElement('span'); b.className = 'awaiting'; ai.lastElementChild.appendChild(b); }
      if (b) { b.textContent = n; b.hidden = !n; }
    }
  }
  function toast(n) {
    var box = document.getElementById('rp-toasts'); if (!box) return;
    var t = document.createElement('div'); t.className = 'rp-toast';
    t.innerHTML = '<b>' + esc(n.title) + '</b>' + (n.body ? esc(n.body.slice(0, 140)) : '') + (n.url ? ' <a href="' + esc(n.url) + '">Open</a>' : '');
    box.appendChild(t); setTimeout(function () { t.remove(); }, 7000);
    bell.classList.add('ring'); setTimeout(function () { bell.classList.remove('ring'); }, 2000);
    try { if (document.hidden && localStorage.getItem('rp-notify') === '1' && window.Notification && Notification.permission === 'granted') { var bn = new Notification(n.title, { body: (n.body || '').slice(0, 180), tag: 'rp-' + n.id }); bn.onclick = function () { window.focus(); if (n.url) location.href = n.url; }; } } catch (_) {}
  }
  function onEvent(ev, data) {
    if (ev === 'notification') { items.unshift(data.notification); items = items.slice(0, 50); setCount(data.unread || 0); if (!panel.hidden) draw(); var onChat = /[?&]chat=/.test(location.search) && data.notification.url && data.notification.url.indexOf(location.search) >= 0; if (!onChat) toast(data.notification); }
    else if (ev === 'notifications_read') setCount(data.unread || 0);
    else if (ev === 'badges') badges(data);
    else if (ev === 'chat' && window.rpChatPoke) window.rpChatPoke(data.id);
  }
  // ---- WebSocket (Pusher protocol 7), with reconnect and a polling fallback.
  var ws = null, live = false, retry = 1000, pollTimer = null;
  var polled = false; // the first fetch only fills the bell; later ones toast what's new
  function poll() { clearTimeout(pollTimer); var before = unreadN; api('rp/v1/notifications').then(function (d) { setCount(d.unread || 0); badges({ pending_changes: d.pending_changes }); if (polled && (d.unread || 0) > before && d.notifications && d.notifications[0] && !d.notifications[0].read) toast(d.notifications[0]); items = d.notifications || items; polled = true; draw(); }).catch(function () {}); pollTimer = setTimeout(poll, live ? 60000 : 20000); }
  function connect() {
    if (!cfg.ws || !window.WebSocket || !cfg.uid) return;
    try { ws = new WebSocket(cfg.ws.replace(/^http/, 'ws') + '?protocol=7&client=rp-admin&version=1'); } catch (_) { return; }
    var channel = 'private-rp-user-' + cfg.uid, pinger = null;
    ws.onmessage = function (m) {
      var f; try { f = JSON.parse(m.data); } catch (_) { return; }
      var d = f.data; try { d = typeof d === 'string' ? JSON.parse(d) : d; } catch (_) {}
      if (f.event === 'pusher:connection_established') {
        retry = 1000;
        pinger = setInterval(function () { try { ws.send(JSON.stringify({ event: 'pusher:ping', data: {} })); } catch (_) {} }, 50000);
        fetch(cfg.restRoot + 'rp/v1/realtime/auth', { method: 'POST', credentials: 'same-origin', headers: { 'X-RP-Nonce': cfg.restNonce, 'Content-Type': 'application/json' }, body: JSON.stringify({ app: 'rp-admin', socket_id: d.socket_id, channel_name: channel }) })
          .then(function (r) { return r.json(); }).then(function (a) { if (a.auth) ws.send(JSON.stringify({ event: 'pusher:subscribe', data: { channel: channel, auth: a.auth } })); });
      } else if (f.event === 'pusher_internal:subscription_succeeded') { live = true; clearTimeout(pollTimer); pollTimer = setTimeout(poll, 60000); }
      else if (f.channel === channel) onEvent(f.event, d || {});
    };
    ws.onclose = function () { live = false; clearInterval(pinger); poll(); setTimeout(connect, retry); retry = Math.min(retry * 2, 60000); };
  }
  poll(); connect();
})();

// Toolbar logo menu (a <details>): closes on Escape (focus back on the logo) and on a click elsewhere.
document.addEventListener('keydown', function (e) { var d = document.querySelector('#wpadminbar .ab-about[open]'); if (e.key === 'Escape' && d) { d.open = false; d.querySelector('summary').focus(); } });
document.addEventListener('click', function (e) { var d = document.querySelector('#wpadminbar .ab-about[open]'); if (d && !d.contains(e.target)) d.open = false; });
