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
import http.client as _httpclient  # private name: the SDK has its own http() function
import urllib.parse
import urllib.request

_state = {"filters": [], "shortcodes": {}, "routes": [], "post_types": [], "post_statuses": [], "page_templates": [], "taxonomies": [], "blocks": {}, "block_types": {}}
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


def register_block_type(name, render=None, title="", description="", category="", icon="", attributes=None, post_types=(), preview=True, keywords=(), supports=None):
    """A block rendered on every page view: render(attributes, content) returns HTML. With a title or
    attributes ({"title": {"type": "string", "default": ""}}, WordPress's format) it appears in the
    editor with a settings form and a live preview."""
    _state["blocks"][name] = render or (lambda attrs, content: content or "")
    if title or attributes:
        _state["block_types"][name] = {"name": name, "title": title, "description": description, "category": category, "icon": icon,
                                       "attributes": attributes or {}, "post_types": list(post_types), "preview": bool(preview), "keywords": list(keywords),
                                       "supports": supports or {}}


def block(name, **opts):
    """Decorator form of register_block_type: @block("shop/card", title="Card", attributes={...})."""
    def deco(fn):
        register_block_type(name, fn, **opts)
        return fn
    return deco


def rest_route(namespace, route, methods=("GET",), csrf=True):
    def deco(fn):
        _state["routes"].append({"namespace": namespace.strip("/"), "route": "/" + route.lstrip("/"), "methods": [m.upper() for m in methods], "cb": fn, "csrf": csrf})
        return fn
    return deco


def register_post_type(name, **args):
    _state["post_types"].append(dict({"name": name, "label": name.title() + "s", "public": True}, **args))


def register_page_template(file, label="", post_types=()):
    """A template in the editor's Template list, from your templates/ folder (pages unless post_types says otherwise)."""
    _state["page_templates"].append({"file": file, "label": label, "post_types": list(post_types)})


def register_post_status(name, label="", post_types=(), show_in_admin_all_list=True, show_in_admin_status_list=True, public=False):
    """A status for your types (never public: like drafts); names <plugin>_... or wc-..., at most 20 characters."""
    _state["post_statuses"].append({"name": name, "label": label or name, "post_types": list(post_types), "show_in_admin_all_list": bool(show_in_admin_all_list),
                                    "show_in_admin_status_list": bool(show_in_admin_status_list), "public": bool(public)})


def register_taxonomy(name, object_types, **args):
    """A taxonomy (categories for your content type): register_taxonomy("product_cat", ["product"], label="Categories", hierarchical=True)."""
    _state["taxonomies"].append(dict({"name": name, "label": name, "object_types": list(object_types) if not isinstance(object_types, str) else [object_types]}, **args))


def _menu_page(slug, title, callback, capability="manage_options", menu_title="", parent="", top_level=False, icon="", position=None, fullscreen=False, submenu_title=""):
    _state.setdefault("admin_pages", {})[slug] = {"slug": slug, "title": title, "menu_title": menu_title or title, "capability": capability, "parent": parent,
                                                  "top_level": top_level, "icon": icon, "position": position, "fullscreen": fullscreen, "submenu_title": submenu_title, "cb": callback}


def add_menu_page(slug, title, callback, capability="manage_options", **opts):
    """An admin screen: callback(req) returns HTML (req = {method, get, post}); under Plugins unless
    parent= ("options-general.php", "edit.php?post_type=product", another page's slug, "none") or top_level=True."""
    _menu_page(slug, title, callback, capability, **opts)


def add_submenu_page(parent, slug, title, callback, capability="manage_options", **opts):
    page = _state.get("admin_pages", {}).get(slug)
    if page and page["top_level"] and parent == slug:
        # WordPress's way to name a menu's first item: the top-level page stays as it is.
        page["submenu_title"] = opts.get("menu_title") or title
        if callback:
            page["cb"] = callback
        return
    _menu_page(slug, title, callback, capability, parent=parent or "none", **opts)


def add_settings_page(slug, title, sections, parent="options-general.php", capability="manage_options", description="", **opts):
    """A settings screen the core draws, checks and saves: sections=[{"id", "title", "fields": [{"key": "<plugin>_x", "label", "type"…}]}]."""
    _menu_page(slug, title, None, capability, parent=parent, **opts)
    _state["admin_pages"][slug]["sections"] = list(sections)
    _state["admin_pages"][slug]["description"] = description


def register_page(path, callback, methods=("GET",), csrf=True):
    """A public address at the site root: callback(req) returns HTML, or {"status", "body", "headers"}.
    csrf=False accepts posts from other sites carrying the visitor's cookies (a payment page posting back)."""
    _state.setdefault("pages", {})["/" + path.lstrip("/")] = {"cb": callback, "methods": [m.upper() for m in methods], "csrf": csrf}


def csrf_except_ajax(action):
    _state.setdefault("csrf_except_ajax", []).append(action)


def register_ai_tool(name, description, callback, input_schema=None, risk="ask", ability="content"):
    """A tool for the site's AI agents and MCP clients: callback(input, info) returns a string or JSON."""
    _state.setdefault("ai_tools", {})[name] = {"description": description, "input_schema": input_schema or {"type": "object", "properties": {}},
                                               "risk": risk, "ability": ability, "cb": callback}


def on_activate(callback):
    _state.setdefault("activate", []).append(callback)


def on_deactivate(callback):
    _state.setdefault("deactivate", []).append(callback)


def esc_html(s):
    return html.escape(str(s), quote=True)


_READS = re.compile(r"^(get_|query|count|cache_get|nonce_|can_|current_user|list_)")


def host(op):
    base = context.get("api", {}).get("base") or os.environ.get("WP_RS_API")
    token = context.get("api", {}).get("token") or os.environ.get("WP_RS_TOKEN")
    if not base or not token:
        return None
    # Anything but a plain read may change meta (saving a post, a query, another plugin): forget it.
    if not _READS.match(str(op.get("op", ""))):
        _Context._local.meta = {}
    url = urllib.parse.urlsplit(base.rstrip("/") + "/rp/v1/host")
    body = json.dumps(op).encode()
    rid = re.sub(r"[^A-Za-z0-9]", "", str((context.get("request") or {}).get("id") or ""))
    headers = {"Content-Type": "application/json", "Authorization": "Bearer " + token, "Connection": "keep-alive", "X-RP-Request": rid}
    # One connection per thread, kept open between core calls. Only a kept connection the core
    # had already closed is tried again (nothing ran): never a call that timed out or failed.
    for attempt in (0, 1):
        conn = getattr(_Context._local, "conn", None)
        reused = conn is not None and getattr(_Context._local, "conn_for", None) == (url.scheme, url.netloc)
        if not reused:
            cls = _httpclient.HTTPSConnection if url.scheme == "https" else _httpclient.HTTPConnection
            conn = cls(url.netloc, timeout=30)
            _Context._local.conn, _Context._local.conn_for = conn, (url.scheme, url.netloc)
        try:
            conn.request("POST", url.path, body=body, headers=headers)
            r = conn.getresponse()
            data = r.read()
            return json.loads(data) if data else None
        except (_httpclient.RemoteDisconnected, ConnectionResetError, BrokenPipeError):
            conn.close()
            _Context._local.conn = None
            if attempt or not reused:
                raise
        except (_httpclient.HTTPException, OSError):
            conn.close()
            _Context._local.conn = None
            raise
    return None


def _meta_cached(kind, obj_id, key):
    """An object's meta in one core call, kept until this call ends (as WordPress's meta cache); a
    key the bulk read leaves out (core-private, or not allowed in bulk) is read on its own."""
    cache = getattr(_Context._local, "meta", None)
    if cache is None:
        cache = _Context._local.meta = {}
    slot = cache.get((kind, obj_id))
    if slot is None:
        if len(cache) > 2000:
            cache.clear()
        r = host({"op": "get_%s_meta" % kind, "%s_id" % kind: obj_id, "key": ""})
        slot = cache[(kind, obj_id)] = {"all": r.get("value") if isinstance(r, dict) and isinstance(r.get("value"), dict) else None, "one": {}}
    if isinstance(slot["all"], dict) and key in slot["all"]:
        return slot["all"][key]
    if key not in slot["one"]:
        r = host({"op": "get_%s_meta" % kind, "%s_id" % kind: obj_id, "key": key})
        slot["one"][key] = (r or {}).get("value")
    return slot["one"][key]


def _own(kind, hook):
    return sorted([f for f in _state["filters"] if f["hook"] == hook and f["type"] == kind], key=lambda f: f["priority"])


def _elsewhere(hook):
    return hook in (context.get("hooks_elsewhere") or [])


def do_action(hook, *args):
    """Fire a hook: this plugin's own callbacks, then every other package's (other plugins, the
    core) when anyone else listens. Use it for your public extension points (prefix them with your
    slug): do_action("myshop_order_paid", order_id)."""
    hook = _hook_name(hook)
    out = ""
    for f in _own("action", hook):
        r = f["cb"](*list(args)[: f["args"]])
        out += r if isinstance(r, str) else ""
    if _elsewhere(hook):
        r = host({"op": "do_action", "hook": hook, "args": list(args), "request": request().get("id")}) or {}
        if r.get("error"):
            raise RuntimeError(r["error"])
        out += r.get("output") or ""
    return out


def apply_filters(hook, value, *args):
    """Filter a value through this plugin's callbacks, then every other package's:
    total = apply_filters("myshop_cart_total", subtotal, cart)."""
    hook = _hook_name(hook)
    for f in _own("filter", hook):
        value = f["cb"](*([value] + list(args))[: max(1, f["args"])])
    if _elsewhere(hook):
        r = host({"op": "apply_filters", "hook": hook, "value": value, "args": list(args), "request": request().get("id")}) or {}
        if r.get("error"):
            raise RuntimeError(r["error"])
        if r.get("value") is not None:
            value = r["value"]
    return value


def queue_push(hook, args=None, delay=0, attempts=3, backoff=None, timeout=0, unique="", queue=""):
    """Run hook (registered with add_action) later in a background worker, with retries: raise to
    fail it and it runs again after a growing pause (30 s, 2 min, 10 min by default). Returns the
    job id; `unique` keeps a single waiting job per key."""
    r = host({"op": "queue_push", "hook": hook, "args": list(args or []), "delay": delay, "attempts": attempts,
              "backoff": list(backoff or []), "timeout": timeout, "unique": unique, "queue": queue}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r.get("id")


def queue_cancel(job_id=0, unique=""):
    """Cancel a waiting job by id or unique key; returns how many."""
    return (host({"op": "queue_cancel", "id": job_id, "unique": unique}) or {}).get("cancelled", 0)


def public_file_put(path, data):
    """A public file (generated CSS, fonts, images; no scripts, pages or SVG): returns its address,
    which changes with the content."""
    import base64
    op = {"op": "public_file_put", "path": path}
    if isinstance(data, (bytes, bytearray)):
        op["data_base64"] = base64.b64encode(bytes(data)).decode()
    else:
        op["data"] = str(data)
    r = host(op) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r.get("url", "")


def public_file_url(path):
    """The address of a public file, or None when it doesn't exist."""
    r = host({"op": "public_file_url", "path": path}) or {}
    return r.get("url") if r.get("exists") else None


def public_file_delete(path):
    return bool((host({"op": "public_file_delete", "path": path}) or {}).get("deleted"))


def upload_get(file):
    """An uploaded file's bytes, for storage plugins (S3, R2) with the "uploads" permission: the
    relative path add_attachment lists ("2026/12/photo.jpg"), up to 10 MB. Send larger files with
    http("PUT", url, body_upload=file) instead of reading them."""
    import base64
    r = host({"op": "upload_get", "file": file}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return base64.b64decode(r.get("data_base64", ""))


def upload_info(file):
    """{size, mime, modified} of an uploaded file, or None (missing, or no "uploads" permission)."""
    r = host({"op": "upload_info", "file": file}) or {}
    return None if r.get("error") else r


def convert_image(id, quality=None, keep_original=None):
    """A media library image (JPEG/PNG) saved as WebP ("content:write"): links in posts and post
    meta follow, the old files are deleted unless keep_original. quality 1-100 (default: the
    owner's Settings › Media). → {converted, file, url, saved, posts_updated} or {converted: False, reason}."""
    op = {"op": "image_convert", "id": int(id), "format": "webp"}
    if quality is not None:
        op["quality"] = quality
    if keep_original is not None:
        op["keep_original"] = bool(keep_original)
    r = host(op) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r


def file_put(path, data):
    """Keep a private file (rp-content/plugin-files/<slug>/, never served directly): str or bytes.
    Hand it to a visitor from a page or route after your own checks:
    return {"file": "invoices/42.pdf", "download_name": "Invoice 42.pdf"} ("inline": True shows it)."""
    import base64
    op = {"op": "file_put", "path": path}
    if isinstance(data, (bytes, bytearray)):
        op["data_base64"] = base64.b64encode(bytes(data)).decode()
    else:
        op["data"] = str(data)
    r = host(op) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r.get("size", 0)


def file_get(path, binary=False):
    """A private file's contents: str, or bytes with binary=True (up to 10 MB)."""
    import base64
    r = host({"op": "file_get", "path": path, "base64": bool(binary)}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return base64.b64decode(r["data_base64"]) if binary else r.get("data", "")


def file_delete(path):
    return bool((host({"op": "file_delete", "path": path}) or {}).get("deleted"))


def realtime_publish(channel, event, data=None, app_id=""):
    """Send an event to browsers on one of the plugin's own channels ("<slug>-...",
    "private-<slug>-...", "presence-<slug>-...") of a realtime app (Settings > Realtime)."""
    r = host({"op": "realtime_publish", "app": app_id, "channel": channel, "event": event, "data": data}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r


def notify_admins(title, body="", url="", group=None):
    """A notification in the admin bell for administrators; group replaces an earlier one."""
    op = {"op": "notify", "title": title, "body": body, "url": url}
    if group is not None:
        op["group"] = group
    return not (host(op) or {}).get("error")


def file_exists(path):
    return bool((host({"op": "file_exists", "path": path}) or {}).get("value"))


def file_list(prefix=""):
    """[{path, size, modified}] of the plugin's private files under prefix."""
    r = host({"op": "file_list", "prefix": prefix}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r.get("files", [])


def is_plugin_active(slug):
    """For optional integrations: check, never assume (Requires Plugins is for hard needs)."""
    return str(slug).lower() in (context.get("active_plugins") or [])


def plugin_version(slug):
    """The installed version of another plugin, or None."""
    r = host({"op": "plugin_active", "slug": str(slug)}) or {}
    return r.get("version") if r.get("installed") else None


def api(method, path, body=None):
    r = host({"op": "rest", "method": method, "path": path, "body": body})
    return r and r.get("data")


def kses(html, mode="post"):
    """The core's HTML sanitizer, as for post content ("form" keeps form controls, "title" inline formatting)."""
    if not html or ("<" not in html and "&" not in html):
        return html or ""
    r = host({"op": "kses", "html": html, "mode": mode})
    return (r or {}).get("value", "")


def refresh_registrations():
    """Registrations built from settings: ask the core to describe the plugin again (at most every 10 seconds)."""
    r = host({"op": "refresh_registrations"})
    return bool(r and r.get("ok"))


def login_user(user_id, remember=False):
    """Sign the visitor in as a customer the plugin just made (needs "users"; never staff accounts)."""
    r = host({"op": "login_user", "request": request().get("id"), "user_id": user_id, "remember": bool(remember)})
    return bool(r and r.get("ok"))


def logout_url(redirect_to=""):
    """A sign-out link for this visitor, then on to redirect_to on this site (wp_logout_url)."""
    r = host({"op": "logout_url", "request": request().get("id"), "redirect_to": redirect_to or ""}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r.get("url", "")


def logout_user():
    """Sign the visitor out, in your own form handler after your nonce check (needs "users")."""
    r = host({"op": "logout_user", "request": request().get("id")}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return True


def send_mail(to, subject, message, reply_to=None, html=None, attachments=(), cc=(), bcc=()):
    """Send email via the site (needs the "mail" permission); queued with retries. html adds an HTML
    part; attachments are paths in the plugin's private files."""
    r = host({"op": "mail", "to": ",".join(to) if isinstance(to, (list, tuple)) else to, "subject": subject, "message": message, "reply_to": reply_to, "html": html, "attachments": list(attachments),
              "cc": ",".join(cc) if isinstance(cc, (list, tuple)) else cc, "bcc": ",".join(bcc) if isinstance(bcc, (list, tuple)) else bcc})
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


def unschedule_event(timestamp, hook, args=None):
    """Remove one scheduled run of `hook` (the timestamp next_scheduled gave)."""
    r = host({"op": "cron_unschedule", "timestamp": int(timestamp), "hook": hook, "args": list(args or [])})
    return bool(r and r.get("ok"))


def get_schedules():
    """The recurrences schedule_event accepts: {name: {interval, display}}."""
    return (host({"op": "cron_schedules"}) or {}).get("value", {})


def add_meta_box(box_id, title, post_types=("post",), fields=(), context="normal", keys=(), capability="", object="post", taxonomies=()):
    """A box of fields on the post editor that RustPress draws, checks and saves as post meta
    (field types as in the JS/PHP SDKs). Drawn-by-yourself boxes aren't available in Python."""
    _state.setdefault("meta_boxes", []).append({"id": box_id, "title": title, "post_types": list(post_types), "fields": list(fields), "context": context, "keys": list(keys), "capability": capability, "object": object, "taxonomies": list(taxonomies)})


def _meta(op, id_field, obj_id, key, value=None, **extra):
    """WordPress's meta functions: single=False on get answers every value of the key, prev_value
    on update and value on delete touch only rows holding it, unique on add only when it has none."""
    if op.startswith("get_") and key and not extra.get("all"):
        return _meta_cached(id_field[:-3], obj_id, key)
    a = {"op": op, id_field: obj_id, "key": key}
    if value is not None:
        a["value"] = value
    a.update({k: v for k, v in extra.items() if v is not None})
    r = host(a)
    if op.startswith("add_"):
        if isinstance(r, dict) and r.get("error"):
            raise RuntimeError(r["error"])
        return bool(r) and r.get("ok") is not False
    return (r or {}).get("value") if op.startswith("get_") else r


def get_user_meta(user_id, key="", single=True):
    return _meta("get_user_meta", "user_id", user_id, key, all=None if single else True)


def update_user_meta(user_id, key, value, prev_value=None):
    return _meta("update_user_meta", "user_id", user_id, key, value, prev=prev_value)


def add_user_meta(user_id, key, value, unique=False):
    return _meta("add_user_meta", "user_id", user_id, key, value, unique=bool(unique))


def get_term_meta(term_id, key="", single=True):
    return _meta("get_term_meta", "term_id", term_id, key, all=None if single else True)


def update_term_meta(term_id, key, value, prev_value=None):
    return _meta("update_term_meta", "term_id", term_id, key, value, prev=prev_value)


def add_term_meta(term_id, key, value, unique=False):
    return _meta("add_term_meta", "term_id", term_id, key, value, unique=bool(unique))


def get_comment_meta(comment_id, key="", single=True):
    return _meta("get_comment_meta", "comment_id", comment_id, key, all=None if single else True)


def update_comment_meta(comment_id, key, value, prev_value=None):
    return _meta("update_comment_meta", "comment_id", comment_id, key, value, prev=prev_value)


def add_comment_meta(comment_id, key, value, unique=False):
    return _meta("add_comment_meta", "comment_id", comment_id, key, value, unique=bool(unique))


def register_meta(post_type, key, type="string", default=None, show_in_rest=False, description="", revisions=False, object_type="post"):
    """Post meta for post_type; object_type "user", "term" or "comment" for the others (for comments,
    post_type may name a comment type such as "review")."""
    if object_type == "comment":
        post_type = post_type if post_type and post_type != "comment" else "*"
    elif object_type != "post":
        post_type = "*"
    _state.setdefault("meta", []).append({"object": object_type, "post_type": post_type or "*", "key": key, "type": type, "default": default, "show_in_rest": show_in_rest, "description": description, "revisions": bool(revisions)})


def design_tokens():
    """The active theme's colours and fonts ({colors: [{name, value, css}], fonts, variables})."""
    return host({"op": "design_tokens"}) or {}


def render_template(name, context=None):
    """Your templates/<name> as HTML (shortcodes, block renders, routes): the theme overrides it
    with templates/plugins/<your-slug>/<name>. The template sees context plus site, theme_url (.html only). Lists: one call, loop in the template."""
    r = host({"op": "render_template", "name": name, "context": context or {}}) or {}
    if r.get("error") or "html" not in r:
        raise RuntimeError(r.get("error") or "The template could not be rendered.")
    return r["html"]


def post_revisions(post_id):
    """Revisions of a post, newest first ({id, author, date, title, content, excerpt}); needs content:read."""
    return (host({"op": "revisions", "id": post_id}) or {}).get("revisions", [])


def restore_revision(revision_id):
    """Put a revision back, with meta registered with revisions=True; needs content:write."""
    r = host({"op": "restore_revision", "id": revision_id}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r.get("post_id")


def get_post_meta(post_id, key="", single=True):
    return _meta("get_post_meta", "post_id", post_id, key, all=None if single else True)


def update_post_meta(post_id, key, value, prev_value=None):
    return _meta("update_post_meta", "post_id", post_id, key, value, prev=prev_value)


def add_post_meta(post_id, key, value, unique=False):
    """False when unique and the key already has a value: "process this order once" checks."""
    return _meta("add_post_meta", "post_id", post_id, key, value, unique=bool(unique))


def delete_post_meta(post_id, key, value=None):
    return _meta("delete_post_meta", "post_id", post_id, key, value)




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
    """Stored as rp_<plugin>__<name>; only this plugin sees it. max_age: seconds (0 = session, -1 = delete)."""
    return host({"op": "set_cookie", "request": request().get("id"), "name": name, "value": str(value), "max_age": max_age,
                 "path": path, "http_only": http_only, "same_site": same_site})


def query_posts(args=None, meta_keys=(), fields="", content=False):
    """WP_Query: {"post_type": "product", "meta_query": [...], "tax_query": [...], "orderby": ..., "posts_per_page": 12}
    → {"posts": [...], "found_posts": n, "max_num_pages": n}."""
    r = host({"op": "query_posts", "args": args or {}, "meta_keys": list(meta_keys), "fields": fields, "content": content}) or {}
    if r.get("error"):
        raise RuntimeError(r["error"])
    return r


def add_dashboard_widget(widget_id, title, callback, capability="read", context="normal", priority="core"):
    """A box on the admin dashboard: callback(info) returns its HTML. context: "normal" (left
    column) or "side"; priority: "high", "core", "default" or "low". Users can hide or move it."""
    _state.setdefault("dashboard_widgets", {})[widget_id] = {"id": widget_id, "title": title, "capability": capability, "context": context, "priority": priority, "cb": callback}


def add_link_rewrite(from_path, to_path):
    """Move addresses without a filter per link: add_link_rewrite("/rpshop_attribute/brand/", "/brand/")."""
    _state.setdefault("link_rewrites", []).append({"from": from_path, "to": to_path})


def add_rewrite_rule(regex, query, after="bottom"):
    """A custom address: add_rewrite_rule(r"^events/([0-9]{4})/?$", "index.php?post_type=event&event_year=$matches[1]", "top")."""
    _state.setdefault("rewrite_rules", []).append({"regex": regex, "query": query, "after": "top" if after == "top" else "bottom"})


EP_NONE, EP_PERMALINK, EP_ATTACHMENT, EP_DATE, EP_YEAR, EP_MONTH, EP_DAY, EP_ROOT, EP_COMMENTS = 0, 1, 2, 4, 8, 16, 32, 64, 128
EP_SEARCH, EP_CATEGORIES, EP_TAGS, EP_AUTHORS, EP_PAGES, EP_ALL_ARCHIVES, EP_ALL = 256, 512, 1024, 2048, 4096, 3644, 8191


def add_rewrite_endpoint(name, places=EP_PAGES, query_var=""):
    """/my-account/orders/ and /my-account/orders/5/: add_rewrite_endpoint("orders", EP_ROOT | EP_PAGES); get_query_var("orders") is "" or "5"."""
    _state.setdefault("endpoints", []).append({"name": name, "query_var": query_var or name, "places": int(places)})


def add_query_var(name):
    _state.setdefault("query_vars", []).append(name)


def get_query_var(name, default=""):
    v = ((context.get("query") or {}).get("vars") or {}).get(name)
    return default if v is None else v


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


def http(method, url, headers=None, body=None, timeout=None, body_upload=None, response_binary=False):
    """Call another website through the site (needs the "network" permission): {status, headers, body, json}.
    body: str, bytes (sent as is) or a dict/list (sent as JSON). body_upload: a file from the
    uploads folder ("2026/12/photo.jpg", the "uploads" permission), streamed from disk (up to 120 s).
    response_binary=True: the answer's body comes back as bytes, intact."""
    import base64
    op = {"op": "http", "method": method, "url": url, "headers": headers or {}}
    if timeout:
        op["timeout"] = timeout  # else the core's: 15 s, 120 s with body_upload
    if body_upload:
        op["body_upload"] = body_upload
    elif isinstance(body, (bytes, bytearray)):
        op["body_base64"] = base64.b64encode(bytes(body)).decode()
    else:
        op["body"] = body
    if response_binary:
        op["response_base64"] = True
    r = host(op) or {}
    if response_binary and "body_base64" in r:
        r["body"] = base64.b64decode(r.pop("body_base64"))
    return r


def delete_user_meta(user_id, key, value=None):
    return _meta("delete_user_meta", "user_id", user_id, key, value)


def delete_term_meta(term_id, key, value=None):
    return _meta("delete_term_meta", "term_id", term_id, key, value)


def delete_comment_meta(comment_id, key, value=None):
    return _meta("delete_comment_meta", "comment_id", comment_id, key, value)


def add_inline_style(handle, css):
    a = _asset(handle, "", "style")
    a["inline_after"] = [css]
    a["inline_only"] = True
    _push_asset(a)


def get_role(role):
    r = host({"op": "get_role", "role": role}) or {}
    return r.get("value")


class _Cache:
    """Object cache (Redis/Valkey/Memcached when the site has one, else memory), per plugin and group."""

    def get(self, key, group=""):
        r = host({"op": "cache_get", "key": str(key), "group": group}) or {}
        return r.get("value") if r.get("found") else None

    def set(self, key, value, group="", ttl=0):
        return host({"op": "cache_set", "key": str(key), "group": group, "value": value, "ttl": ttl})

    def delete(self, key, group=""):
        return host({"op": "cache_delete", "key": str(key), "group": group})

    def incr(self, key, by=1, group=""):
        return (host({"op": "cache_incr", "key": str(key), "group": group, "by": by}) or {}).get("value")

    def flush_group(self, group):
        return host({"op": "cache_flush_group", "group": group})


class _Db:
    """The plugin's own tables: typed columns (int, float, bool, string, text, datetime, json), `id` added,
    values always bound. db.create_table("orders", {"status": "string", "total": "float"}, ["status"])."""

    def create_table(self, table, columns, indexes=()):
        return host({"op": "db_create_table", "table": table, "columns": columns, "indexes": list(indexes)})

    def drop_table(self, table):
        return host({"op": "db_drop_table", "table": table})

    def insert(self, table, row, affects_pages=True):
        return host({"op": "db_insert", "table": table, "row": row, "affects_pages": affects_pages})

    def update(self, table, where, set, affects_pages=True):
        return host({"op": "db_update", "table": table, "where": where, "set": set, "affects_pages": affects_pages})

    def delete(self, table, where, affects_pages=True):
        return host({"op": "db_delete", "table": table, "where": where, "affects_pages": affects_pages})

    def count(self, table, where=None):
        return host({"op": "db_count", "table": table, "where": where or {}})

    def transaction(self, ops):
        """All or nothing: ops as dicts ({"op": "db_update", ..., "expect": 1}); "$0.id" is the id
        operation 0 inserted. Returns {"results": [...]} or {"error", "failed_op"}."""
        return host({"op": "db_transaction", "ops": ops})

    def select(self, table, where=None, order_by=None, order=None, limit=None, offset=None):
        return host({"op": "db_select", "table": table, "where": where or {}, "order_by": order_by, "order": order, "limit": limit, "offset": offset})


cache = _Cache()


def rate_limit(key, max, window=60):
    """One more use of `key` in a window of `window` seconds: {allowed, remaining, retry_after}."""
    return host({"op": "rate_limit", "key": str(key), "max": max, "window": window}) or {}
db = _Db()


_ADMIN_NAMES = {"admin.php": "page", "edit.php": "posts", "post-new.php": "posts/new", "post.php": "post", "upload.php": "media", "edit-comments.php": "comments", "edit-tags.php": "terms", "users.php": "users", "profile.php": "profile", "themes.php": "themes", "plugins.php": "plugins", "options-general.php": "settings", "tools.php": "tools", "index.php": ""}


def admin_url(path=""):
    """An admin screen's full address: admin_url("page?page=shop-orders"), admin_url("settings").
    RustPress admin addresses have no .php (old WordPress names are converted)."""
    import re
    path = re.sub(r"^[\w-]+\.php", lambda m: _ADMIN_NAMES.get(m.group(0), m.group(0)), str(path).lstrip("/"))
    base = ((context.get("site") or {}).get("url") or "/").rstrip("/") + "/"
    return base + "rp-admin/" + path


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
            "rewrite_rules": _state.get("rewrite_rules", []), "endpoints": _state.get("endpoints", []), "link_rewrites": _state.get("link_rewrites", []), "filter_batch": True, "query_vars": _state.get("query_vars", []),
            "dashboard_widgets": [{k: v for k, v in w.items() if k != "cb"} for w in _state.get("dashboard_widgets", {}).values()],
            "admin_pages": [{k: v for k, v in p.items() if k != "cb"} for p in _state.get("admin_pages", {}).values()],
            "pages": [{"path": path, "methods": p["methods"], "csrf": p["csrf"]} for path, p in _state.get("pages", {}).items()],
            "ai_tools": [dict({k: v for k, v in t.items() if k != "cb"}, name=n) for n, t in _state.get("ai_tools", {}).items()],
            "csrf_except_ajax": _state.get("csrf_except_ajax", []),
            "routes": [{"namespace": r["namespace"], "route": r["route"], "methods": r["methods"], "csrf": r.get("csrf", True)} for r in _state["routes"]],
            "post_types": _state["post_types"], "post_statuses": _state["post_statuses"], "page_templates": _state["page_templates"], "taxonomies": _state["taxonomies"],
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
    _Context._local.meta = {}
    kind, hook, args = req.get("kind"), req.get("hook"), req.get("args") or []
    prio = req.get("priority")
    # The core calls once per priority and names it; without it, every priority.
    hs = sorted([f for f in _state["filters"] if f["hook"] == hook and (prio is None or f["priority"] == prio)], key=lambda f: f["priority"])
    if kind == "describe":
        return {"result": _describe()}
    if kind == "filter":
        value = args[0] if args else None
        for f in hs:
            if f["type"] == "filter":
                value = f["cb"](*([value] + args[1:])[: max(1, f["args"])])
        return {"result": value}
    if kind == "filter_batch":
        # The same filter over many values in one call (the links of a list).
        results = []
        for a in (args[0] if args and isinstance(args[0], list) else []):
            value = a[0] if a else None
            for f in hs:
                if f["type"] == "filter":
                    value = f["cb"](*([value] + list(a[1:]))[: max(1, f["args"])])
            results.append(value)
        return {"result": results}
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
    if kind == "admin_page":
        p = _state.get("admin_pages", {}).get(hook)
        return {"output": str(p["cb"](args[0] if args else {}))} if p and p.get("cb") else {"error": "unknown admin page"}
    if kind == "page":
        p = _state.get("pages", {}).get(hook)
        return {"result": p["cb"](args[0] if args else {})} if p else {"error": "unknown page"}
    if kind == "ai_tool":
        t = _state.get("ai_tools", {}).get(hook)
        return {"result": t["cb"](args[0] if args else {}, args[1] if len(args) > 1 else {})} if t else {"error": "unknown AI tool"}
    if kind in ("activate", "deactivate"):
        for cb in _state.get(kind, []):
            cb()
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
            # Only the core may call: it sends the token it started this service with.
            expect = os.environ.get("WP_RS_CALL_TOKEN") or os.environ.get("WP_RS_TOKEN") or ""
            if expect:
                import hmac
                if not hmac.compare_digest(expect.encode(), (self.headers.get("X-WP-RS-Token") or "").encode()):
                    self.send_response(403)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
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


# ------------------------------------------------------------------ translations
# Language packs: languages/<domain>-<locale>.json (the plugin's slug is its domain).

def get_locale():
    return (context.get("site") or {}).get("locale") or "en_US"


def is_rtl():
    return bool((context.get("site") or {}).get("rtl"))


def __(text, domain=""):
    loc = get_locale()
    if loc == "en_US":
        return text
    domain = domain or context.get("plugin") or ""
    req = (context.get("request") or {}).get("id") or ""
    cache = getattr(_Context._local, "i18n", None)
    if cache is None or cache.get("_req") != req:
        cache = _Context._local.i18n = {"_req": req}
    key = (loc, domain)
    if key not in cache:
        r = host({"op": "translations", "domain": domain}) or {}
        cache[key] = r.get("messages") or {}
    return cache[key].get(text, text)


def _n(single, plural, n, domain=""):
    return __(single if n == 1 else plural, domain)
