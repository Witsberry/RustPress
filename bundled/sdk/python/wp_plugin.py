"""RustPress plugin SDK for Python 3 (standard library only).

    import os, sys; sys.path.insert(0, os.environ["WP_RS_SDK"] + "/python")
    import wp_plugin as wp

    @wp.filter("the_title")
    def shout(title):
        return title.upper()

    @wp.shortcode("hello")
    def hello(atts, content, tag):
        return "Hello " + atts.get("name", "world")

    wp.run()
"""
import html
import json
import os
import re
import sys
import urllib.request

_state = {"filters": [], "shortcodes": {}, "routes": [], "post_types": [], "taxonomies": [], "blocks": {}, "block_types": {}}
class _Context(dict):
    """The current request's context (query, site, api), kept per thread: when the plugin runs as
    a service several requests may be in flight, each on its own thread."""

    _local = __import__("threading").local()

    def _d(self):
        return getattr(self._local, "ctx", {})

    def get(self, k, default=None):
        return self._d().get(k, default)

    def __getitem__(self, k):
        return self._d()[k]

    def __contains__(self, k):
        return k in self._d()

    def __iter__(self):
        return iter(self._d())

    def __len__(self):
        return len(self._d())

    def keys(self):
        return self._d().keys()

    def items(self):
        return self._d().items()

    def __repr__(self):
        return repr(self._d())


context = _Context()


# RustPress names for the core hooks that carry WordPress's wp_ prefix: rp_head is wp_head.
_WP_HOOKS = {"enqueue_scripts", "body_open", "cron", "dashboard_setup", "footer", "generate_attachment_metadata", "get_attachment_url", "handle_upload_prefilter", "head", "headers", "insert_comment", "insert_post", "insert_post_data", "loaded", "login", "login_failed", "logout", "mail", "mail_failed", "mail_from", "mail_from_name", "nav_menu_objects", "set_comment_status", "sitemaps_enabled", "sitemaps_urls", "update_nav_menu"}


def _hook_name(hook):
    return "wp_" + hook[3:] if isinstance(hook, str) and hook.startswith("rp_") and hook[3:] in _WP_HOOKS else hook


def add_filter(hook, cb, priority=10, accepted_args=1, kind="filter"):
    hook = _hook_name(hook)
    _state["filters"].append({"type": kind, "hook": hook, "cb": cb, "priority": priority, "args": accepted_args})


def add_action(hook, cb, priority=10, accepted_args=1):
    add_filter(hook, cb, priority, accepted_args, "action")


def filter(hook, priority=10, accepted_args=1):
    def deco(fn):
        add_filter(hook, fn, priority, accepted_args)
        return fn
    return deco


def action(hook, priority=10, accepted_args=1):
    def deco(fn):
        add_action(hook, fn, priority, accepted_args)
        return fn
    return deco


def shortcode(tag):
    def deco(fn):
        _state["shortcodes"][tag] = fn
        return fn
    return deco


def register_block_type(name, render=None, title="", description="", category="", icon="", attributes=None, post_types=(), preview=True, keywords=()):
    """A block rendered on every page view: render(attributes, content) returns HTML. With a title or
    attributes ({"title": {"type": "string", "default": ""}}, WordPress's format) it appears in the
    editor with a settings form and a live preview."""
    _state["blocks"][name] = render or (lambda attrs, content: content or "")
    if title or attributes:
        _state["block_types"][name] = {"name": name, "title": title, "description": description, "category": category, "icon": icon,
                                       "attributes": attributes or {}, "post_types": list(post_types), "preview": bool(preview), "keywords": list(keywords)}


def block(name, **opts):
    """Decorator form of register_block_type: @block("shop/card", title="Card", attributes={...})."""
    def deco(fn):
        register_block_type(name, fn, **opts)
        return fn
    return deco


def rest_route(namespace, route, methods=("GET",)):
    def deco(fn):
        _state["routes"].append({"namespace": namespace.strip("/"), "route": "/" + route.lstrip("/"), "methods": [m.upper() for m in methods], "cb": fn})
        return fn
    return deco


def register_post_type(name, **args):
    _state["post_types"].append(dict({"name": name, "label": name.title() + "s"}, **args))


def esc_html(s):
    return html.escape(str(s), quote=True)


def host(op):
    base = context.get("api", {}).get("base") or os.environ.get("WP_RS_API")
    token = context.get("api", {}).get("token") or os.environ.get("WP_RS_TOKEN")
    if not base or not token:
        return None
    req = urllib.request.Request(base.rstrip("/") + "/rp/v1/host", data=json.dumps(op).encode(),
                                 headers={"Content-Type": "application/json", "Authorization": "Bearer " + token})
    with urllib.request.urlopen(req, timeout=10) as r:
        return json.loads(r.read())


def api(method, path, body=None):
    r = host({"op": "rest", "method": method, "path": path, "body": body})
    return r and r.get("data")


def send_mail(to, subject, message, reply_to=None):
    """Send email via the site (needs the "mail" permission); queued with retries."""
    r = host({"op": "mail", "to": ",".join(to) if isinstance(to, (list, tuple)) else to, "subject": subject, "message": message, "reply_to": reply_to})
    return bool(r and r.get("ok"))


def schedule_event(timestamp, recurrence, hook, args=None):
    """Run the action `hook` every `recurrence` (hourly, twicedaily, daily, weekly)."""
    r = host({"op": "cron_schedule", "timestamp": int(timestamp), "recurrence": recurrence, "hook": hook, "args": list(args or [])})
    return bool(r and r.get("ok"))


def schedule_single_event(timestamp, hook, args=None):
    r = host({"op": "cron_schedule", "timestamp": int(timestamp), "hook": hook, "args": list(args or [])})
    return bool(r and r.get("ok"))


def next_scheduled(hook, args=None):
    r = host({"op": "cron_next", "hook": hook, "args": list(args or [])})
    return r and r.get("value")


def log(message, level="info"):
    """Write to the site log (Tools > Logs) under this plugin's name: level "error", "warning" or "info"."""
    host({"op": "log", "message": str(message), "level": level})


def clear_scheduled_hook(hook, args=None):
    r = host({"op": "cron_clear", "hook": hook, "args": None if args is None else list(args)})
    return (r or {}).get("value", 0)


def add_meta_box(box_id, title, post_types=("post",), fields=(), context="normal", keys=(), capability="", object="post", taxonomies=()):
    """A box of fields on the post editor that RustPress draws, checks and saves as post meta
    (field types as in the JS/PHP SDKs). Drawn-by-yourself boxes aren't available in Python."""
    _state.setdefault("meta_boxes", []).append({"id": box_id, "title": title, "post_types": list(post_types), "fields": list(fields), "context": context, "keys": list(keys), "capability": capability, "object": object, "taxonomies": list(taxonomies)})


def _meta(op, id_field, obj_id, key, value=None):
    a = {"op": op, id_field: obj_id, "key": key}
    if value is not None:
        a["value"] = value
    r = host(a)
    return (r or {}).get("value") if op.startswith("get_") else r


def get_user_meta(user_id, key=""):
    return _meta("get_user_meta", "user_id", user_id, key)


def update_user_meta(user_id, key, value):
    return _meta("update_user_meta", "user_id", user_id, key, value)


def get_term_meta(term_id, key=""):
    return _meta("get_term_meta", "term_id", term_id, key)


def update_term_meta(term_id, key, value):
    return _meta("update_term_meta", "term_id", term_id, key, value)


def get_comment_meta(comment_id, key=""):
    return _meta("get_comment_meta", "comment_id", comment_id, key)


def update_comment_meta(comment_id, key, value):
    return _meta("update_comment_meta", "comment_id", comment_id, key, value)


def register_meta(post_type, key, type="string", default=None, show_in_rest=False, description=""):
    _state.setdefault("meta", []).append({"post_type": post_type or "*", "key": key, "type": type, "default": default, "show_in_rest": show_in_rest, "description": description})


def get_post_meta(post_id, key=""):
    r = host({"op": "get_post_meta", "post_id": post_id, "key": key})
    return r and r.get("value")


def update_post_meta(post_id, key, value):
    return host({"op": "update_post_meta", "post_id": post_id, "key": key, "value": value})


def delete_post_meta(post_id, key):
    return host({"op": "delete_post_meta", "post_id": post_id, "key": key})




def _asset(handle, src, kind, deps=(), version="", footer=True, strategy="", module=False, media="", where=("front",)):
    return {"handle": handle, "src": src or "", "type": kind, "deps": list(deps), "version": str(version or ""), "in_footer": footer,
            "strategy": strategy, "module": module, "media": media, "where": list(where), "inline_before": [], "inline_after": []}


def _push_asset(a):
    req = getattr(_Context._local, "assets", None)  # set while answering a request (per thread)
    (req if req is not None else _state.setdefault("assets", [])).append(a)


def enqueue_script(handle, src, **o):
    """While loading: every page of `where`; inside a hook (rp_enqueue_scripts…): that page only."""
    _push_asset(_asset(handle, src, "script", **o))


def enqueue_style(handle, src, **o):
    _push_asset(_asset(handle, src, "style", **o))


def add_inline_script(handle, code, position="after"):
    a = _asset(handle, "", "script")
    a["inline_before" if position == "before" else "inline_after"].append(str(code))
    _push_asset(a)


def localize_script(handle, name, data):
    safe = re.sub(r"[^A-Za-z0-9_$]", "", name)
    add_inline_script(handle, "var %s = %s;" % (safe, json.dumps(data).replace("<", "\\u003c")), "before")


def request():
    """The visitor's request: method, path, get, cookies (this plugin's own), ip, user_agent, referer, https."""
    return context.get("request") or {}


def get_cookie(name):
    return (request().get("cookies") or {}).get(name)


def set_cookie(name, value, max_age=0, path="/", http_only=True, same_site="Lax"):
    """Stored as rp_<plugin>_<name>; only this plugin sees it. max_age: seconds (0 = session, -1 = delete)."""
    return host({"op": "set_cookie", "request": request().get("id"), "name": name, "value": str(value), "max_age": max_age,
                 "path": path, "http_only": http_only, "same_site": same_site})


def query_posts(args=None, meta_keys=(), fields="", content=False):
    """WP_Query: {"post_type": "product", "meta_query": [...], "tax_query": [...], "orderby": ..., "posts_per_page": 12}
    → {"posts": [...], "found_posts": n, "max_num_pages": n}."""
    r = host({"op": "query_posts", "args": args or {}, "meta_keys": list(meta_keys), "fields": fields, "content": content}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r


def add_dashboard_widget(widget_id, title, callback, capability="read"):
    """A box on the admin dashboard: callback(info) returns its HTML."""
    _state.setdefault("dashboard_widgets", {})[widget_id] = {"id": widget_id, "title": title, "capability": capability, "cb": callback}


def add_rewrite_rule(regex, query, after="bottom"):
    """A custom address: add_rewrite_rule(r"^events/([0-9]{4})/?$", "index.php?post_type=event&event_year=$matches[1]", "top")."""
    _state.setdefault("rewrite_rules", []).append({"regex": regex, "query": query, "after": "top" if after == "top" else "bottom"})


def add_query_var(name):
    _state.setdefault("query_vars", []).append(name)


def get_query_var(name, default=""):
    v = ((context.get("query") or {}).get("vars") or {}).get(name)
    return default if v in (None, "") else v


def create_nonce(action="-1"):
    """A nonce for your own form or AJAX call (namespaced to this plugin)."""
    r = host({"op": "nonce_create", "request": request().get("id"), "action": str(action)}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r.get("nonce", "")


def verify_nonce(nonce, action="-1"):
    if not nonce:
        return False
    r = host({"op": "nonce_verify", "request": request().get("id"), "action": str(action), "nonce": str(nonce)}) or {}
    return bool(r.get("valid"))


def redirect(url, status=302, safe=False):
    """Send the visitor elsewhere when this request ends (safe=True: only on this site)."""
    return host({"op": "redirect", "request": request().get("id"), "url": str(url), "status": status, "safe": safe})


def add_role(role, name, capabilities=("read",)):
    """Needs the "users" permission (site-wide capabilities also "site")."""
    return host({"op": "add_role", "role": role, "name": name, "capabilities": list(capabilities)})


def remove_role(role):
    return host({"op": "remove_role", "role": role})


def add_cap(role, cap):
    return host({"op": "add_cap", "role": role, "cap": cap})


def remove_cap(role, cap):
    return host({"op": "remove_cap", "role": role, "cap": cap})


def get_roles():
    r = host({"op": "get_roles"})
    return (r or {}).get("value") or {}


def current_user_can(cap, object_id=0):
    uid = (context.get("user") or {}).get("id") or 0
    r = host({"op": "user_can", "user_id": uid, "cap": cap, "object_id": object_id})
    return bool((r or {}).get("value"))


def set_user_role(user_id, role):
    return host({"op": "set_user_role", "user_id": user_id, "role": role})


def http(method, url, headers=None, body=None, timeout=15):
    """Call another website through the site (needs the "network" permission): {status, headers, body, json}."""
    return host({"op": "http", "method": method, "url": url, "headers": headers or {}, "body": body, "timeout": timeout})


def get_option(name):
    r = host({"op": "get_option", "name": name})
    return r and r.get("value")


def update_option(name, value):
    r = host({"op": "update_option", "name": name, "value": value if isinstance(value, str) else json.dumps(value)})
    return bool(r and r.get("ok"))


def delete_option(name):
    r = host({"op": "delete_option", "name": name})
    return bool(r and r.get("ok"))


def _describe():
    decl = lambda t: [{"hook": f["hook"], "priority": f["priority"], "accepted_args": f["args"]} for f in _state["filters"] if f["type"] == t]
    return {"filters": decl("filter"), "actions": decl("action"), "shortcodes": list(_state["shortcodes"]),
            "blocks": [n for n in _state["blocks"] if n not in _state["block_types"]], "block_types": list(_state["block_types"].values()),
            "rewrite_rules": _state.get("rewrite_rules", []), "query_vars": _state.get("query_vars", []),
            "dashboard_widgets": [{k: v for k, v in w.items() if k != "cb"} for w in _state.get("dashboard_widgets", {}).values()],
            "routes": [{"namespace": r["namespace"], "route": r["route"], "methods": r["methods"]} for r in _state["routes"]],
            "post_types": _state["post_types"], "taxonomies": _state["taxonomies"],
            "meta_boxes": _state.get("meta_boxes", []), "meta": _state.get("meta", []), "assets": _state.get("assets", [])}


def handle(req):
    _Context._local.assets = None if req.get("kind") == "describe" else []
    try:
        reply = _handle(req)
    finally:
        assets, _Context._local.assets = _Context._local.assets, None
    if assets and isinstance(reply, dict):
        reply["assets"] = assets
    return reply


def _handle(req):
    _Context._local.ctx = req.get("context") or {}
    kind, hook, args = req.get("kind"), req.get("hook"), req.get("args") or []
    hs = sorted([f for f in _state["filters"] if f["hook"] == hook], key=lambda f: f["priority"])
    if kind == "describe":
        return {"result": _describe()}
    if kind == "filter":
        value = args[0] if args else None
        for f in hs:
            if f["type"] == "filter":
                value = f["cb"](*([value] + args[1:])[: max(1, f["args"])])
        return {"result": value}
    if kind == "action":
        out = ""
        for f in hs:
            if f["type"] == "action":
                r = f["cb"](*args[: f["args"]])
                out += r if isinstance(r, str) else ""
        return {"output": out}
    if kind == "shortcode":
        cb = _state["shortcodes"].get(hook)
        return {"result": str(cb(args[0] or {}, args[1] if len(args) > 1 else None, hook))} if cb else {"error": "unknown shortcode"}
    if kind == "dashboard_widget":
        w = _state.get("dashboard_widgets", {}).get(hook)
        return {"output": str(w["cb"](args[0] if args else {}))} if w else {"error": "unknown dashboard widget"}
    if kind == "block":
        cb = _state["blocks"].get(hook)
        return {"result": str(cb(args[0] if args and isinstance(args[0], dict) else {}, args[1] if len(args) > 1 else ""))} if cb else {"error": "unknown block"}
    if kind == "rest":
        r = args[0] if args else {}
        for route in _state["routes"]:
            pattern = "^/" + route["namespace"] + re.sub(r"\{(\w+)\}", r"(?P<\1>[^/]+)", route["route"]) + "$"
            m = re.match(pattern, r.get("route", ""))
            if m and r.get("method", "GET").upper() in route["methods"]:
                params = dict(r.get("params") or {}, **m.groupdict())
                return {"result": {"status": 200, "data": route["cb"](dict(r, params=params))}}
        return {"result": {"status": 404, "data": {"code": "rest_no_route"}}}
    if kind in ("activate", "deactivate"):
        return {"result": True}
    return {"error": "unknown request kind %s" % kind}


def run():
    if os.environ.get("WP_RS_MODE") == "http":
        _serve(int(os.environ.get("PORT") or 0))
        return
    try:
        reply = handle(json.loads(sys.stdin.read() or '{"kind":"describe"}'))
    except Exception as e:  # noqa: BLE001 - every failure becomes a reply
        reply = {"error": "%s: %s" % (type(e).__name__, e)}
    sys.stdout.write("\n" + json.dumps(reply) + "\n")


def _serve(port):
    """Answer the core over HTTP on 127.0.0.1 while the site runs (no new Python per call)."""
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            n = int(self.headers.get("Content-Length") or 0)
            try:
                reply = handle(json.loads(self.rfile.read(n) or b'{"kind":"describe"}'))
            except Exception as e:  # noqa: BLE001 - every failure becomes a reply
                reply = {"error": "%s: %s" % (type(e).__name__, e)}
            body = json.dumps(reply).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):  # requests aren't news; errors still go to stderr
            pass

    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.daemon_threads = True
    server.serve_forever()
