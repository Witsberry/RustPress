/* RustPress realtime client: this site's own WebSocket server (Pusher protocol 7), no outside
   script or service. Served at /rp-ws/client.js.
     const rt = RPRealtime('<app key>', { nonce });     // nonce (wp_rest) only for private-/presence- channels
     const off = rt.subscribe('<slug>-board-12', (event, data) => { … });
     rt.onState((s) => { … });                          // 'connecting' | 'live' | 'offline': poll while not live
*/
(function (w) {
  'use strict';
  function RPRealtime(key, opts) {
    opts = opts || {};
    var url = (opts.url || (location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host) + '/rp-ws/app/' + encodeURIComponent(key) + '?protocol=7&client=rp-js&version=1';
    var rest = opts.restRoot || '/rp-json/';
    var subs = {}, watchers = [], ws = null, socketId = null, retry = 1000, pinger = null, state = 'connecting', closed = false;
    function set(s) { if (s !== state) { state = s; watchers.forEach(function (f) { try { f(s); } catch (_) {} }); } }
    function send(o) { if (ws && ws.readyState === 1) ws.send(JSON.stringify(o)); }
    function join(ch) {
      if (!socketId) return;
      if (!/^(private|presence)-/.test(ch)) return send({ event: 'pusher:subscribe', data: { channel: ch } });
      fetch(rest + 'rp/v1/realtime/auth', { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json', 'X-RP-Nonce': opts.nonce || '' }, body: JSON.stringify({ app: key, socket_id: socketId, channel_name: ch }) })
        .then(function (r) { return r.json(); })
        .then(function (a) { if (a && a.auth) send({ event: 'pusher:subscribe', data: { channel: ch, auth: a.auth, channel_data: a.channel_data } }); })
        .catch(function () {});
    }
    function connect() {
      if (closed || !w.WebSocket) return set('offline');
      set('connecting');
      try { ws = new WebSocket(url); } catch (_) { return set('offline'); }
      ws.onmessage = function (m) {
        var f; try { f = JSON.parse(m.data); } catch (_) { return; }
        var d = f.data; if (typeof d === 'string') { try { d = JSON.parse(d); } catch (_) {} }
        if (f.event === 'pusher:connection_established') {
          socketId = d.socket_id; retry = 1000; set('live');
          clearInterval(pinger); pinger = setInterval(function () { send({ event: 'pusher:ping', data: {} }); }, 50000);
          Object.keys(subs).forEach(join);
        } else if (f.event === 'pusher:ping') {
          send({ event: 'pusher:pong', data: {} });
        } else if (f.channel && subs[f.channel] && String(f.event).indexOf('pusher') !== 0) {
          subs[f.channel].slice().forEach(function (cb) { try { cb(f.event, d); } catch (e) { console.error(e); } });
        }
      };
      // Also after a server restart (close code 4200): back in a second, then slower.
      ws.onclose = function () { socketId = null; clearInterval(pinger); set('offline'); if (!closed) { setTimeout(connect, retry); retry = Math.min(retry * 2, 30000); } };
    }
    connect();
    return {
      subscribe: function (ch, cb) {
        var first = !subs[ch];
        (subs[ch] = subs[ch] || []).push(cb);
        if (first) join(ch);
        return function () {
          subs[ch] = (subs[ch] || []).filter(function (x) { return x !== cb; });
          if (!subs[ch].length) { delete subs[ch]; send({ event: 'pusher:unsubscribe', data: { channel: ch } }); }
        };
      },
      onState: function (f) { watchers.push(f); f(state); },
      get state() { return state; },
      close: function () { closed = true; if (ws) ws.close(); }
    };
  }
  w.RPRealtime = RPRealtime;
})(window);
