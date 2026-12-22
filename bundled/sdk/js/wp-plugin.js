// RustPress plugin SDK for JavaScript (Node 18+). No dependencies.
//
//   const rp = require(process.env.WP_RS_SDK + '/js/wp-plugin.js')();   // in the sandbox: require('rustpress')()
//   rp.addFilter('the_title', (title) => title.toUpperCase());
//   rp.addShortcode('now', () => new Date().toISOString());
//   rp.registerRestRoute('demo/v1', '/hello/{name}', { methods: 'GET', callback: (req) => ({ hi: req.params.name }) });
//   rp.run();   // stdio or HTTP, whichever the core asked for
//
// The same file also runs in the built-in sandbox (runtime "js": QuickJS inside WebAssembly, no
// Node needed). There, host calls are synchronous and there is no require() beyond this SDK,
// no process, no network and no files. As under Node, the plugin's code runs once and its
// top-level variables live on between calls (a loaded copy serves up to 100 calls, then a
// fresh one starts): use them for caches, never for one visitor's data (use the request's
// context, cookies or the database for that).
'use strict';

// Secure randomness. Node has Web Crypto; in the sandbox, crypto.getRandomValues and
// crypto.randomUUID are filled from the server's operating system (never Math.random).
if (typeof __rp_host === 'function' && !(globalThis.crypto && typeof globalThis.crypto.getRandomValues === 'function')) {
  const bytes = (n) => {
    const hex = JSON.parse(__rp_host(JSON.stringify({ op: 'random_bytes', n })));
    if (typeof hex !== 'string' || hex.length !== n * 2) throw new Error('No secure random source available.');
    const out = new Uint8Array(n);
    for (let i = 0; i < n; i++) out[i] = parseInt(hex.substr(i * 2, 2), 16);
    return out;
  };
  globalThis.crypto = {
    getRandomValues(a) {
      if (!ArrayBuffer.isView(a) || a instanceof Float32Array || a instanceof Float64Array || a instanceof DataView) throw new TypeError('getRandomValues needs an integer typed array.');
      if (a.byteLength > 65536) throw new RangeError('getRandomValues: at most 65536 bytes at a time.');
      new Uint8Array(a.buffer, a.byteOffset, a.byteLength).set(bytes(a.byteLength));
      return a;
    },
    randomUUID() {
      const b = bytes(16);
      b[6] = (b[6] & 0x0f) | 0x40;
      b[8] = (b[8] & 0x3f) | 0x80;
      const h = Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
      return h.slice(0, 8) + '-' + h.slice(8, 12) + '-' + h.slice(12, 16) + '-' + h.slice(16, 20) + '-' + h.slice(20);
    },
  };
}
const webcrypto = () => globalThis.crypto || require('crypto').webcrypto;
const randomU8 = (n) => webcrypto().getRandomValues(new Uint8Array(n));

module.exports = function createPlugin() {
  const state = { filters: [], shortcodes: {}, routes: [], postTypes: [], postStatuses: [], pageTemplates: [], taxonomies: [], adminPages: {}, pages: {}, aiTools: {}, metaBoxes: {}, meta: [], assets: [], blocks: {}, blockTypes: {}, activate: [], deactivate: [] };
  // What belongs to the request being answered (its context, meta cache, enqueued assets). Under
  // Node each request gets its own (AsyncLocalStorage): a service answering several requests at
  // once, or several sites (a remote app), never mixes their users, tokens or data.
  const shared = { ctx: {}, metaCache: new Map(), assets: null };
  const als = (() => { try { return typeof __rp_host === 'function' ? null : new (require('async_hooks').AsyncLocalStorage)(); } catch (e) { return null; } })();
  const R = () => (als && als.getStore()) || shared;
  let remoteStore = null;
  let concurrent = false; // set when serving overlapping requests (http, pipe, remote)
  // Installs of a remote plugin in a JSON file (only the service's account may read it).
  function fileInstalls(path) {
    const fs = require('fs');
    let all = null;
    const load = () => all || (all = fs.existsSync(path) ? JSON.parse(fs.readFileSync(path, 'utf8') || '{}') : {});
    const save = () => { const tmp = path + '.tmp'; fs.writeFileSync(tmp, JSON.stringify(all), { mode: 0o600 }); fs.renameSync(tmp, path); };
    return { get: async (id) => load()[id] || null, set: async (id, v) => { load()[id] = v; save(); }, delete: async (id) => { delete load()[id]; save(); } };
  }
  // Set when the core talks to this service over its stdin/stdout (WP_RS_MODE=pipe).
  let pipe = null;
  // Translations by "locale|domain", loaded once per copy.
  const i18n = {};
  const locale = () => (R().ctx && R().ctx.site && R().ctx.site.locale) || 'en_US';
  function translate(text, domain) {
    const d = domain || (R().ctx && R().ctx.plugin) || '';
    const loc = locale();
    if (loc === 'en_US') return text;
    const k = loc + '|' + d;
    if (!i18n[k] && typeof __rp_host === 'function') {
      try { const r = JSON.parse(__rp_host(JSON.stringify({ op: 'translations', domain: d }))); i18n[k] = (r && r.messages) || {}; } catch (e) { i18n[k] = {}; }
    }
    const m = i18n[k];
    return m && Object.prototype.hasOwnProperty.call(m, text) ? m[text] : text;
  }

  // RustPress names for the core hooks that carry WordPress's wp_ prefix: rp_head is wp_head.
  const WP_HOOKS = new Set(['enqueue_scripts','body_open','cron','dashboard_setup','footer','generate_attachment_metadata','get_attachment_url','handle_upload_prefilter','head','headers','insert_comment','insert_post','insert_post_data','loaded','login','login_failed','logout','mail','mail_failed','mail_from','mail_from_name','nav_menu_objects','set_comment_status','sitemaps_enabled','sitemaps_urls','update_nav_menu']);
  const hookName = (h) => (typeof h === 'string' && h.startsWith('rp_') && WP_HOOKS.has(h.slice(3)) ? 'wp_' + h.slice(3) : h);
  const add = (type) => (hook, cb, priority = 10, acceptedArgs = 1) => state.filters.push({ type, hook: hookName(hook), cb, priority, acceptedArgs });

  // Meta read during this call: an object's fields in one core call, kept until the call ends (as
  // WordPress's meta cache); a key the bulk read leaves out is read on its own. Any core call that
  // isn't a plain read forgets it all (saving a post or another plugin may change meta).
  const READS = /^(get_|query|count|cache_get|nonce_|can_|current_user|list_)/;
  async function metaCached(kind, id, key) {
    const slot = kind + ':' + id;
    let c = R().metaCache.get(slot);
    if (!c) {
      if (R().metaCache.size > 2000) R().metaCache = new Map();
      const r = await host({ op: 'get_' + kind + '_meta', [kind + '_id']: id, key: '' });
      c = { all: r && r.value && typeof r.value === 'object' && !Array.isArray(r.value) ? r.value : null, one: new Map() };
      R().metaCache.set(slot, c);
    }
    if (c.all && Object.prototype.hasOwnProperty.call(c.all, key)) return c.all[key];
    if (!c.one.has(key)) {
      const r = await host({ op: 'get_' + kind + '_meta', [kind + '_id']: id, key });
      c.one.set(key, r ? r.value : null);
    }
    return c.one.get(key);
  }

  function metaApi(kind, K) {
    const idf = kind + '_id';
    const ok = (r) => { if (r && r.error) throw new Error(r.error); return !!r && r.ok !== false; };
    return {
      ['get' + K + 'Meta']: async (id, key = '', single = true) => {
        if (key && single) return metaCached(kind, id, key);
        const r = await host(Object.assign({ op: 'get_' + kind + '_meta', [idf]: id, key }, single ? {} : { all: true }));
        return r ? r.value : null;
      },
      ['update' + K + 'Meta']: (id, key, value, prevValue) => host(Object.assign({ op: 'update_' + kind + '_meta', [idf]: id, key, value }, prevValue === undefined ? {} : { prev: prevValue })),
      ['add' + K + 'Meta']: async (id, key, value, unique = false) => ok(await host({ op: 'add_' + kind + '_meta', [idf]: id, key, value, unique: !!unique })),
      ['delete' + K + 'Meta']: (id, key, value) => host(Object.assign({ op: 'delete_' + kind + '_meta', [idf]: id, key }, value === undefined ? {} : { value })),
    };
  }
  async function host(op) {
    if (!READS.test(String((op && op.op) || ''))) R().metaCache = new Map();
    if (typeof __rp_host === 'function') return JSON.parse(__rp_host(JSON.stringify(op)));
    if (pipe) {
      const hid = String(pipe.next++);
      const call = pipe.als.getStore() || '0';
      return new Promise((resolve) => {
        pipe.waiting.set(hid, resolve);
        pipe.out('\x1eRPHOST ' + call + ' ' + hid + ' ' + JSON.stringify(op) + '\n');
      });
    }
    const c = R().ctx;
    const base = (c.api && c.api.base) || process.env.WP_RS_API;
    const token = (c.api && c.api.token) || process.env.WP_RS_TOKEN;
    if (!base || !token) return null;
    const res = await fetch(base.replace(/\/$/, '') + '/rp/v1/host', {
      method: 'POST',
      // The visitor's request: the core shares that request's cache across our host calls.
      headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token, 'X-RP-Request': String((c.request && c.request.id) || '').replace(/[^A-Za-z0-9]/g, '') },
      body: JSON.stringify(op),
    });
    return res.json();
  }

  function routeRegex(route) {
    return new RegExp('^' + route.replace(/\{([A-Za-z_]\w*)\}/g, '(?<$1>[^/]+)') + '$');
  }

  function describe() {
    const decl = (type) => state.filters.filter((f) => f.type === type).map((f) => ({ hook: f.hook, priority: f.priority, accepted_args: f.acceptedArgs }));
    return {
      filters: decl('filter'),
      actions: decl('action'),
      shortcodes: Object.keys(state.shortcodes),
      blocks: Object.keys(state.blocks).filter((n) => !state.blockTypes[n]),
      block_types: Object.values(state.blockTypes),
      routes: state.routes.map((r) => ({ namespace: r.namespace, route: r.route, methods: r.methods, csrf: r.csrf !== false })),
      post_types: state.postTypes,
      post_statuses: state.postStatuses,
      page_templates: state.pageTemplates,
      taxonomies: state.taxonomies,
      admin_pages: Object.values(state.adminPages).map(({ callback, ...p }) => p),
      pages: Object.entries(state.pages).map(([path, p]) => ({ path, methods: p.methods, csrf: p.csrf !== false })),
      csrf_except_ajax: state.csrfExceptAjax || [],
      rewrite_rules: state.rewriteRules || [],
      endpoints: state.endpoints || [],
      link_rewrites: state.linkRewrites || [],
      filter_batch: true,
      dashboard_widgets: Object.values(state.dashboardWidgets || {}).map(({ callback, ...w }) => w),
      query_vars: state.queryVars || [],
      meta_boxes: Object.values(state.metaBoxes).map(({ callback, ...b }) => Object.assign(b, { render: !!callback })),
      meta: state.meta,
      assets: state.assets,
      ai_tools: Object.entries(state.aiTools).map(([name, t]) => ({ name, description: t.description, input_schema: t.inputSchema, risk: t.risk, ability: t.ability })),
    };
  }

  // Scripts and styles enqueued while answering a request go back with the reply.
  const assetArgs = (handle, src, type, o = {}) => ({ handle, src: src || '', type, deps: [].concat(o.deps || []), version: String(o.version || ''), in_footer: o.footer !== false && o.inFooter !== false, strategy: o.strategy || '', module: !!o.module, media: o.media || '', where: [].concat(o.where || 'front'), inline_before: [], inline_after: [] });
  const pushAsset = (a) => (R().assets ? R().assets : state.assets).push(a);

  async function handle(req) {
    const r = R();
    r.assets = req.kind === 'describe' ? null : [];
    const reply = await handleInner(req);
    if (r.assets && r.assets.length && reply && typeof reply === 'object') reply.assets = r.assets;
    r.assets = null;
    return reply;
  }

  async function handleInner(req) {
    // The sandbox leaves the context out when it is the one this copy received last.
    const r = R();
    if (!req.context_same) r.ctx = req.context || {};
    r.metaCache = new Map();
    const args = req.args || [];
    // The core names the priority it is calling (one call per priority); without it, all of them.
    const sorted = (type) => state.filters.filter((f) => f.type === type && f.hook === req.hook && (req.priority === undefined || f.priority === req.priority)).sort((a, b) => a.priority - b.priority);
    switch (req.kind) {
      case 'describe':
        return { result: describe() };
      case 'filter': {
        let value = args[0];
        for (const f of sorted('filter')) value = await f.cb(...[value, ...args.slice(1)].slice(0, Math.max(1, f.acceptedArgs)));
        return { result: value };
      }
      // The same filter over many values in one call (the links of a list): args[0] is a list
      // of argument lists; the answer is the list of results.
      case 'filter_batch': {
        const out = [];
        for (const a of Array.isArray(args[0]) ? args[0] : []) {
          let value = a[0];
          for (const f of sorted('filter')) value = await f.cb(...[value, ...a.slice(1)].slice(0, Math.max(1, f.acceptedArgs)));
          out.push(value);
        }
        return { result: out };
      }
      case 'action': {
        let output = '';
        for (const f of sorted('action')) {
          const r = await f.cb(...args.slice(0, f.acceptedArgs));
          if (typeof r === 'string') output += r;
        }
        return { output };
      }
      case 'shortcode': {
        const cb = state.shortcodes[req.hook];
        if (!cb) return { error: 'unknown shortcode ' + req.hook };
        return { result: String(await cb(args[0] || {}, args[1], req.hook)) };
      }
      case 'block': {
        const cb = state.blocks[req.hook];
        return cb ? { result: String(await cb(args[0] || {}, args[1] || '')) } : { error: 'unknown block' };
      }
      case 'dashboard_widget': {
        const w = (state.dashboardWidgets || {})[req.hook];
        return w ? { output: String(await w.callback(args[0] || {})) } : { error: 'unknown dashboard widget ' + req.hook };
      }
      case 'meta_box': {
        const b = state.metaBoxes[req.hook];
        return b && b.callback ? { output: String(await b.callback(args[0] || {})) } : { error: 'unknown meta box ' + req.hook };
      }
      case 'ai_tool': {
        const t = state.aiTools[req.hook];
        return t ? { result: await t.callback(args[0] || {}, args[1] || {}) } : { error: 'unknown AI tool ' + req.hook };
      }
      case 'page': {
        const p = state.pages[req.hook];
        return p ? { result: await p.callback(args[0] || {}) } : { error: 'unknown page ' + req.hook };
      }
      case 'admin_page': {
        const p = state.adminPages[req.hook];
        return p ? { output: String(await p.callback(args[0] || {})) } : { error: 'unknown admin page' };
      }
      case 'rest': {
        const r = args[0] || {};
        for (const route of state.routes) {
          if (!route.methods.includes((r.method || 'GET').toUpperCase())) continue;
          const m = routeRegex('/' + route.namespace + route.route).exec(r.route || '');
          if (!m) continue;
          const request = { method: r.method, route: r.route, params: Object.assign({}, r.params, m.groups || {}), body: r.body, headers: r.headers || {} };
          if (route.permission_callback && (await route.permission_callback(request)) !== true) {
            return { result: { status: 403, data: { code: 'rest_forbidden', message: 'Sorry, you are not allowed to do that.' } } };
          }
          const out = await route.callback(request);
          if (out && out.__response) return { result: { status: out.status, data: out.data, headers: out.headers || {} } };
          return { result: { status: 200, data: out } };
        }
        return { result: { status: 404, data: { code: 'rest_no_route', message: 'No route was found matching the URL and request method.' } } };
      }
      case 'activate':
      case 'deactivate':
        for (const cb of state[req.kind]) await cb();
        return { result: true };
    }
    return { error: 'unknown request kind ' + req.kind };
  }

  async function safeHandle(raw, extra) {
    try {
      const req = typeof raw === 'object' && raw ? raw : JSON.parse(raw || '{"kind":"describe"}');
      if (extra && req.context) Object.assign(req.context, extra);
      // Separate state only where requests overlap (an http, pipe or remote service): als.run
      // costs a few µs per call in Node, nothing to pay in one-request stdio programs.
      return await (als && concurrent ? als.run({ ctx: {}, metaCache: new Map(), assets: null }, () => handle(req)) : handle(req));
    } catch (e) {
      // The message first (QuickJS stacks don't include it, Node's do), then the stack.
      const msg = String(e && e.message !== undefined ? (e.name || 'Error') + ': ' + e.message : e);
      const stack = e && e.stack ? String(e.stack) : '';
      return { error: stack && !stack.startsWith(msg) ? msg + '\n' + stack : stack || msg };
    }
  }

  // menuPage(slug, title, cb, 'manage_options') goes under Plugins; with options:
  // {capability, menuTitle, parent: 'options-general.php' | 'edit.php?post_type=product' | 'my-shop' | 'none',
  //  topLevel: true, icon, position, fullscreen: true, submenuTitle: first sub-item's label}.
  function menuPage(slug, title, callback, opts = 'manage_options') {
    const o = typeof opts === 'string' ? { capability: opts } : (opts || {});
    state.adminPages[slug] = { slug, title, menu_title: o.menuTitle || title, capability: o.capability || 'manage_options', parent: o.parent || '', top_level: !!o.topLevel, icon: o.icon || '', position: typeof o.position === 'number' ? o.position : null, fullscreen: !!o.fullscreen, submenu_title: o.submenuTitle || '', callback };
  }

  // Hooks across packages: this plugin's own callbacks run here, then (when anyone else listens:
  // other plugins or the core) everyone else's through the site.
  const ownSorted = (type, hook) => state.filters.filter((f) => f.type === type && f.hook === hook).sort((a, b) => a.priority - b.priority);
  const elsewhere = (hook) => ((R().ctx && R().ctx.hooks_elsewhere) || []).includes(hook);
  async function doAction(hook, ...args) {
    hook = hookName(hook);
    let output = '';
    for (const f of ownSorted('action', hook)) {
      const r = await f.cb(...args.slice(0, f.acceptedArgs));
      if (typeof r === 'string') output += r;
    }
    if (elsewhere(hook)) {
      const r = await host({ op: 'do_action', hook, args, request: ((R().ctx && R().ctx.request) || {}).id });
      if (r && r.error) throw new Error(r.error);
      if (r && typeof r.output === 'string') output += r.output;
    }
    return output;
  }
  async function applyFilters(hook, value, ...args) {
    hook = hookName(hook);
    for (const f of ownSorted('filter', hook)) value = await f.cb(...[value, ...args].slice(0, Math.max(1, f.acceptedArgs)));
    if (elsewhere(hook)) {
      const r = await host({ op: 'apply_filters', hook, value, args, request: ((R().ctx && R().ctx.request) || {}).id });
      if (r && r.error) throw new Error(r.error);
      if (r && r.value !== undefined && r.value !== null) value = r.value;
    }
    return value;
  }

  return {
    addFilter: add('filter'),
    addAction: add('action'),
    // Your plugin's public extension points (prefix them with your slug), and other packages':
    //   await rp.doAction('myshop_order_paid', orderId);
    //   const total = await rp.applyFilters('myshop_cart_total', subtotal, cart);
    doAction,
    applyFilters,
    // Background jobs with retries: the hook (registered with addAction) runs later in a worker;
    // throw to fail it and it runs again after a growing pause (30 s, 2 min, 10 min by default).
    //   await rp.queue.push('myslug_sync_order', [orderId], {delay: 0, attempts: 5, backoff: [10, 60, 300], unique: 'order-' + orderId});
    queue: {
      push: async (hook, args = [], o = {}) => { const r = await host({ op: 'queue_push', hook, args: [].concat(args), delay: o.delay || 0, attempts: o.attempts || 3, backoff: o.backoff || [], timeout: o.timeout || 0, unique: o.unique || '', queue: o.queue || '' }); if (r && r.error) throw new Error(r.error); return r && r.id; },
      cancel: async (o = {}) => { const r = await host({ op: 'queue_cancel', id: o.id || 0, unique: o.unique || '' }); return r ? r.cancelled : 0; },
    },
    // Private files (rp-content/plugin-files/<slug>/, never served directly): invoices, downloads,
    // exports. Text, or base64 for bytes ({base64: true}). Hand one to a visitor from a page or
    // route after your own checks: return { file: 'invoices/42.pdf', download_name: 'Invoice 42.pdf' }
    // (add inline: true to show images, PDFs, video in the browser). Bytes you made: { body_base64, headers }.
    files: {
      put: async (path, data, o = {}) => { const r = await host(Object.assign({ op: 'file_put', path }, o.base64 ? { data_base64: data } : { data: String(data) })); if (r && r.error) throw new Error(r.error); return r.size; },
      get: async (path, o = {}) => { const r = await host({ op: 'file_get', path, base64: !!o.base64 }); if (r && r.error) throw new Error(r.error); return o.base64 ? r.data_base64 : r.data; },
      delete: async (path) => { const r = await host({ op: 'file_delete', path }); return !!(r && r.deleted); },
      exists: async (path) => { const r = await host({ op: 'file_exists', path }); return !!(r && r.value); },
      list: async (prefix = '') => { const r = await host({ op: 'file_list', prefix }); if (r && r.error) throw new Error(r.error); return r.files || []; },
      // Public files (a builder's generated CSS, self-hosted fonts, images; no scripts, pages or SVG):
      // await rp.files.putPublic('css/post-7.css', css) → its address, which changes with the content.
      putPublic: async (path, data, o = {}) => { const r = await host(Object.assign({ op: 'public_file_put', path }, o.base64 ? { data_base64: data } : { data: String(data) })); if (r && r.error) throw new Error(r.error); return r.url; },
      publicUrl: async (path) => { const r = await host({ op: 'public_file_url', path }); return r && r.exists ? r.url : null; },
      deletePublic: async (path) => { const r = await host({ op: 'public_file_delete', path }); return !!(r && r.deleted); },
    },
    // Realtime (the site's built-in WebSocket server, Pusher protocol): send an event to browsers
    // subscribed to one of the plugin's own channels ('<slug>-…', 'private-<slug>-…',
    // 'presence-<slug>-…') on a realtime app the owner created (Settings › Realtime; its id, or the
    // first app). Who may join private channels: addFilter('realtime_authorize', (ok, appId, channel, userId) => …).
    realtime: {
      publish: async (channel, event, data, appId = '') => { const r = await host({ op: 'realtime_publish', app: appId, channel, event, data }); if (r && r.error) throw new Error(r.error); return r; },
    },
    // A notification in the admin's bell for the site's administrators. `group` replaces an
    // earlier notification with the same group (one "5 new orders" line, not five).
    notifyAdmins: async (title, body = '', url = '', group) => { const r = await host(Object.assign({ op: 'notify', title, body, url }, group ? { group } : {})); if (r && r.error) throw new Error(r.error); return true; },
    // Optional integrations: check, never assume (`Requires Plugins` is for hard needs).
    isPluginActive: (slug) => ((R().ctx && R().ctx.active_plugins) || []).includes(String(slug).toLowerCase()),
    pluginVersion: async (slug) => { const r = await host({ op: 'plugin_active', slug: String(slug) }); return r && r.installed ? r.version : null; },
    addShortcode: (tag, cb) => { state.shortcodes[tag] = cb; },
    // registerBlockType('shop/card', (attrs, content) => html), or with editor settings:
    // registerBlockType('shop/card', { title, description, category, icon, attributes: {title: {type: 'string', default: ''}}, postTypes, preview, render }).
    registerBlockType: (name, opts) => {
      if (typeof opts === 'function') { state.blocks[name] = opts; return; }
      const o = opts || {};
      state.blocks[name] = o.render || ((a, content) => content || '');
      state.blockTypes[name] = { name, title: o.title || '', description: o.description || '', category: o.category || '', icon: o.icon || '', keywords: o.keywords || [], attributes: o.attributes || {}, post_types: o.postTypes || o.post_types || [], preview: o.preview !== false };
    },
    registerRestRoute: (namespace, route, opts) => {
      const methods = [].concat(opts.methods || 'GET').flatMap((m) => String(m).split(',')).map((m) => m.trim().toUpperCase());
      state.routes.push({ namespace: namespace.replace(/^\/|\/$/g, ''), route: '/' + route.replace(/^\//, ''), methods, callback: opts.callback, permission_callback: opts.permission_callback, csrf: opts.csrf !== false });
    },
    registerPostType: (name, args = {}) => state.postTypes.push(Object.assign({ name, label: name[0].toUpperCase() + name.slice(1) + 's', public: true }, args)),
    // A status for your types (never public: like drafts): registerPostStatus('wc-processing', {label: 'Processing', postTypes: ['shop_order']}).
    // Names: <plugin>_… or wc-…, at most 20 characters.
    // A template in the editor's Template list, from your templates/ folder: registerPageTemplate('landing.html', {label: 'Landing page', postTypes: ['page', 'post']}). Extend "rp/canvas.html" for a page without the theme's header and footer.
    registerPageTemplate: (file, o = {}) => state.pageTemplates.push({ file, label: o.label || '', post_types: [].concat(o.postTypes || o.post_types || []) }),
    registerPostStatus: (name, o = {}) => state.postStatuses.push({ name, label: o.label || name, post_types: [].concat(o.postTypes || o.post_types || []), show_in_admin_all_list: o.showInAdminAllList !== false && o.show_in_admin_all_list !== false, show_in_admin_status_list: o.showInAdminStatusList !== false && o.show_in_admin_status_list !== false, public: !!o.public }),
    registerTaxonomy: (name, objectTypes, args = {}) => state.taxonomies.push(Object.assign({ name, label: name, object_types: [].concat(objectTypes) }, args)),
    addMenuPage: menuPage,
    // An admin screen's full address: adminUrl('page?page=shop-orders'), adminUrl('posts?post_type=product'),
    // adminUrl('settings'). RustPress admin addresses have no .php (old WordPress names are converted).
    adminUrl: (path = '') => {
      const clean = String(path).replace(/^\/+/, '').replace(/^([\w-]+\.php)/, (f) => ({ 'admin.php': 'page', 'edit.php': 'posts', 'post-new.php': 'posts/new', 'post.php': 'post', 'upload.php': 'media', 'edit-comments.php': 'comments', 'edit-tags.php': 'terms', 'users.php': 'users', 'profile.php': 'profile', 'themes.php': 'themes', 'plugins.php': 'plugins', 'options-general.php': 'settings', 'tools.php': 'tools', 'index.php': '' })[f] ?? f);
      return String((R().ctx && R().ctx.site && R().ctx.site.url) || '/').replace(/\/?$/, '/') + 'rp-admin/' + clean;
    },
    // A settings screen the core draws, checks and saves (no HTML to write): fields as in
    // addMetaBox, each key an option named <plugin>_…:
    //   rp.addSettingsPage('shop-settings', {title: 'Shop', parent: 'settings', sections: [
    //     {id: 'general', title: 'General', fields: [{key: 'shop_currency', label: 'Currency', type: 'select', options: ['USD', 'EUR'], default: 'USD'}]}]});
    // Read them with getOption('shop_currency'); the rp_settings_saved action fires after a save.
    // A box on the admin dashboard: rp.addDashboardWidget('sales', 'Sales today', async () => html,
    //   {capability: 'manage_options', context: 'normal' | 'side', priority: 'high' | 'core' | 'default' | 'low'}).
    // Each user can still hide or move it (Screen Options on the dashboard).
    addDashboardWidget: (id, title, callback, o = {}) => { (state.dashboardWidgets = state.dashboardWidgets || {})[id] = { id, title, capability: o.capability || 'read', context: o.context || 'normal', priority: o.priority || 'core', callback }; },
    addSettingsPage: (slug, o = {}) => {
      state.adminPages[slug] = { slug, title: o.title || slug, menu_title: o.menuTitle || o.title || slug, capability: o.capability || 'manage_options', parent: o.parent === undefined ? 'options-general.php' : o.parent, top_level: !!o.topLevel, icon: o.icon || '', position: typeof o.position === 'number' ? o.position : null, fullscreen: false, description: o.description || '', sections: (o.sections || []).map((x) => ({ id: x.id || '', title: x.title || '', fields: x.fields || [] })) };
    },
    addSubmenuPage: (parent, slug, title, callback, opts = 'manage_options') => {
      const o = typeof opts === 'string' ? { capability: opts } : (opts || {});
      const page = state.adminPages[slug];
      if (page && page.top_level && parent === slug) {
        // WordPress's way to name a menu's first item: the top-level page stays as it is.
        page.submenu_title = o.menuTitle || title;
        if (callback) page.callback = callback;
        return;
      }
      menuPage(slug, title, callback, Object.assign({}, o, { parent: parent || 'none', topLevel: false }));
    },
    // A public address at the site root: registerPage('/sitemap.xml', (req) => ({ status: 200, body, headers: { 'Content-Type': 'application/xml' } })).
    // {name} matches one path segment, a trailing * the rest; return HTML or { status, body, headers }.
    // A tool for the site's AI agents and MCP clients. risk: 'read' (looks only), 'draft' (creates
    // drafts or plugin data, nothing live) or 'ask' (changes the site: runs once the owner approves).
    // ability: 'content' (default) or 'site'. The callback gets (args, { user, agent }); validate
    // args like any input and return a string or JSON with only what the agent needs.
    //   rp.registerAiTool('create_product', { description: 'Create a product as a draft', risk: 'draft',
    //     inputSchema: { type: 'object', properties: { title: { type: 'string' }, price: { type: 'number' } }, required: ['title'] } },
    //     async (a) => ({ id: (await rp.db.insert('products', { title: a.title, price: a.price })).id }));
    // A box of fields on the post editor. Declare `fields` and RustPress draws, checks and saves
    // them as post meta (types: text, textarea, html, number, url, email, date, time, datetime,
    // color, checkbox, select, radio, image, file, post, user, repeater). Or pass `render(post)` to
    // draw it yourself and save in a save_post action from context().request.post (list the meta
    // keys you write in `keys`).
    //   rp.addMetaBox('product-data', { title: 'Product', postTypes: ['product'], context: 'normal',
    //     fields: [{ key: 'price', label: 'Price', type: 'number', min: 0, step: 0.01, required: true },
    //              { key: 'size', type: 'select', options: ['S', 'M', 'L'] }] });
    // object: 'post' (default), 'user' (profile screens) or 'term' (with taxonomies: ['category']).
    addMetaBox: (id, o, render) => { state.metaBoxes[id] = { id, title: o.title || id, object: o.object || 'post', post_types: [].concat(o.postTypes || o.post_types || 'post'), taxonomies: [].concat(o.taxonomies || []), context: o.context || 'normal', fields: o.fields || [], keys: o.keys || [], capability: o.capability || '', callback: render || null }; },
    // Post meta with a type (string, integer, number, boolean, array, object); showInRest puts it
    // in the REST API's `meta` (also for keys starting with _).
    // registerMeta('book', key, …) for posts; registerMeta('user' | 'term' | 'comment', key, {objectType: 'user'}) for the others; comment meta of one comment type: registerMeta('review', key, {objectType: 'comment'}).
    registerMeta: (postType, key, o = {}) => { state.meta.push({ object: o.objectType || 'post', post_type: o.objectType === 'comment' ? (postType && postType !== 'comment' ? postType : '*') : o.objectType && o.objectType !== 'post' ? '*' : (postType || '*'), key, type: o.type || 'string', default: o.default === undefined ? null : o.default, show_in_rest: !!o.showInRest, description: o.description || '', revisions: !!(o.revisions || o.revisionsEnabled) }); },
    // The active theme's colours and fonts ({colors: [{name, value, css}], fonts, variables}): store css (var(--accent)).
    designTokens: async () => host({ op: 'design_tokens' }),
    // Your templates/<name> as HTML (shortcodes, block renders, routes): the theme overrides it
    // with templates/plugins/<your-slug>/<name>. The template sees context plus site, theme_url (.html only). Lists: one call, loop in the template.
    renderTemplate: async (name, context = {}) => { const r = await host({ op: 'render_template', name, context }); if (!r || typeof r.html !== 'string') throw new Error((r && r.error) || 'The template could not be rendered.'); return r.html; },
    // Revisions of a post, newest first ({id, author, date, title, content, excerpt}); content:read.
    revisions: async (postId) => { const r = await host({ op: 'revisions', id: postId }); if (r && r.error) throw new Error(r.error); return r.revisions; },
    // Put a revision back, with meta registered with {revisions: true}; content:write.
    restoreRevision: async (revisionId) => { const r = await host({ op: 'restore_revision', id: revisionId }); if (r && r.error) throw new Error(r.error); return r.post_id; },
    // WordPress's meta functions for post, user, term and comment: get(id, key, single = true)
    // (false: every value of the key), update(id, key, value, prevValue?), add(id, key, value,
    // unique?) → false when unique and the key already has a value, delete(id, key, value?).
    ...metaApi('post', 'Post'),
    // User, term and comment meta: keys named after the plugin need no permission (a user's own
    // when they're signed in); others need users / content:read / content:write.
    ...metaApi('user', 'User'),
    ...metaApi('term', 'Term'),
    ...metaApi('comment', 'Comment'),
    // Scripts and styles. Called while the plugin loads: added on every page of `where` ('front',
    // 'admin', 'login'); called inside a hook (rp_enqueue_scripts / admin_enqueue_scripts): that
    // page only. `src`: a file in a folder of the plugin ('assets/app.js') or an https address.
    //   rp.enqueueScript('my-cart', 'assets/cart.js', { deps: ['my-lib'], strategy: 'defer' });
    //   rp.localizeScript('my-cart', 'MyCart', { restUrl: '/rp-json/my-cart/v1/' });
    enqueueScript: (handle, src, o = {}) => pushAsset(assetArgs(handle, src, 'script', o)),
    enqueueStyle: (handle, src, o = {}) => pushAsset(assetArgs(handle, src, 'style', o)),
    addInlineScript: (handle, code, position = 'after') => pushAsset(Object.assign(assetArgs(handle, '', 'script'), position === 'before' ? { inline_before: [String(code)] } : { inline_after: [String(code)] })),
    addInlineStyle: (handle, css) => pushAsset(Object.assign(assetArgs(handle, '', 'style'), { inline_after: [String(css)], inline_only: true })),
    localizeScript: (handle, name, data) => pushAsset(Object.assign(assetArgs(handle, '', 'script'), { inline_before: ['var ' + String(name).replace(/[^A-Za-z0-9_$]/g, '') + ' = ' + JSON.stringify(data).replace(/</g, '\\u003c') + ';'] })),
    // Call another website (needs the "network" permission; "network": ["api.stripe.com"] in
    // plugin.json limits it). Public addresses only; 15 s, 5 MB. Body: a string, or JSON for objects.
    //   const r = await rp.http('POST', 'https://api.stripe.com/v1/payment_intents', { headers: { Authorization: 'Bearer ' + key }, body: 'amount=1000&currency=eur' });
    //   r → { status, headers, body, json }
    // The visitor's request: { id, method, path, get, post, cookies (this plugin's own), ip,
    // user_agent, referer, https }. `post` is what a POST submitted, in any handler (a page, an
    // AJAX action, a filter during a form post): form fields as an object (`name[]` gives a list),
    // or a JSON body as it is; null for GET. While a post is saved in the editor it is that form.
    request: () => (R().ctx && R().ctx.request) || {},
    getCookie: (name) => (((R().ctx && R().ctx.request) || {}).cookies || {})[name],
    // A cookie for this visitor, stored as rp_<plugin>__<name> (only this plugin sees it; pages for
    // visitors carrying it aren't shared by caches). o: { maxAge: seconds (0 = session, -1 = delete),
    // path, httpOnly (default true), sameSite ('Lax') }.
    // Registrations built from settings (attribute taxonomies): after saving the setting, call this
    // and the core asks the plugin again what it registers (at most every 10 seconds).
    refreshRegistrations: () => host({ op: 'refresh_registrations' }),
    // Sign the visitor in as a customer the plugin just made (needs "users"; never staff accounts).
    // A sign-out link for this visitor, then back to redirectTo on this site (no "Do you really
    // want to log out?"): rp.logoutUrl('/my-account/'). In your own POST handler, after
    // your nonce check: await rp.logoutUser() ("users" permission).
    logoutUrl: async (redirectTo = '') => { const r = await host({ op: 'logout_url', request: ((R().ctx && R().ctx.request) || {}).id, redirect_to: String(redirectTo || '') }); if (r && r.error) throw new Error(r.error); return r.url; },
    logoutUser: async () => { const r = await host({ op: 'logout_user', request: ((R().ctx && R().ctx.request) || {}).id }); if (r && r.error) throw new Error(r.error); return true; },
    loginUser: async (userId, o = {}) => { const r = await host({ op: 'login_user', request: ((R().ctx && R().ctx.request) || {}).id, user_id: userId, remember: !!o.remember }); if (r && r.error) throw new Error(r.error); return true; },
    setCookie: (name, value, o = {}) => host({ op: 'set_cookie', request: ((R().ctx && R().ctx.request) || {}).id, name, value: String(value), max_age: o.maxAge || 0, path: o.path || '/', http_only: o.httpOnly !== false, same_site: o.sameSite || 'Lax' }),
    // Nonces for your own forms and AJAX (namespaced to this plugin): put createNonce('save-cart')
    // in the form or script, check it with verifyNonce(value, 'save-cart') when it comes back.
    createNonce: async (action = '-1') => { const r = await host({ op: 'nonce_create', request: ((R().ctx && R().ctx.request) || {}).id, action: String(action) }); if (r && r.error) throw new Error(r.error); return r.nonce; },
    verifyNonce: async (nonce, action = '-1') => { if (!nonce) return false; const r = await host({ op: 'nonce_verify', request: ((R().ctx && R().ctx.request) || {}).id, action: String(action), nonce: String(nonce) }); return !!(r && r.valid); },
    // Send the visitor elsewhere when this request ends: redirect('/thank-you/'), or another site
    // (a payment page); {safe: true} keeps it on this site.
    redirect: (url, status = 302, o = {}) => host({ op: 'redirect', request: ((R().ctx && R().ctx.request) || {}).id, url: String(url), status, safe: !!o.safe }),
    // Roles and capabilities (needs the "users" permission; site-wide capabilities need "site").
    //   await rp.addRole('shop_manager', 'Shop manager', ['read', 'edit_products', 'manage_shop']);
    //   await rp.addCap('administrator', 'manage_shop');
    addRole: (role, name, capabilities = ['read']) => host({ op: 'add_role', role, name, capabilities }),
    removeRole: (role) => host({ op: 'remove_role', role }),
    addCap: (role, cap) => host({ op: 'add_cap', role, cap }),
    removeCap: (role, cap) => host({ op: 'remove_cap', role, cap }),
    getRole: async (role) => { const r = await host({ op: 'get_role', role }); return r ? r.value : null; },
    getRoles: async () => { const r = await host({ op: 'get_roles' }); return r ? r.value : {}; },
    setUserRole: (userId, role) => host({ op: 'set_user_role', user_id: userId, role }),
    // Whether the current user has a capability (the core's check: roles, custom capabilities, ownership).
    currentUserCan: async (cap, objectId = 0) => { const r = await host({ op: 'user_can', user_id: ((R().ctx && R().ctx.user) || {}).id || 0, cap, object_id: objectId }); return !!(r && r.value); },
    // o.body: text or an object (sent as JSON). Binary: o.bodyBase64 (bytes, base64) or o.bodyUpload
    // (a file from the uploads folder, '2026/12/photo.jpg', streamed from disk; the "uploads"
    // permission; up to 120 s). o.responseBase64: the answer comes back as bodyBase64, intact.
    http: async (method, url, o = {}) => {
      const op = { op: 'http', method, url, headers: o.headers || {}, body: o.body === undefined ? null : o.body };
      if (o.timeout) op.timeout = o.timeout; // else the core's: 15 s, 120 s for bodyUpload
      if (o.bodyBase64 !== undefined) op.body_base64 = o.bodyBase64;
      if (o.bodyUpload !== undefined) op.body_upload = o.bodyUpload;
      if (o.responseBase64) op.response_base64 = true;
      const r = await host(op);
      if (r && r.body_base64 !== undefined) r.bodyBase64 = r.body_base64;
      return r;
    },
    // Uploaded files, for storage plugins (S3, R2, a CDN) with the "uploads" permission, by the
    // relative path add_attachment lists: get → base64 (up to 10 MB), info → {size, mime, modified}.
    uploads: {
      get: async (file) => { const r = await host({ op: 'upload_get', file }); if (!r || r.error) throw new Error((r && r.error) || 'Reading the upload failed.'); return r.data_base64; },
      info: async (file) => { const r = await host({ op: 'upload_info', file }); return r && !r.error ? r : null; },
    },
    // A media library image (JPEG/PNG) saved as WebP ("content:write"): links in posts and post
    // meta follow, the old files are deleted unless keepOriginal. Quality 1-100 (default: the
    // owner's Settings › Media). → {converted, file, url, saved, posts_updated} or {converted: false, reason}.
    convertImage: async (id, o = {}) => {
      const op = { op: 'image_convert', id: Number(id), format: 'webp' };
      if (o.quality !== undefined) op.quality = Number(o.quality);
      if (o.keepOriginal !== undefined) op.keep_original = !!o.keepOriginal;
      const r = await host(op);
      if (!r || r.error) throw new Error((r && r.error) || 'Converting the image failed.');
      return r;
    },
    // Unguessable values for tokens, keys, download links and passwords (from a secure source,
    // never Math.random): randomBytes(16) → 32 hex characters; randomToken(32) → 43 URL-safe
    // characters (32 random bytes). crypto.getRandomValues and crypto.randomUUID work too.
    // Translations (language packs: languages/<domain>-<locale>.json, domain = the plugin's slug
    // unless given). In the sandbox __() loads them itself; under Node, await
    // loadTextdomain() once (e.g. at the start of a callback) and __() is synchronous after.
    __: (text, domain) => translate(String(text), domain),
    _x: (text, context, domain) => translate(String(text), domain),
    _n: (single, plural, n, domain) => translate(String(n == 1 ? single : plural), domain),
    loadTextdomain: async (domain) => { const d = domain || (R().ctx && R().ctx.plugin) || ''; const k = locale() + '|' + d; if (!i18n[k]) { const r = await host({ op: 'translations', domain: d }); i18n[k] = (r && r.messages) || {}; } return i18n[k]; },
    locale: () => locale(),
    isRtl: () => !!(R().ctx && R().ctx.site && R().ctx.site.rtl),
    sprintf: (fmt, ...args) => { let i = 0; return String(fmt).replace(/%(?:(\d)\$)?[sd]/g, (_, p) => String(args[p ? +p - 1 : i++] ?? '')); },
    // The core's HTML sanitizer (as for post content): await rp.kses(html); mode 'form' keeps form
    // controls, 'title' only inline formatting. Use it on HTML typed by users without unfiltered_html.
    kses: async (html, mode = 'post') => { const s = String(html ?? ''); if (!/[<&]/.test(s)) return s; const r = await host({ op: 'kses', html: s, mode }); if (r && r.error) throw new Error(r.error); return r.value; },
    // Webhook signatures: await rp.hmac('sha256', secret, body) → hex (o: {keyEncoding: 'hex'|'base64',
    // output: 'base64'}); rp.hash('sha256', text); await rp.safeEqual(a, b) compares in constant time.
    hmac: async (alg, key, data, o = {}) => { const r = await host(Object.assign({ op: 'hmac', alg, key, key_encoding: o.keyEncoding || 'utf8', output: o.output || 'hex' }, o.base64 ? { data_base64: String(data) } : { data: String(data) })); if (r && r.error) throw new Error(r.error); return r.value; },
    // o.base64: data is base64 bytes; o.upload: hash an uploaded file instead (an S3 payload hash).
    hash: async (alg, data, o = {}) => { const r = await host(Object.assign({ op: 'hash', alg, output: o.output || 'hex' }, o.upload ? { upload: o.upload } : o.base64 ? { data_base64: String(data) } : { data: String(data) })); if (r && r.error) throw new Error(r.error); return r.value; },
    safeEqual: async (a, b) => { const r = await host({ op: 'equal', a: String(a), b: String(b) }); return !!(r && r.value); },
    randomBytes: (n = 16) => Array.from(randomU8(Math.max(1, Math.min(65536, n | 0))), (x) => x.toString(16).padStart(2, '0')).join(''),
    randomToken: (n = 32) => {
      // base64url by hand: the sandbox has neither btoa nor Buffer.
      const b = randomU8(Math.max(1, Math.min(4096, n | 0)));
      const A = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';
      let out = '';
      for (let i = 0; i < b.length; i += 3) {
        const v = (b[i] << 16) | ((b[i + 1] || 0) << 8) | (b[i + 2] || 0);
        out += A[(v >> 18) & 63] + A[(v >> 12) & 63] + (i + 1 < b.length ? A[(v >> 6) & 63] : '') + (i + 2 < b.length ? A[v & 63] : '');
      }
      return out;
    },
    registerAiTool: (name, o, callback) => { state.aiTools[name] = { description: o.description || '', inputSchema: o.inputSchema || { type: 'object', properties: {} }, risk: o.risk || 'ask', ability: o.ability || 'content', callback }; },
    // The callback gets { method, path, params (query string, form fields and {name} parts),
    // post (the submitted fields, as in request().post), body (raw text), headers }.
    // registerPage(path, cb, ['POST'], {csrf: false}) accepts posts from other sites carrying the
    // visitor's cookies (a payment page posting back); webhooks from servers need nothing.
    registerPage: (path, callback, methods = ['GET'], o = {}) => { state.pages['/' + String(path).replace(/^\//, '')] = { callback, methods: [].concat(methods).map((m) => String(m).toUpperCase()), csrf: o.csrf !== false }; },
    // Custom addresses: rp.addRewriteRule('^events/([0-9]{4})/?$', 'index.php?post_type=event&event_year=$matches[1]', 'top');
    // rp.addQueryVar('event_year'); in a request: rp.getQueryVar('event_year'). Pick your template with the
    // template_include filter when a rule sets only your variables.
    // /my-account/orders/ and /my-account/orders/5/: rp.addRewriteEndpoint('orders', rp.EP_ROOT | rp.EP_PAGES); query var 'orders' is '' or '5'.
    addRewriteEndpoint: (name, places = 4096, queryVar = '') => { (state.endpoints = state.endpoints || []).push({ name: String(name), query_var: String(queryVar || name), places: Number(places) || 4096 }); },
    EP_NONE: 0, EP_PERMALINK: 1, EP_ATTACHMENT: 2, EP_DATE: 4, EP_YEAR: 8, EP_MONTH: 16, EP_DAY: 32, EP_ROOT: 64, EP_COMMENTS: 128, EP_SEARCH: 256, EP_CATEGORIES: 512, EP_TAGS: 1024, EP_AUTHORS: 2048, EP_PAGES: 4096, EP_ALL_ARCHIVES: 3644, EP_ALL: 8191,
    addRewriteRule: (regex, query, after = 'bottom') => { (state.rewriteRules = state.rewriteRules || []).push({ regex: String(regex), query: String(query), after: after === 'top' ? 'top' : 'bottom' }); },
    // Move addresses without a filter per link: rp.addLinkRewrite('/rpshop_attribute/brand/', '/brand/').
    // Links the core builds that start with the first path start with the second instead, the new
    // addresses answer, and the old ones redirect there (301). Declared once; costs nothing per link.
    addLinkRewrite: (from, to) => { (state.linkRewrites = state.linkRewrites || []).push({ from: String(from), to: String(to) }); },
    addQueryVar: (name) => { (state.queryVars = state.queryVars || []).push(String(name)); },
    getQueryVar: (name, dflt = '') => { const v = (((R().ctx && R().ctx.query) || {}).vars || {})[name]; return v === undefined || v === null ? dflt : v; },
    csrfExceptAjax: (action) => { (state.csrfExceptAjax = state.csrfExceptAjax || []).push(String(action)); },
    onActivate: (cb) => state.activate.push(cb),
    onDeactivate: (cb) => state.deactivate.push(cb),
    response: (data, status = 200, headers = {}) => ({ __response: true, data, status, headers }),
    context: () => R().ctx,
    api: async (method, path, body) => { const r = await host({ op: 'rest', method, path, body }); return r && r.data; },
    // WP_Query: await rp.queryPosts({post_type: 'product', meta_query: [{key: 'shop_price', value: [10, 50], compare: 'BETWEEN', type: 'NUMERIC'}],
    //   tax_query: [{taxonomy: 'product_cat', field: 'slug', terms: ['mugs']}], orderby: 'meta_value_num', meta_key: 'shop_price', order: 'ASC', posts_per_page: 12, paged: 1},
    //   {metaKeys: ['shop_price'], content: false}) → {posts: [{id, title, url, excerpt, date, meta…}], found_posts, max_num_pages}.
    queryPosts: async (args = {}, o = {}) => { const r = await host({ op: 'query_posts', args, meta_keys: o.metaKeys || [], fields: o.fields || '', content: !!o.content }); if (r && r.error) throw new Error(r.error); return r; },
    getOption: async (name) => { const r = await host({ op: 'get_option', name }); return r && r.value; },
    updateOption: async (name, value) => host({ op: 'update_option', name, value }),
    deleteOption: async (name) => host({ op: 'delete_option', name }),
    // Object cache (Redis/Valkey/Memcached when the site has one, else memory): JSON values up to
    // 1 MB, ttl in seconds (0 or over 30 days: 30 days), per plugin and group.
    //   const hits = await rp.cache.incr('hits', 1, 'stats');  await rp.cache.set('top', list, { group: 'stats', ttl: 300 });
    cache: {
      get: async (key, group = '') => { const r = await host({ op: 'cache_get', key: String(key), group }); return r && r.found ? r.value : undefined; },
      // true when stored. false when not (as wp_cache_set); a value the host refuses (over 1 MB, a
      // bad key) also writes the reason to the plugin's log.
      set: async (key, value, o = {}) => {
        const r = await host({ op: 'cache_set', key: String(key), group: o.group || '', value, ttl: o.ttl || 0 });
        if (r && r.error) await host({ op: 'log', level: 'warning', message: 'rp.cache.set(' + JSON.stringify(String(key)) + ') not stored: ' + r.error });
        return !!(r && r.ok);
      },
      delete: (key, group = '') => host({ op: 'cache_delete', key: String(key), group }),
      incr: async (key, by = 1, group = '') => { const r = await host({ op: 'cache_incr', key: String(key), group, by }); return r ? r.value : null; },
      flushGroup: (group) => host({ op: 'cache_flush_group', group }),
    },
    // One more use of `key` (per user or address: 'login:' + ip) in a window of `window` seconds:
    // {allowed, remaining, retry_after}. Answer 429 when !allowed.
    rateLimit: (key, max, window = 60) => host({ op: 'rate_limit', key: String(key), max, window }),
    // The plugin's own tables. Columns are typed (int, float, bool, string, text, datetime, json),
    // `id` is added; values are always bound, never SQL. Index the columns you filter or sort by.
    //   await rp.db.createTable('orders', { status: 'string', total: 'float', data: 'json' }, ['status']);
    //   await rp.db.insert('orders', { status: 'paid', total: 12.5 });
    //   await rp.db.select('orders', { status: 'paid', total: { '>=': 10 } }, { orderBy: 'id', order: 'desc', limit: 20 });
    // Writes empty the page cache unless { affectsPages: false } (counters, logs).
    db: {
      createTable: (table, columns, indexes = []) => host({ op: 'db_create_table', table, columns, indexes }),
      dropTable: (table) => host({ op: 'db_drop_table', table }),
      insert: (table, row, o = {}) => host({ op: 'db_insert', table, row, affects_pages: o.affectsPages !== false }),
      update: (table, where, set, o = {}) => host({ op: 'db_update', table, where, set, affects_pages: o.affectsPages !== false }),
      delete: (table, where, o = {}) => host({ op: 'db_delete', table, where, affects_pages: o.affectsPages !== false }),
      count: (table, where = {}) => host({ op: 'db_count', table, where }),
      // All or nothing: [{op: 'db_insert', table, row}, {op: 'db_update', table, set, where, expect: 1},
      // {op: 'db_insert', table, row: {order_id: '$0.id'}}] → {results} or {error, failed_op}.
      transaction: (ops) => host({ op: 'db_transaction', ops }),
      select: (table, where = {}, o = {}) => host({ op: 'db_select', table, where, order_by: o.orderBy, order: o.order, limit: o.limit, offset: o.offset }),
    },
    // Write to the site log (Tools › Logs) under this plugin's name: level 'error', 'warning' or 'info'.
    log: (message, level = 'info') => host({ op: 'log', message: String(message), level }),
    // Email through the site (needs the "mail" permission); queued and retried in the background.
    // sendMail(to, subject, text, replyTo, {html, cc, bcc, attachments: ['invoices/7.pdf']}): attachments are
    // the plugin's private files (filePut); html adds an HTML part (text is made from it when empty).
    sendMail: async (to, subject, message, replyTo, o = {}) => { const r = await host({ op: 'mail', to: Array.isArray(to) ? to.join(',') : to, subject, message, reply_to: replyTo, html: o.html, cc: [].concat(o.cc || []).join(','), bcc: [].concat(o.bcc || []).join(','), attachments: o.attachments || [] }); if (r && r.error) throw new Error(r.error); return !!(r && r.ok); },
    // Scheduled events (wp-cron): the hook runs as an action.
    scheduleEvent: async (timestamp, recurrence, hook, args = []) => { const r = await host({ op: 'cron_schedule', timestamp: Math.floor(timestamp), recurrence, hook, args }); return !!(r && r.ok); },
    scheduleSingleEvent: async (timestamp, hook, args = []) => { const r = await host({ op: 'cron_schedule', timestamp: Math.floor(timestamp), hook, args }); return !!(r && r.ok); },
    nextScheduled: async (hook, args = []) => { const r = await host({ op: 'cron_next', hook, args }); return r && r.value; },
    clearScheduledHook: async (hook, args = null) => { const r = await host({ op: 'cron_clear', hook, args }); return (r && r.value) || 0; },
    unscheduleEvent: async (timestamp, hook, args = []) => { const r = await host({ op: 'cron_unschedule', timestamp: Math.floor(timestamp), hook, args }); return !!(r && r.ok); },
    getSchedules: async () => { const r = await host({ op: 'cron_schedules' }); return (r && r.value) || {}; },
    esc: (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#039;' }[c])),

    // A remote plugin: this service runs on the vendor's server and many sites call it (plugin.json
    // {"runtime": "http", "url": "https://plugins.acme.com/hook", "permissions": [...]}). Each site
    // that turns the plugin on sends an install (id, secret, where to call back); every call is
    // signed with that secret and checked here (unsigned, wrong or over 5 minutes old: 401).
    //   rp.serveRemote({ port: 8080, onInstall: async (install) => { if (!paid(install.site.home)) throw new Error('No licence for this site.'); } });
    // An install is accepted only after the site it names confirms it (GET <its api>/rp/v1/remote-install/<id>,
    // over https at the site's own address; o.dev: true allows http, for development), for this
    // plugin at this address: o.url, required (the `url` in your plugin.json, exactly), and
    // o.plugin (its slug; default: any).
    // or inside Express: app.post('/hook', rp.remoteHandler(o)). Installs are kept in o.store
    // ({get, set, delete} of id → record, e.g. your database) or a JSON file (o.file, default
    // rustpress-installs.json). Outside a call (a nightly sync): await rp.asSite(installId, async () => rp.getOption('blogname')).
    remoteHandler(o = {}) {
      const crypto = require('crypto');
      concurrent = true;
      const store = (remoteStore = o.store || fileInstalls(o.file || 'rustpress-installs.json'));
      const sign = (secret, ts, nonce, body) => 'v1=' + crypto.createHmac('sha256', secret).update(ts + '.' + nonce + '.' + body).digest('hex');
      const same = (a, b) => { const x = Buffer.from(String(a)), y = Buffer.from(String(b)); return x.length === y.length && crypto.timingSafeEqual(x, y); };
      const recent = new Map(); // nonces seen in the last 5 minutes: a replayed call is refused
      return (req, res) => {
        const send = (status, v) => { res.writeHead(status, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)); };
        if (req.method !== 'POST') return send(405, { error: 'POST only' });
        const chunks = []; let size = 0;
        req.on('data', (c) => { size += c.length; if (size > 10 << 20) req.destroy(); else chunks.push(c); });
        req.on('end', async () => {
          try {
            const body = Buffer.concat(chunks).toString('utf8');
            const id = String(req.headers['x-rp-install'] || '');
            const ts = Number(req.headers['x-rp-timestamp'] || 0);
            const sig = String(req.headers['x-rp-signature'] || '');
            const nonce = String(req.headers['x-rp-nonce'] || '');
            const now = Date.now() / 1000;
            if (!id || !ts || !nonce || nonce.length > 64 || Math.abs(now - ts) > 300) return send(401, { error: 'unsigned or stale call' });
            const call = JSON.parse(body || '{}');
            const fresh = call.kind === 'install' ? (call.args || [])[0] || {} : null;
            if (fresh && fresh.id !== id) return send(401, { error: 'install id mismatch' });
            const saved = fresh ? null : await store.get(id);
            const secret = fresh ? fresh.secret : saved && saved.secret;
            const seen = id + ' ' + nonce;
            if (!secret || !same(sig, sign(secret, ts, nonce, body)) || recent.has(seen)) return send(401, { error: 'bad signature' });
            // Oldest first (insertion order): stop at the first one still fresh.
            for (const [k, t] of recent) { if (now - t <= 300) break; recent.delete(k); }
            recent.set(seen, now);
            const c = call.context || {};
            if (fresh) {
              // Anyone can send an install signed with a secret of their own: ask the site it names
              // whether the install is really its own before trusting its address or licence.
              const site = c.site || {}, api = c.api || {};
              const origin = (u) => { try { const x = new URL(String(u)); return (o.dev || x.protocol === 'https:') ? x.origin : null; } catch (e) { return null; } };
              const base = origin(api.base);
              if (!base || (!o.dev && base !== origin(site.home) && base !== origin(site.url))) return send(401, { error: 'the install names an address that is not its site' });
              let proof = null;
              try {
                const r = await fetch(String(api.base).replace(/\/?$/, '/') + 'rp/v1/remote-install/' + encodeURIComponent(id), { redirect: 'error', signal: AbortSignal.timeout(10000) });
                proof = r.ok ? (await r.json()).proof : null;
              } catch (e) {}
              // The proof covers the plugin and the address the site sent the install to: an
              // install made for another vendor's plugin doesn't pass here.
              const named = String(c.plugin_url || '');
              // From your settings, never the request (its Host header is the caller's to choose).
              if (!o.url) return send(500, { error: 'set o.url (the url in plugin.json) to accept installs' });
              if (!named || named !== String(o.url) || (o.plugin && c.plugin !== o.plugin)) return send(401, { error: 'the install is for another plugin or address' });
              const want = crypto.createHmac('sha256', secret).update('rp-install-proof.' + id + '.' + c.plugin + '.' + named).digest('hex');
              if (!proof || !same(proof, want)) return send(401, { error: 'the site did not confirm this install' });
              const record = { secret, permissions: fresh.permissions || [], plugin: c.plugin, site, api, installed: Math.floor(now) };
              try { if (o.onInstall) await o.onInstall(Object.assign({ id }, record, { secret: undefined })); } catch (e) { return send(402, { error: String((e && e.message) || e) }); }
              await store.set(id, record);
              return send(200, { result: true });
            }
            if (call.kind === 'uninstall') {
              if (o.onUninstall) await o.onUninstall(Object.assign({ id }, saved));
              await store.delete(id);
              return send(200, { result: true });
            }
            // The site and where to call it come from the confirmed install, never from a call.
            send(200, await safeHandle(call, { install: { id, site: saved.site, permissions: saved.permissions }, site: Object.assign({}, c.site, saved.site), api: saved.api, plugin: saved.plugin }));
          } catch (e) {
            send(400, { error: String((e && e.message) || e) });
          }
        });
      };
    },
    serveRemote(o = {}) {
      const server = require('http').createServer(this.remoteHandler(o));
      server.listen(Number(o.port || process.env.PORT || 8080), o.host || '0.0.0.0');
      return server;
    },
    // Call a site's host operations outside a call it made (a sync, a webhook from elsewhere).
    async asSite(installId, fn) {
      const s = remoteStore && (await remoteStore.get(installId));
      if (!s) throw new Error('No such install: ' + installId);
      return als.run({ ctx: { plugin: s.plugin, site: s.site, api: s.api, install: { id: installId, site: s.site } }, metaCache: new Map(), assets: null }, fn);
    },
    install: () => R().ctx.install || null,

    run() {
      if (typeof __rp_host === 'function') {
        globalThis.__rp_handle = safeHandle; // the sandbox calls it once per request
        return;
      }
      concurrent = process.env.WP_RS_MODE === 'pipe' || process.env.WP_RS_MODE === 'http';
      if (process.env.WP_RS_MODE === 'pipe') {
        // Over stdin/stdout (hosts that refuse local connections): tagged lines, so calls running
        // at once don't mix. The plugin's own console output goes to stderr (the site log).
        const util = require('util');
        const { AsyncLocalStorage } = require('async_hooks');
        const write = process.stdout.write.bind(process.stdout);
        pipe = { als: new AsyncLocalStorage(), waiting: new Map(), next: 1, out: (s) => write(s) };
        const toLog = (...a) => process.stderr.write(util.format(...a) + '\n');
        console.log = console.info = console.debug = toLog;
        process.stdout.write = (chunk, ...rest) => process.stderr.write(chunk, ...rest);
        const rl = require('readline').createInterface({ input: process.stdin, crlfDelay: Infinity });
        rl.on('line', (line) => {
          if (line.startsWith('\x1eRPCALL ')) {
            const sp = line.indexOf(' ', 8);
            const id = line.slice(8, sp);
            const body = line.slice(sp + 1);
            pipe.als.run(id, async () => {
              const reply = await safeHandle(body);
              pipe.out('\x1eRPREPLY ' + id + ' ' + JSON.stringify(reply) + '\n');
            });
          } else if (line.startsWith('\x1eRPRES ')) {
            const sp = line.indexOf(' ', 7);
            const hid = line.slice(7, sp);
            const done = pipe.waiting.get(hid);
            if (done) {
              pipe.waiting.delete(hid);
              let v = null;
              try { v = JSON.parse(line.slice(sp + 1)); } catch (e) {}
              done(v);
            }
          }
        });
        rl.on('close', () => process.exit(0));
      } else if (process.env.WP_RS_MODE === 'http') {
        const http = require('http');
        const port = Number(process.env.PORT || 0);
        http
          .createServer((req, res) => {
            // Only the core may call: it sends the token it started this service with.
            const expect = process.env.WP_RS_CALL_TOKEN || process.env.WP_RS_TOKEN || '';
            // Bytes, not characters: a header with non-ASCII bytes but the right number of
            // characters would make timingSafeEqual throw and stop the service.
            const got = Buffer.from(String(req.headers['x-wp-rs-token'] || ''));
            const want = Buffer.from(expect);
            const crypto = require('crypto');
            if (expect && (got.length !== want.length || !crypto.timingSafeEqual(got, want))) {
              res.writeHead(403, { 'Content-Type': 'application/json' });
              res.end('{"error":"forbidden"}');
              req.resume();
              return;
            }
            let body = '';
            req.on('data', (c) => (body += c));
            req.on('end', async () => {
              const reply = await safeHandle(body);
              res.writeHead(200, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify(reply));
            });
          })
          .listen(port, '127.0.0.1');
      } else {
        let input = '';
        process.stdin.on('data', (c) => (input += c));
        process.stdin.on('end', async () => process.stdout.write('\n' + JSON.stringify(await safeHandle(input)) + '\n'));
      }
    },
  };
};
