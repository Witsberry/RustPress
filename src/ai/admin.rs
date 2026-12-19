//! Admin screens: AI › Chat, AI › Agents (providers, agents, limits) and AI › Changes.

use crate::admin::{die_forbidden, expired, notice, page, Screen};
use crate::ai::{self, changes, providers, workspace, ABILITIES, PROVIDER_KINDS};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};
use serde_json::{json, Value};

const CSS: &str = r#"
.rp-ai [hidden]{display:none!important}
.rp-ai{--ai-line:var(--rp-border);--ai-soft:var(--rp-surface-2);--ai-ink:var(--rp-text-strong);--ai-muted:var(--rp-text-muted);--ai-accent:var(--rp-accent)}
.rp-ai .cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(260px,1fr));gap:12px;margin:12px 0 24px}
.rp-ai .card{background:var(--rp-surface);border:1px solid var(--ai-line);border-radius:var(--rp-radius);padding:14px 16px;display:flex;flex-direction:column;gap:6px}
.rp-ai .card h3{margin:0;font-size:15px}.rp-ai .card p{margin:0;color:var(--ai-muted)}
.rp-ai .card .row{display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin-top:auto;padding-top:8px}
.rp-ai .chip{display:inline-block;background:var(--ai-soft);border:1px solid var(--ai-line);border-radius:999px;padding:0 8px;font-size:12px;line-height:20px}
.rp-ai .chip.ok{background:var(--rp-success-tint);border-color:var(--rp-success-border);color:var(--rp-success)}.rp-ai .chip.warn{background:var(--rp-warning-tint);border-color:var(--rp-warning-border);color:var(--rp-warning)}.rp-ai .chip.bad{background:var(--rp-error-tint);border-color:var(--rp-error-border);color:var(--rp-error)}
.rp-ai .panel{background:var(--rp-surface);border:1px solid var(--ai-line);border-radius:var(--rp-radius);padding:16px;margin:0 0 20px;max-width:900px}
.rp-ai .panel h2{margin-top:0;font-size:16px}
.rp-ai label.f{display:block;margin:0 0 12px}.rp-ai label.f>span{display:block;font-weight:600;margin-bottom:4px}
.rp-ai input[type=text],.rp-ai input[type=password],.rp-ai input[type=number],.rp-ai select,.rp-ai textarea{width:100%;max-width:560px;padding:6px 8px;border:1px solid var(--rp-field-border);border-radius:4px;font:inherit}
.rp-ai textarea{max-width:100%;min-height:90px}
.rp-ai .grid2{display:grid;grid-template-columns:1fr 1fr;gap:0 16px}
.rp-ai .abilities{display:grid;gap:8px}.rp-ai .abilities label{display:flex;gap:8px;align-items:flex-start}.rp-ai .abilities small{display:block;color:var(--ai-muted)}
.rp-ai .empty{text-align:center;padding:32px 16px;background:var(--rp-surface);border:1px dashed var(--rp-border-strong);border-radius:var(--rp-radius);max-width:900px}
.rp-ai .empty h2{margin-top:0}
.rp-ai .quick{display:flex;gap:10px;justify-content:center;flex-wrap:wrap;margin-top:12px}
.rp-ai pre.diff{background:#1e1e1e;color:#d4d4d4;padding:12px;border-radius:var(--rp-radius);overflow:auto;max-height:480px;font-size:12px;line-height:1.5;white-space:pre}
.rp-ai pre.diff .a{color:#7ee787}.rp-ai pre.diff .d{color:#ff8b8b}.rp-ai pre.diff .h{color:#79c0ff;font-weight:600}
.rp-ai table.list{border-collapse:collapse;width:100%;max-width:1100px;background:var(--rp-surface);border:1px solid var(--ai-line)}
.rp-ai table.list td,.rp-ai table.list th{padding:8px 10px;border-bottom:1px solid var(--rp-border);text-align:left;vertical-align:top}
@media(max-width:782px){.rp-ai .grid2{grid-template-columns:1fr}.rp-ai table.list thead{display:none}.rp-ai table.list tr{display:flex;flex-wrap:wrap;align-items:center;gap:6px 12px;padding:10px;border-bottom:1px solid var(--rp-border)}.rp-ai table.list td{display:block;padding:0;border:0}.rp-ai table.list td:first-child{flex-basis:100%}}
/* chat */
.rp-chat{display:grid;grid-template-columns:260px 1fr;gap:0;height:calc(100dvh - 150px);min-height:0;background:var(--rp-surface);border:1px solid var(--ai-line);border-radius:var(--rp-radius);overflow:hidden}
.rp-chat aside{border-right:1px solid var(--ai-line);display:flex;flex-direction:column;min-height:0;background:var(--rp-surface-2)}
.rp-chat aside .new{padding:12px;border-bottom:1px solid var(--ai-line);display:grid;gap:8px}
.rp-chat aside ul{list-style:none;margin:0;padding:6px;overflow:auto;flex:1}
.rp-chat aside li>div{display:flex;align-items:stretch;border-radius:var(--rp-radius)}
.rp-chat aside li>div:hover,.rp-chat aside li>div.row-cur{background:var(--rp-accent-tint)}
.rp-chat aside li a{flex:1;min-width:0;display:block;padding:7px 8px 7px 2px;color:var(--ai-ink);text-decoration:none;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.rp-chat aside ul ul{list-style:none;margin:0 0 2px 13px;padding:0 0 0 6px;border-left:1px solid var(--ai-line)}
.rp-chat aside .tog,.rp-chat aside .tog-sp{flex:none;width:22px;border:0;background:none;cursor:pointer;color:var(--ai-muted);font-size:11px;padding:0}
.rp-chat aside .tog:hover{color:var(--ai-ink)}
.rp-chat aside .live{display:inline-block;width:7px;height:7px;border-radius:50%;background:var(--rp-success-border);margin-right:6px;vertical-align:1px;animation:rpblink 1.2s steps(2) infinite}
.rp-chat aside li.d1 a,.rp-chat aside li.d2 a,.rp-chat aside li.d3 a{font-size:12.5px}
.rp-chat aside li small{display:block;color:var(--ai-muted);font-size:11px}
.rp-chat aside li a .t{display:flex;align-items:center;gap:6px}.rp-chat aside li a .t>span{overflow:hidden;text-overflow:ellipsis}
.rp-chat aside li.unread>div>a .t>span{font-weight:600}
.rp-chat aside .badge{flex:none;margin-left:auto;min-width:18px;height:18px;box-sizing:border-box;padding:0 5px;border-radius:9px;background:var(--rp-accent);color:var(--rp-text-on-accent);font-size:11px;line-height:18px;text-align:center;font-weight:600}
.rp-chat aside .badge.ask{background:var(--rp-warning-tint);color:var(--rp-warning);border:1px solid var(--rp-warning-border);line-height:16px}.rp-chat aside .badge.sub{background:none;color:var(--rp-accent);border:1px solid var(--rp-accent);line-height:16px}
.rp-chat main{display:flex;flex-direction:column;min-height:0;min-width:0}
.rp-chat header{padding:10px 16px;border-bottom:1px solid var(--ai-line);display:flex;align-items:center;gap:10px;justify-content:space-between}
.rp-chat header b{font-size:14px}
.rp-chat .log{flex:1;overflow:auto;padding:16px;display:flex;flex-direction:column;gap:10px;background:var(--rp-canvas)}
.rp-chat .msg{max-width:min(760px,92%);padding:10px 14px;border-radius:var(--rp-radius);line-height:1.55;font-size:14px;overflow-wrap:anywhere}
.rp-chat .msg.user{align-self:flex-end;background:var(--rp-accent-tint);color:var(--rp-text-strong);border:1px solid var(--rp-accent-border);border-bottom-right-radius:4px;white-space:pre-wrap}
.rp-chat .msg.assistant{align-self:flex-start;background:var(--rp-surface);border:1px solid var(--ai-line);border-bottom-left-radius:4px}
.rp-chat .msg.assistant p{margin:.3em 0}.rp-chat .msg.assistant pre{background:var(--rp-canvas);padding:8px;border-radius:var(--rp-radius);overflow:auto}
.rp-chat .msg.assistant code{background:var(--rp-hover);padding:1px 4px;border-radius:3px}
.rp-chat .step{align-self:flex-start;font-size:12px;color:var(--ai-muted);display:flex;gap:6px;align-items:center;max-width:92%}
.rp-chat .step code{background:var(--rp-surface);border:1px solid var(--ai-line);border-radius:4px;padding:1px 6px;color:var(--ai-ink)}
.rp-chat .step .st{width:8px;height:8px;border-radius:50%;background:var(--rp-border-strong);flex:none}.rp-chat .step .st.ok{background:var(--rp-success-border)}.rp-chat .step .st.err{background:var(--rp-error-border)}
.rp-chat .step details{display:inline}.rp-chat .step details pre{white-space:pre-wrap;max-height:200px;overflow:auto;background:var(--rp-surface);border:1px solid var(--ai-line);padding:6px;border-radius:4px;max-width:640px}
.rp-chat .notice-line{align-self:center;font-size:12px;color:var(--ai-muted);background:var(--rp-surface);border:1px solid var(--ai-line);border-radius:999px;padding:3px 12px}
.rp-chat .notice-line.err{color:var(--rp-error);border-color:var(--rp-error-border);background:var(--rp-error-tint)}
.rp-chat .change{align-self:flex-start;background:var(--rp-warning-tint);border:1px solid var(--rp-warning-border);border-radius:var(--rp-radius);padding:12px 14px;max-width:min(760px,92%);display:grid;gap:8px}
.rp-chat .change .t{font-weight:600}.rp-chat .change .row{display:flex;gap:8px;flex-wrap:wrap;align-items:center}
.rp-chat form.composer{border-top:1px solid var(--ai-line);padding:10px;display:flex;flex-direction:column;align-items:stretch;background:var(--rp-surface)}
.rp-chat form.composer textarea{flex:1;min-height:44px;max-height:200px;resize:vertical;padding:10px;border:1px solid var(--rp-field-border);border-radius:var(--rp-radius);font:14px/1.4 inherit}
.rp-chat .draft .caret{animation:rpblink 1s steps(2) infinite;color:var(--rp-accent)}@keyframes rpblink{50%{opacity:0}}
.rp-chat .log>*{flex-shrink:0}
.rp-chat .rp-code{border-radius:var(--rp-radius);font-size:12.5px;max-height:480px;overflow:auto;margin:.4em 0}
.rp-chat .rp-file{align-self:flex-start;max-width:min(860px,96%);width:100%;background:#1e1e1e;border-radius:var(--rp-radius);overflow:hidden;color:#d4d4d4}
.rp-chat .rp-file summary{cursor:pointer;padding:8px 12px;font-size:12.5px;color:#e8e8e8;font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
.rp-chat .rp-file .plus,.rp-modal .plus{color:#4ec9b0}.rp-chat .rp-file .minus{color:#f48771}
.rp-diff{margin:0;padding:6px 0 !important;font:12.5px/1.55 ui-monospace,SFMono-Regular,Menlo,monospace;max-height:520px;overflow:auto;background:#1e1e1e;color:#d4d4d4;border-radius:0 0 8px 8px;white-space:pre}
.rp-modal .rp-diff{border-radius:var(--rp-radius)}
.rp-diff>span{display:block;padding:0 12px 0 4px;min-width:max-content}
.rp-diff i{display:inline-block;width:18px;font-style:normal;opacity:.6;user-select:none}
.rp-diff .da{background:rgba(46,160,67,.22)}.rp-diff .da i{color:#4ec9b0;opacity:1}
.rp-diff .dd{background:rgba(248,81,73,.22)}.rp-diff .dd i{color:#f48771;opacity:1}
.rp-diff>.dh{color:#9cdcfe;font-weight:600;background:#252526;padding:4px 12px}.rp-diff .dm{color:#808080;background:#252526}
.rp-chat .typing{align-self:flex-start;color:var(--ai-muted);font-size:13px;display:flex;gap:8px;align-items:center;max-width:92%;background:var(--rp-surface);border:1px solid var(--ai-line);border-radius:999px;padding:5px 12px}
.rp-chat .typing .act{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--ai-ink)}.rp-chat .typing .secs{flex:none}
.rp-chat .typing .spin{width:12px;height:12px;border:2px solid var(--rp-border-strong);border-top-color:var(--rp-accent);border-radius:50%;animation:rpspin .8s linear infinite;flex:none}@keyframes rpspin{to{transform:rotate(360deg)}}
.rp-chat .welcome{margin:auto;text-align:center;color:var(--ai-muted);max-width:460px}
.rp-chat .welcome h2{color:var(--ai-ink)}
.rp-chat .sugg{display:flex;flex-wrap:wrap;gap:8px;justify-content:center;margin-top:12px}
.rp-chat .sugg button{border:1px solid var(--ai-line);background:var(--rp-surface);border-radius:999px;padding:6px 12px;cursor:pointer;font:inherit}
.rp-modal{position:fixed;inset:0;background:rgba(0,0,0,.45);display:flex;align-items:center;justify-content:center;z-index:100000;padding:16px}
.rp-modal>div{background:var(--rp-surface);border-radius:var(--rp-radius);max-width:980px;width:100%;max-height:90vh;overflow:auto;padding:18px}
.rp-chats-toggle{display:none!important}
/* composer: attach, grow-as-you-type text, send; drop files anywhere on the chat */
.rp-chat form.composer{border-top:0;padding:8px 12px calc(10px + env(safe-area-inset-bottom));background:var(--rp-surface)}
.rp-chat .cbox{flex:1;display:flex;align-items:flex-end;gap:6px;border:1px solid var(--rp-border-strong);border-radius:var(--rp-radius);padding:6px;background:var(--rp-surface);transition:border-color .15s,box-shadow .15s}
.rp-chat .cbox:focus-within{border-color:var(--rp-accent);box-shadow:0 0 0 1px var(--rp-accent)}
.rp-chat .rp-cbar{display:flex;justify-content:flex-end}
.rp-chat .rp-model{width:auto;max-width:min(16em,70%);margin:0 2px 6px;border:1px solid var(--ai-line);background:var(--rp-surface-2);border-radius:999px;font-size:12px;line-height:1.2;min-height:26px;height:26px;padding:0 24px 0 10px;color:var(--rp-text-muted);background-position:right 6px top 55%;background-size:12px;cursor:pointer;box-shadow:none}
.rp-chat .rp-model:hover,.rp-chat .rp-model:focus{color:var(--rp-text-strong);border-color:var(--rp-accent)}
.rp-chat .rp-mdl{margin-top:6px;font-size:11px;color:var(--rp-text-muted)}
.rp-chat form.composer .cbox textarea{border:0;box-shadow:none;outline:0;resize:none;min-height:24px;max-height:40vh;padding:6px 4px;font:15px/1.45 inherit;background:transparent}
.rp-chat .ib{flex:none;display:inline-flex;align-items:center;justify-content:center;width:38px;height:38px;border-radius:var(--rp-radius);border:0;background:transparent;color:var(--rp-text-muted);cursor:pointer}
.rp-chat .ib:hover{background:var(--rp-hover);color:var(--rp-text-strong)}.rp-chat .ib:focus-visible{outline:2px solid var(--rp-accent)}
.rp-chat .ib.send{background:var(--rp-accent);color:var(--rp-text-on-accent)}.rp-chat .ib.send:hover{background:var(--rp-accent-hover)}.rp-chat .ib.send:disabled{background:var(--rp-border-strong);cursor:default}
.rp-chat .ib.stop{background:var(--rp-text-strong);color:var(--rp-text-on-accent)}
.rp-queue{padding:6px 12px 0;background:var(--rp-surface);display:grid;gap:4px;max-height:30vh;overflow:auto}
.rp-queue[hidden]{display:none}
.rp-qh{font-size:11.5px;color:var(--rp-text-muted);display:flex;align-items:center;gap:6px}.rp-qh::before{content:'';width:7px;height:7px;border-radius:50%;background:var(--rp-accent);animation:rpblink 1.2s steps(2) infinite}
.rp-qi{display:flex;align-items:center;gap:4px;border:1px dashed var(--rp-border-strong);border-radius:var(--rp-radius);padding:4px 4px 4px 10px;background:var(--rp-surface-2);font-size:13px;min-width:0}
.rp-qi .t{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--rp-text)}
.rp-qi .qb{flex:none;display:inline-flex;align-items:center;justify-content:center;min-width:30px;height:30px;padding:0 6px;border:0;border-radius:var(--rp-radius);background:transparent;color:var(--rp-text-muted);cursor:pointer;font:12px/1 inherit}
.rp-qi .qb:hover{background:var(--rp-hover);color:var(--rp-text-strong)}.rp-qi .qb.go{color:var(--rp-accent);font-weight:600;padding:0 10px}.rp-qi .qb.go:hover{background:var(--rp-accent-tint)}
.rp-qi .qb:disabled{opacity:.5;cursor:default}
.rp-atts{display:flex;gap:8px;flex-wrap:wrap;padding:8px 12px 0;background:var(--rp-surface)}
.rp-att{display:inline-flex;align-items:center;gap:6px;border:1px solid var(--ai-line);border-radius:var(--rp-radius);padding:4px 6px 4px 4px;background:var(--rp-surface-2);max-width:220px;font-size:12px}
.rp-att img,.rp-att .ext{width:36px;height:36px;border-radius:var(--rp-radius);object-fit:cover;flex:none;background:var(--rp-accent-tint);color:var(--rp-accent);display:inline-flex;align-items:center;justify-content:center;font:600 10px/1 ui-monospace,monospace}
.rp-att span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.rp-att button{border:0;background:none;cursor:pointer;color:var(--rp-text-muted);font-size:16px;line-height:1;padding:2px 4px}
.rp-att.up{opacity:.6}
.rp-chat main{position:relative}
.rp-drop{position:absolute;inset:0;background:var(--rp-accent-tint);border:2px dashed var(--rp-accent);border-radius:var(--rp-radius);display:none;align-items:center;justify-content:center;font-size:16px;color:var(--rp-accent);font-weight:600;z-index:4;pointer-events:none}
.rp-chat.dragging .rp-drop{display:flex}
.rp-more{text-align:center;margin:4px 0 14px}
.rp-waiting{display:flex;align-items:center;gap:10px;justify-content:space-between;margin:0 16px 8px;padding:8px 10px 8px 14px;border:1px solid var(--rp-warning-border);background:var(--rp-warning-tint);border-radius:var(--rp-radius);font-size:13px;color:var(--rp-text-strong)}
.rp-waiting[hidden]{display:none}.rp-waiting span::before{content:'';display:inline-block;width:8px;height:8px;border-radius:50%;background:var(--rp-warning-border);margin-right:8px}
@keyframes rp-pulse{50%{opacity:.3}}@media (prefers-reduced-motion:reduce){.rp-waiting span::before{animation:none}}
.rp-flash{animation:rp-flash 1.6s}@keyframes rp-flash{0%,60%{box-shadow:0 0 0 3px var(--rp-warning-border)}}
.rp-jump{position:absolute;right:18px;bottom:96px;z-index:3;border:1px solid var(--ai-line);background:var(--rp-surface);border-radius:999px;width:38px;height:38px;box-shadow:0 2px 8px rgba(0,0,0,.15);cursor:pointer;color:var(--rp-text-strong)}
/* header */
.rp-chat header{flex:none;min-height:52px;box-sizing:border-box;background:var(--rp-surface);flex-wrap:nowrap}
.rp-chat header .ttl{flex:1 1 auto}.rp-chat header .acts{flex:none}.rp-chat header .chip,.rp-tok{white-space:nowrap;flex:none}
.rp-chat .hb{display:inline-flex;align-items:center;gap:6px;height:32px;padding:0 10px;border:1px solid var(--ai-line);border-radius:var(--rp-radius);background:var(--rp-surface);color:var(--rp-text);font:13px/1 inherit;cursor:pointer;white-space:nowrap}
.rp-chat .hb:hover{border-color:var(--rp-accent);color:var(--rp-text-strong)}.rp-chat .hb:focus-visible{outline:2px solid var(--rp-accent);outline-offset:1px}
.rp-chat .hb[hidden]{display:none}.rp-chat .hb.on{color:var(--rp-accent);border-color:var(--rp-accent-border);background:var(--rp-accent-tint)}
.rp-chat #rp-del:hover{color:var(--rp-error);border-color:var(--rp-error-border)}
.rp-chat .log{overscroll-behavior:contain}
/* the chat is the page: no footer under it, no page scroll */
body:has(#rp-chat) #wpfooter{display:none}
#wpcontent:has(#rp-chat){padding-bottom:0}
.rp-chat header .acts{display:flex;gap:6px;align-items:center;flex-wrap:wrap;justify-content:flex-end}
.rp-chat header .ttl{min-width:0;display:flex;align-items:center;gap:8px}
.rp-chat header .ttl b{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rp-tok{cursor:pointer;border:1px solid var(--ai-line);background:var(--ai-soft);border-radius:999px;padding:2px 10px;font-size:12px;line-height:20px;color:var(--ai-ink)}
.rp-tok:hover{border-color:var(--rp-accent)}
.rp-usage table{border-collapse:collapse;width:100%;font-size:13px}.rp-usage th,.rp-usage td{padding:6px 8px;border-bottom:1px solid var(--rp-border);text-align:right;white-space:nowrap}.rp-usage th:first-child,.rp-usage td:first-child{text-align:left;white-space:normal}
.rp-usage .bars{display:flex;height:10px;border-radius:5px;overflow:hidden;background:var(--rp-hover);margin:6px 0 4px}.rp-usage .bars i{display:block}
.rp-usage .k{display:inline-flex;align-items:center;gap:5px;margin-right:12px;font-size:12px;color:var(--ai-muted)}.rp-usage .k i{width:10px;height:10px;border-radius:3px;display:inline-block}
.rp-usage .tiles{display:grid;grid-template-columns:repeat(auto-fit,minmax(120px,1fr));gap:8px;margin:10px 0}
.rp-usage .tile{border:1px solid var(--ai-line);border-radius:var(--rp-radius);padding:8px 10px}.rp-usage .tile b{display:block;font-size:18px;color:var(--ai-ink)}.rp-usage .tile span{font-size:12px;color:var(--ai-muted)}
/* Changes button: a calm warning tint while something waits for approval (the count says how many) */
.rp-changes.has{border-color:var(--rp-warning-border)!important;color:var(--rp-warning)!important;background:var(--rp-warning-tint)!important;font-weight:600}
.rp-scrim{display:none}
@media(max-width:782px){
 #wpcontent:has(.rp-chat){padding-left:0;padding-right:0;padding-bottom:0}
 .rp-ai:has(.rp-chat){margin:0}
 .rp-ai:has(.rp-chat)>.rp-top{padding:6px 10px 0}
 .rp-chat{grid-template-columns:1fr;height:calc(100dvh - 100px);min-height:0;border-radius:0;border-left:0;border-right:0;position:relative}
 .rp-chat aside{position:absolute;z-index:20;top:0;bottom:0;left:0;width:min(86vw,340px);transform:translateX(-102%);transition:transform .2s,box-shadow .2s;border-right:1px solid var(--ai-line)}
 .rp-chat aside.open{transform:none;box-shadow:6px 0 24px rgba(0,0,0,.2)}
 [dir=rtl] .rp-chat aside:not(.open){transform:translateX(102%)}
 .rp-chat aside li a,.rp-chat aside .tog{padding-top:10px;padding-bottom:10px}
 .rp-scrim{position:absolute;inset:0;background:rgba(0,0,0,.3);z-index:19}.rp-chat.drawer .rp-scrim{display:block}
 .rp-chats-toggle{display:inline-flex!important}
 .rp-chat header{padding:6px 8px;gap:6px;min-height:48px}
 .rp-chat header .acts{flex-wrap:nowrap}
 .rp-chat header .acts .lbl{display:none}
 .rp-chat .hb{width:36px;height:36px;padding:0;justify-content:center}
 .rp-chat #rp-readall{width:auto;padding:0 8px;font-size:12px}
 .rp-chat header .ttl b{font-size:15px}
 .rp-chat #rp-agent-name{display:none}
 .rp-tok{padding:2px 8px;font-size:11.5px}
 .rp-ai:has(.rp-chat)>.rp-top h1{font-size:20px;margin:0 0 6px!important}
 .rp-ai:has(.rp-chat)>.rp-top .button{min-height:32px;line-height:30px;padding:0 10px;font-size:13px}
 .rp-chat form.composer{padding:6px 8px calc(8px + env(safe-area-inset-bottom))}
 .rp-chat .welcome{padding:8px}
 .rp-chat .sugg button{font-size:14px;padding:8px 12px}
 .rp-chat .log{padding:12px 10px}
 .rp-chat .msg{max-width:94%;font-size:15px}
 .rp-jump{bottom:84px;right:12px}
}
@media (prefers-reduced-motion:reduce){.rp-chat aside{transition:none}}
"#;

pub fn wrap(s: &Screen, title: &str, active: &str, body: &str) -> Resp {
    page(s, title, active, &format!("<style>{CSS}</style><div class=\"wrap rp-ai\">{body}</div>"))
}

// ------------------------------------------------------------------ chat

pub fn chat(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let agents = ai::agents(app);
    if agents.is_empty() {
        let body = format!(
            "<h1>AI</h1><div class=\"empty\"><h2>Set up your first agent</h2><p>Connect Claude, OpenAI, Gemini, a local model, or the Claude Code app on this server. It takes a minute.</p><p><a class=\"button button-primary\" href=\"{}\">Set up agents</a></p></div>",
            esc_attr(&s.url("ai/agents"))
        );
        return wrap(s, "AI", "ai", &body);
    }
    let options: String = agents.iter().map(|a| format!("<option value=\"{}\">{}</option>", esc_attr(&a.id), esc_html(&a.name))).collect();
    let pending = changes::pending_count(app);
    let body = format!(
        r##"<div class="rp-top" style="display:flex;align-items:center;gap:12px;justify-content:space-between;flex-wrap:wrap"><h1 style="margin:0 0 10px">AI</h1><div><a class="button rp-changes{changes_cls}" id="rp-changes" href="{changes_url}" title="Changes waiting for your approval">Changes<span id="rp-changes-n">{pending_badge}</span></a> <a class="button" href="{agents_url}">Agents</a></div></div>
<div class="rp-chat" id="rp-chat">
 <div class="rp-scrim" id="rp-scrim"></div>
 <aside id="rp-aside" aria-label="Chats"><div class="new"><select id="rp-agent" aria-label="Agent">{options}</select><button class="button button-primary" id="rp-new" type="button">New chat</button></div><ul id="rp-convs"></ul></aside>
 <main>
  <header><div class="ttl"><button type="button" class="ib rp-chats-toggle" id="rp-chats-toggle" aria-expanded="false" aria-controls="rp-aside" title="Chats"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M4 6h16M4 12h16M4 18h10"/></svg><span class="screen-reader-text">Chats</span></button><b id="rp-title">Choose or start a chat</b> <span class="chip" id="rp-agent-name" hidden></span></div><div class="acts"><button type="button" class="rp-tok" id="rp-tokens" hidden title="Token use: input, cached and output, per model, including teammate chats"></button><button class="hb" id="rp-readall" type="button" hidden title="Mark this chat and its teammate chats as read">Mark all read</button><button class="hb" id="rp-notify" type="button" title="Get a browser notification when an agent needs you or finishes while you're on another tab"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9M10.3 21a1.9 1.9 0 0 0 3.4 0"/></svg><span class="lbl">Notify me</span></button><button class="hb" id="rp-del" type="button" hidden title="Delete this chat and its teammate chats" aria-label="Delete chat"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14"/></svg><span class="lbl">Delete</span></button></div></header>
  <div class="log" id="rp-log"><div class="welcome"><h2>What should we build?</h2><p>Agents look at your site, build in their own workspace, and ask before changing anything live. You can roll every change back.</p>
   <div class="sugg"><button type="button">Make the theme feel warmer and more modern</button><button type="button">Write a plugin that adds a reading-progress bar</button><button type="button">Draft an About page for this site</button><button type="button">Recreate the design in the screenshot I attach</button></div><p style="font-size:12px;margin-top:14px">Agents never see your secret keys, passwords or tokens. Don't paste secrets into chat; enter them in the settings screens.</p></div></div>
  <button type="button" class="rp-jump" id="rp-jump" hidden aria-label="Jump to the latest message">↓</button>
  <div class="rp-drop" aria-hidden="true">Drop files to attach</div>
  <div class="rp-waiting" id="rp-waiting" role="status" aria-live="polite" hidden><span id="rp-waiting-t"></span><button type="button" class="button button-primary" id="rp-waiting-go"></button></div>
  <div id="rp-queue" class="rp-queue" aria-label="Messages waiting to be sent" hidden></div>
  <div id="rp-atts" class="rp-atts" hidden></div>
  <form class="composer" id="rp-form"><div class="rp-cbar"><select id="rp-model" class="rp-model" aria-label="Model for this chat" hidden></select></div><div class="cbox"><button type="button" class="ib" id="rp-import-btn" title="Attach images, PDFs, text or source files, or a .zip of a site, theme or plugin (or paste / drop them)"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21.4 11.1 12.2 20.3a6 6 0 0 1-8.5-8.5l9.2-9.2a4 4 0 0 1 5.7 5.7l-9.2 9.2a2 2 0 0 1-2.8-2.8l8.5-8.5"/></svg><span class="screen-reader-text">Attach files</span></button><input type="file" id="rp-import" accept=".png,.jpg,.jpeg,.webp,.gif,.pdf,.txt,.md,.mdx,.html,.htm,.css,.scss,.sass,.less,.csv,.json,.xml,.yml,.yaml,.toml,.js,.mjs,.cjs,.jsx,.ts,.tsx,.vue,.svelte,.astro,.php,.twig,.py,.rb,.go,.rs,.zip" multiple hidden><textarea id="rp-text" placeholder="Message the agent…" rows="1" aria-label="Message"></textarea><button class="ib send" id="rp-send" title="Send (Enter)"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 19V5M5 12l7-7 7 7"/></svg><span class="screen-reader-text">Send</span></button><button class="ib stop" id="rp-stop" type="button" hidden title="Stop"><svg width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="4" width="16" height="16" rx="2" fill="currentColor"/></svg><span class="screen-reader-text">Stop</span></button></div></form>
 </main>
</div>
<style>{hljs_css}</style><script src="{hljs_url}"></script>
<div id="rp-modal" class="rp-modal" hidden><div><div style="display:flex;justify-content:space-between;align-items:center;gap:12px"><h2 id="rp-m-title" style="margin:0"></h2><button class="button" type="button" id="rp-m-close">Close</button></div><div id="rp-m-body"></div></div></div>
<script>
(function(){{
const root=(window.rpAdmin&&rpAdmin.restRoot)||'/rp-json/', nonce=(window.rpAdmin&&rpAdmin.restNonce)||'';
const api=(p,o={{}})=>fetch(root+'rp/v1/ai/'+p,Object.assign({{credentials:'same-origin',headers:Object.assign({{'X-RP-Nonce':nonce}},o.json?{{'Content-Type':'application/json'}}:{{}})}},o,o.json?{{body:JSON.stringify(o.json)}}:{{}})).then(async r=>{{const d=await r.json().catch(()=>({{}}));if(!r.ok)throw new Error(d.message||('Error '+r.status));return d;}});
const $=id=>document.getElementById(id);
const esc=t=>String(t??'').replace(/[&<>"']/g,c=>({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}})[c]);
const LANG={{php:'php',js:'javascript',mjs:'javascript',ts:'typescript',json:'json',css:'css',scss:'scss',html:'xml',htm:'xml',xml:'xml',svg:'xml',md:'markdown',py:'python',rs:'rust',toml:'ini',yml:'yaml',yaml:'yaml',sh:'bash',sql:'sql'}};
const langOf=p=>LANG[(String(p||'').split('.').pop()||'').toLowerCase()]||'';
function hl(code,lang){{try{{if(window.hljs&&lang&&hljs.getLanguage(lang))return hljs.highlight(code,{{language:lang,ignoreIllegals:true}}).value;if(window.hljs&&!lang&&code.length<20000)return hljs.highlightAuto(code).value;}}catch(_){{}}return esc(code);}}
function diffView(diff,lang){{return '<pre class="rp-diff hljs">'+String(diff||'').split('\n').map(l=>{{if(l.startsWith('=== ')||l.startsWith('--- ')){{const p=l.replace(/^(===|---) (added |changed |removed )?/,'');lang=langOf(p.split(' ')[0])||lang;return '<span class="dh">'+esc(l)+'</span>';}}if(l.startsWith('@@'))return '<span class="dm">'+esc(l)+'</span>';const k=l.startsWith('+ ')?'da':l.startsWith('- ')?'dd':'dc';const body=(k==='dc'?l.replace(/^  ?/,''):l.slice(2));return '<span class="'+k+'"><i>'+(k==='da'?'+':k==='dd'?'−':' ')+'</i>'+hl(body,lang)+'</span>';}}).join('')+'</pre>';}}
function md(t){{let h=esc(t);h=h.replace(/```([a-z0-9]*)\n?([\s\S]*?)```/g,(m,l,c)=>'<pre class="hljs rp-code"><code>'+hl(c.replace(/&lt;/g,'<').replace(/&gt;/g,'>').replace(/&quot;/g,'"').replace(/&#39;/g,"'").replace(/&amp;/g,'&'),l)+'</code></pre>');h=h.replace(/`([^`\n]+)`/g,'<code>$1</code>');h=h.replace(/\*\*([^*]+)\*\*/g,'<b>$1</b>');h=h.replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+|\/(?![\/\\])[^)\s]*)\)/g,(m,t,u)=>{{let x='';if(/^https?:/.test(u)){{try{{const hh=new URL(u.replace(/&amp;/g,'&')).host;if(hh!==location.host)x=' <small style="color:var(--rp-text-muted)">('+esc(hh)+')</small>';}}catch(_){{}}}}return '<a href="'+u+'" target="_blank" rel="noopener noreferrer">'+t+'</a>'+x;}});h=h.replace(/(^|\s)(https?:\/\/[^\s<]+)/g,(m,s,u)=>{{let t='';for(;;){{const e=/(&quot;|&#39;|&gt;|&amp;|[.,;:!?\]])$/.exec(u);if(e){{t=e[0]+t;u=u.slice(0,-e[0].length);}}else if(u.endsWith(')')&&u.split(')').length>u.split('(').length){{t=')'+t;u=u.slice(0,-1);}}else break;}}return s+'<a href="'+u+'" target="_blank" rel="noopener noreferrer">'+u+'</a>'+t;}});return h.split(/\n{{2,}}/).map(p=>p.startsWith('<pre>')?p:'<p>'+p.replace(/\n/g,'<br>')+'</p>').join('');}}
let cur=null,seq=0,timer=null,running=false;const calls={{}};
const params=new URLSearchParams(location.search);
// A prompt handed over from another screen (Tools › Logs "Ask an agent"): filled in, not sent.
window.addEventListener('DOMContentLoaded',()=>{{const p=params.get('prompt');if(p){{const t=$('rp-text');t.value=p;t.focus();history.replaceState(null,'',location.pathname+(params.get('chat')?'?chat='+encodeURIComponent(params.get('chat')):''));}}}});
// Chats nest: a teammate's chat sits under the chat that asked for it (any depth), oldest first;
// top-level chats are newest first. Groups remember whether they are open.
let openGroups={{}};try{{openGroups=JSON.parse(localStorage.getItem('rp-ai-open')||'{{}}');}}catch(_){{}}
function saveOpen(){{try{{localStorage.setItem('rp-ai-open',JSON.stringify(openGroups));}}catch(_){{}}}}
let lastList=[];
function ancestorsOf(id,byId){{const out=[];let c=byId[id];while(c&&c.parent&&byId[c.parent]){{out.push(c.parent);c=byId[c.parent];}}return out;}}
function renderList(l){{const byId={{}};l.forEach(c=>byId[c.id]=c);const kids={{}};l.forEach(c=>{{if(c.parent&&byId[c.parent])(kids[c.parent]=kids[c.parent]||[]).push(c);}});
 Object.values(kids).forEach(a=>a.sort((x,y)=>(x.created||'').localeCompare(y.created||'')));
 if(cur)ancestorsOf(cur,byId).forEach(a=>openGroups[a]=true);
 const ago=t=>esc((t||'').replace('T',' ').slice(0,16));
 // Unread: the chat open on screen counts as read; a closed group shows its teammates' total.
 const own=c=>c.id===cur?0:(c.unread||0);
 const sub=c=>(kids[c.id]||[]).reduce((n,x)=>n+own(x)+sub(x),0);
 const asks=c=>(kids[c.id]||[]).some(x=>(x.id!==cur&&x.needs_you)||asks(x));
 // Teammates: different agents in the chats under this one (one agent in several chats counts once).
 const team=c=>{{const seen=new Set();const walk=x=>(kids[x.id]||[]).forEach(y=>{{if(y.agent!==c.agent)seen.add(y.agent);walk(y);}});walk(c);return seen.size;}};
 window.rpSubUnread=id=>byId[id]?sub(byId[id])+(asks(byId[id])?1:0):0;
 const row=(c,d)=>{{const k=kids[c.id]||[];const open=!!openGroups[c.id];const live=c.running?'<span class="live" title="Working"></span>':'';
  const n=own(c),hid=open?0:sub(c),ask=c.id!==cur&&c.needs_you;
  const badge=n?'<span class="badge'+(ask?' ask':'')+'" title="'+(ask?'Waiting for your answer':n+' unread')+'">'+(ask?'?':n)+'</span>':hid?'<span class="badge sub'+(asks(c)?' ask':'')+'" title="'+hid+' unread in teammate chats">'+hid+'</span>':'';
  let h='<li class="d'+Math.min(d,3)+(n?' unread':'')+'"><div class="row-'+(c.id===cur?'cur':'x')+'">'+(k.length?'<button type="button" class="tog" data-tog="'+esc(c.id)+'" aria-expanded="'+open+'" aria-label="'+(open?'Hide':'Show')+' teammate chats">'+(open?'▾':'▸')+'</button>':'<span class="tog-sp"></span>')+'<a href="#" data-id="'+esc(c.id)+'"><span class="t">'+live+'<span>'+esc(d?c.title.replace(/^↳\s*/,''):c.title)+'</span>'+badge+'</span><small>'+esc(c.agent_name||'')+(team(c)?' · '+team(c)+' teammate'+(team(c)>1?'s':''):'')+' · '+ago(c.updated)+'</small></a></div>';
  if(k.length&&open)h+='<ul>'+k.map(x=>row(x,d+1)).join('')+'</ul>';return h+'</li>';}};
 const top=l.filter(c=>!c.parent||!byId[c.parent]).sort((a,b)=>(b.updated||'').localeCompare(a.updated||''));
 $('rp-convs').innerHTML=top.map(c=>row(c,0)).join('')||'<li style="padding:10px;color:var(--rp-text-muted)">No chats yet.</li>';$('rp-readall').hidden=!(cur&&window.rpSubUnread&&rpSubUnread(cur)>0);}}
async function loadList(){{try{{lastList=await api('conversations');renderList(lastList);}}catch(_){{}}summary();}}
// The Changes button sparkles while something waits for approval.
function setPending(n){{const b=$('rp-changes');b.classList.toggle('has',n>0);$('rp-changes-n').innerHTML=n>0?' <span class="chip warn">'+n+'</span>':'';b.title=n>0?n+' change'+(n>1?'s':'')+' waiting for your approval':'Changes';}}
async function summary(){{try{{const d=await api('summary');setPending(d.pending_changes||0);}}catch(_){{}}}}
window.rpSetPending=setPending;
// Read state lives on the server. A chat counts as read only while it is on screen in a visible tab.
let readSent=0;
function markRead(){{if(!cur||document.hidden||seq<=readSent)return;readSent=seq;const id=cur;api('conversations/'+id+'/read',{{method:'POST',json:{{seq}}}}).catch(()=>{{}});const c=lastList.find(x=>x.id===id);if(c&&(c.unread||c.needs_you)){{c.unread=0;c.needs_you=false;renderList(lastList);}}}}
document.addEventListener('visibilitychange',()=>{{if(!document.hidden){{markRead();loadList();}}}});
window.addEventListener('focus',markRead);
(function refresh(){{setTimeout(()=>{{loadList().then(refresh);}},document.hidden?30000:5000);}})();
let sink=null,older=false,first=0,pinned=true;
function add(html){{if(sink){{sink.insertAdjacentHTML('beforeend',html);return;}}const log=$('rp-log');const w=log.querySelector('.welcome');if(w)w.remove();const t=log.querySelector('.typing');log.insertAdjacentHTML('beforeend',html);if(t)log.appendChild(t);log.scrollTop=log.scrollHeight;}}
function summarize(name,a){{a=a||{{}};const k=a.path?(a.project?a.project+' ':'')+a.path:(a.project||a.slug||a.title||a.id||a.topic||a.import||'');return esc(name)+(k?' <span>'+esc(k)+'</span>':'');}}
// Browser notifications when this tab is in the background.
let unread=0;const baseTitle=document.title;
function notifyOn(){{try{{return localStorage.getItem('rp-notify')==='1'&&window.Notification&&Notification.permission==='granted';}}catch(_){{return false;}}}}
function ping(title,body){{if(!document.hidden)return;unread++;document.title='('+unread+') '+baseTitle;if(!notifyOn())return;try{{const n=new Notification(title,{{body:(body||'').slice(0,180),tag:'rp-ai-'+(cur||''),renotify:true}});n.onclick=()=>{{window.focus();n.close();}};}}catch(_){{}}}}
document.addEventListener('visibilitychange',()=>{{if(!document.hidden){{unread=0;document.title=baseTitle;}}}});
function notifyLabel(){{const b=$('rp-notify');if(!b)return;b.querySelector('.lbl').textContent=notifyOn()?'Notifications on':'Notify me';b.classList.toggle('on',notifyOn());b.setAttribute('aria-label',notifyOn()?'Notifications on':'Notify me');}}
// The chat fills the window below whatever is above it: the header and message box stay in view, only messages scroll.
function fitChat(){{const el=$('rp-chat');const ph=matchMedia('(max-width:782px)').matches;const vh=window.visualViewport?visualViewport.height:window.innerHeight;const top=el.getBoundingClientRect().top+window.scrollY;el.style.height=Math.max(ph?300:420,vh-top-(ph?0:16))+'px';}}
window.addEventListener('resize',fitChat);if(window.visualViewport)visualViewport.addEventListener('resize',fitChat);setTimeout(fitChat,0);
let live=false;
function render(e){{const d=e.data||{{}};
 if(live&&!older){{if(e.kind==='question')ping('An agent has a question',e.text);else if(e.kind==='change')ping('Approval needed',e.text);else if(e.kind==='error')ping('Agent error',e.text);}}
 if(e.kind==='user')add('<div class="msg user">'+esc(e.text)+((d.attachments||[]).length?'<div style="font-size:12px;opacity:.85;margin-top:4px">📎 '+d.attachments.map(esc).join(', ')+'</div>':'')+'</div>');
 else if(e.kind==='assistant')add('<div class="msg assistant">'+md(e.text)+(d.model?'<div class="rp-mdl" title="'+esc(d.why?'Auto chose '+d.tier+': '+d.why:'')+'">'+esc(d.model)+(d.tier?' · auto '+esc(d.tier):'')+'</div>':'')+'</div>');
 else if(e.kind==='tool_call'){{calls[d.id]=e.text;add('<div class="step" id="call-'+esc(d.id)+'"><span class="st"></span><code>'+summarize(e.text,d.args)+'</code></div>');}}
 else if(e.kind==='tool_result'){{const el=document.getElementById('call-'+d.id);if(el){{el.querySelector('.st').className='st '+(d.ok?'ok':'err');if(d.preview)el.insertAdjacentHTML('beforeend','<details><summary>'+(d.ok?'result':'error')+'</summary><pre>'+esc(d.preview)+'</pre></details>');}}}}
 else if(e.kind==='change'){{const id=d.change;const ex=document.getElementById('chg-'+id);if(ex&&older)return;if(ex){{ex.querySelector('.state').innerHTML=badge(d.status);if(d.status!=='pending')ex.querySelectorAll('[data-act]').forEach(b=>b.remove());if(d.status==='applied'&&d.rollback!==false&&!ex.querySelector('[data-rb]'))ex.querySelector('.row').insertAdjacentHTML('beforeend','<button class="button" type="button" data-rb="'+esc(id)+'">Roll back</button>');}}
  else add('<div class="change" id="chg-'+esc(id)+'"><div class="t">Needs your approval: '+esc(e.text)+'</div><div class="row"><span class="state">'+badge(d.status||'pending')+'</span>'+(d.status==='pending'||!d.status?'<button class="button button-primary" type="button" data-act="review" data-id="'+esc(id)+'">Review &amp; approve</button><button class="button" type="button" data-act="reject" data-id="'+esc(id)+'">Reject</button>':'')+'</div></div>');}}
 else if(e.kind==='question'&&(d.questions||[]).length){{const qs=d.questions.map((q,i)=>'<fieldset class="rp-q" data-q="'+esc(q.question)+'" style="border:0;padding:0;margin:0 0 10px"><legend style="font-weight:600;margin-bottom:4px">'+(i+1)+'. '+esc(q.question)+'</legend>'+((q.options||[]).length?(q.options||[]).map(o=>'<label style="display:block;margin:2px 0"><input type="radio" name="q'+e.seq+'_'+i+'" value="'+esc(o.label)+'"'+(o.recommended?' checked':'')+'> '+esc(o.label)+(o.recommended?' <span class="chip ok">recommended</span>':'')+(o.description?'<div style="color:var(--rp-text-muted);font-size:12px;margin-left:22px">'+esc(o.description)+'</div>':'')+'</label>').join('')+'<input type="text" class="rp-other" placeholder="Or your own answer" style="width:100%;margin-top:4px">':'<textarea class="rp-other" rows="2" style="width:100%"></textarea>')+'</fieldset>').join('');add('<form class="change rp-brief" data-qseq="'+e.seq+'" onsubmit="return false"><div class="t">'+esc(e.text)+'</div>'+qs+'<button type="button" class="button button-primary rp-brief-send">Send answers</button></form>');}}
 else if(e.kind==='question'){{const opts=(d.options||[]).length===0?'<div style="color:var(--rp-text-muted)">Type your answer below.</div>':(d.options||[]).map(o=>'<button type="button" class="button'+(o.recommended?' button-primary':'')+'" data-answer="'+esc(o.label)+'">'+esc(o.label)+(o.recommended?' · Recommended':'')+'</button>'+(o.description?'<div style="color:var(--rp-text-muted);font-size:12px;margin:2px 0 6px">'+esc(o.description)+'</div>':'')).join('');add('<div class="change" data-qseq="'+e.seq+'"><div class="t">'+esc(e.text)+'</div><div style="display:grid;gap:4px;justify-items:start">'+opts+'</div><div style="color:var(--rp-text-muted);font-size:12px">Or type your own answer below.</div></div>');}}
 else if(e.kind==='file')add('<details class="rp-file"><summary><b>'+esc(e.text)+'</b> <span class="plus">+'+(d.added||0)+'</span> <span class="minus">−'+(d.removed||0)+'</span></summary>'+diffView(d.diff,langOf(d.path))+'</details>');
 else if(e.kind==='delegate')add('<div class="notice-line">↳ '+esc(e.text)+': <i>'+esc((d.task||'').slice(0,120))+'</i> · <a href="?chat='+esc(d.child)+'" data-open="'+esc(d.child)+'">open</a></div>');
 else if(e.kind==='error')add('<div class="notice-line err">'+esc(e.text)+'</div>');
 else if(e.kind==='status'&&d.resume)add('<div class="change"><div class="t">'+esc(e.text)+'</div><div><button type="button" class="button button-primary" data-answer="continue">Keep going</button></div></div>');
 else if(e.kind==='status')add('<div class="notice-line">'+esc(e.text)+'</div>');}}
function badge(st){{const m={{pending:'warn',applied:'ok',rejected:'bad',failed:'bad',rolled_back:'bad'}};return '<span class="chip '+(m[st]||'')+'">'+esc((st||'pending').replace('_',' '))+'</span>';}}
function showDraft(t){{const log=$('rp-log');let d=log.querySelector('.draft');if(!t){{if(d)d.remove();return;}}if(!d){{add('<div class="msg assistant draft"></div>');d=log.querySelector('.draft');}}d.innerHTML=md(t)+'<span class="caret">▍</span>';log.scrollTop=log.scrollHeight;}}
let runStart=0;
function setRunning(r,act){{if(r&&!running)runStart=Date.now();running=r;$('rp-stop').hidden=!r;const sb=$('rp-send');sb.title=r?'Queue (Enter) · Send now (Ctrl+Enter)':'Send (Enter)';sb.classList.toggle('queue',r);const log=$('rp-log');let t=log.querySelector('.typing');if(r&&!t){{log.insertAdjacentHTML('beforeend','<div class="typing"><span class="spin"></span><span class="act"></span><span class="secs"></span></div>');t=log.querySelector('.typing');}}if(!r&&t)t.remove();if(r&&t){{if(act!==undefined)t.querySelector('.act').textContent=act||'Starting…';t.querySelector('.secs').textContent=' · '+Math.round((Date.now()-runStart)/1000)+'s';}}}}
let wasRunning=false,usageData=null;
const fmtN=n=>{{n=Number(n||0);return n>=1e6?(n/1e6).toFixed(n>=1e7?0:1)+'M':n>=1e3?(n/1e3).toFixed(n>=1e4?0:1)+'k':String(n);}};
async function usage(){{if(!cur)return;try{{const u=await api('conversations/'+cur+'/usage');usageData=u;const t=$('rp-tokens');t.hidden=!u.total;t.textContent=fmtN(u.total)+' tokens'+(u.chats>1?' · '+u.chats+' chats':'');}}catch(_){{}}}}
function usageView(u){{const tot=Math.max(1,u.input+u.cached+u.output);const pct=x=>(100*x/tot).toFixed(1)+'%';
 const rows=Object.entries(u.models||{{}}).sort((a,b)=>b[1].total-a[1].total).map(([m,x])=>'<tr><td><code>'+esc(m)+'</code></td><td>'+fmtN(x.input)+'</td><td>'+fmtN(x.cached)+'</td><td>'+fmtN(x.output)+'</td><td><b>'+fmtN(x.total)+'</b></td><td>'+(x.calls||0)+(x.auto_calls?' <small>('+x.auto_calls+' auto)</small>':'')+'</td></tr>').join('');
 const chats=(u.by_chat||[]).filter(c=>c.tokens>0).sort((a,b)=>b.tokens-a.tokens).map(c=>'<tr><td>'+esc(String(c.title||'').replace(/^↳\s*/,''))+' <small style="color:var(--rp-text-muted)">'+esc(c.agent_name||'')+'</small></td><td colspan="5"><b>'+fmtN(c.tokens)+'</b></td></tr>').join('');
 return '<div class="rp-usage"><div class="tiles"><div class="tile"><b>'+fmtN(u.total)+'</b><span>tokens in total</span></div><div class="tile"><b>'+fmtN(u.input)+'</b><span>input (full price)</span></div><div class="tile"><b>'+fmtN(u.cached)+'</b><span>cached input (about a tenth of the price)</span></div><div class="tile"><b>'+fmtN(u.output)+'</b><span>output (the priciest)</span></div></div>'
 +'<div class="bars" role="img" aria-label="Share of input, cached and output tokens"><i style="width:'+pct(u.input)+';background:#2271b1"></i><i style="width:'+pct(u.cached)+';background:#72aee6"></i><i style="width:'+pct(u.output)+';background:#dba617"></i></div><span class="k"><i style="background:#2271b1"></i>input</span><span class="k"><i style="background:#72aee6"></i>cached</span><span class="k"><i style="background:#dba617"></i>output</span>'
 +'<h3>By model</h3><div style="overflow-x:auto"><table><thead><tr><th>Model</th><th>Input</th><th>Cached</th><th>Output</th><th>Total</th><th>Calls</th></tr></thead><tbody>'+(rows||'<tr><td colspan="6">No breakdown yet.</td></tr>')+'</tbody></table></div>'
 +(u.chats>1?'<h3>By chat ('+u.chats+', this one and its teammate chats)</h3><div style="overflow-x:auto"><table><tbody>'+chats+'</tbody></table></div>':'')
 +'<p style="color:var(--rp-text-muted)">Check your provider\'s price per million tokens for each model: output usually costs several times input, cached input much less. Daily limits are under AI › Agents › Settings.</p></div>';}}
// One fetch at a time (a live poke while one is out asks for another after it), and an event
// already shown is never added again.
let polling=false,again=false;
async function poll(){{if(!cur)return;if(polling){{again=true;return;}}polling=true;again=false;clearTimeout(timer);const id=cur;try{{const c=await api('conversations/'+id+'?after='+seq);if(id!==cur)throw 0;c.events=(c.events||[]).filter(e=>e.seq>seq);live=true;if(running&&!c.running)ping('Agent finished',(c.title||'')+' — '+((c.events||[]).filter(e=>e.kind==='assistant').map(e=>e.text).pop()||'Done.'));(c.events||[]).forEach(e=>{{if(e.kind==='assistant'){{const dr=$('rp-log').querySelector('.draft');if(dr)dr.remove();}}render(e);seq=Math.max(seq,e.seq);}});showDraft(c.running?c.draft:'');setRunning(c.running,c.activity);showQueue(c.queue);waiting(c.waiting);markRead();if(wasRunning&&!c.running)usage();wasRunning=c.running;if(!c.running&&c.status!=='running')loadList();}}catch(err){{}}finally{{polling=false;}}if(again||id!==cur){{again=false;poll();return;}}timer=setTimeout(poll,running?500:6000);}}
async function open(id){{cur=id;seq=0;readSent=0;live=false;clearTimeout(timer);$('rp-log').innerHTML='';const c=await api('conversations/'+id);if(id!==cur)return;$('rp-title').innerHTML=(c.parent&&c.parent_title?'<a href="#" data-open="'+esc(c.parent)+'" style="font-weight:400;color:var(--rp-text-muted);text-decoration:none">'+esc(c.parent_title)+'</a> <span style="color:var(--rp-text-muted)">›</span> ':'')+esc(String(c.title||'').replace(/^↳\s*/,''));$('rp-agent-name').hidden=false;$('rp-agent-name').textContent=c.agent_name||'';$('rp-del').hidden=false;$('rp-tokens').hidden=true;modelPick(c.model);usage();history.replaceState(null,'','?chat='+id);(c.events||[]).forEach(e=>{{if(e.seq<=seq)return;render(e);seq=Math.max(seq,e.seq);}});first=(c.events&&c.events[0])?c.events[0].seq:0;moreBtn(c.more);toBottom();waiting(c.waiting);setRunning(c.running);showQueue(c.queue);markRead();loadList();poll();}}
// Long chats open at their latest turns, scrolled to the bottom; earlier ones load on request
// above what's on screen, without moving it.
// Something waiting for the owner (a question, changes to approve) stays in sight above the
// message box until its card is on screen; the button brings the card into view.
let wait=null;
function waitTarget(){{if(!wait)return null;if(wait.question)return document.querySelector('[data-qseq="'+wait.question+'"]');return (wait.changes||[]).map(id=>document.getElementById('chg-'+id)).find(Boolean)||null;}}
function inView(el){{const l=$('rp-log').getBoundingClientRect(),r=el.getBoundingClientRect();return r.bottom>l.top+20&&r.top<l.bottom-20;}}
function waitBar(){{const b=$('rp-waiting');if(!wait||(!wait.question&&!(wait.changes||[]).length)){{b.hidden=true;return;}}const el=waitTarget();b.hidden=!!(el&&inView(el));}}
function waiting(w){{wait=w||null;if(wait){{const n=(wait.changes||[]).length;$('rp-waiting-t').textContent=wait.question?'The agent asked you a question':(n===1?'A change needs your approval':n+' changes need your approval');$('rp-waiting-go').textContent=wait.question?'Answer':'Review';}}waitBar();}}
$('rp-waiting-go').onclick=async()=>{{let el=waitTarget();for(let i=0;!el&&i<(wait&&wait.question?30:3)&&$('rp-log').querySelector('.rp-more button');i++){{await loadOlder();el=waitTarget();}}
 if(!el){{if(wait&&!wait.question&&(wait.changes||[]).length)location.href={changes_view}+encodeURIComponent(wait.changes[0]);return;}}
 el.scrollIntoView({{behavior:'smooth',block:'center'}});el.classList.remove('rp-flash');void el.offsetWidth;el.classList.add('rp-flash');const f=el.querySelector('input,button,textarea');if(f)setTimeout(()=>f.focus({{preventScroll:true}}),400);}};
function toBottom(){{pinned=true;const l=$('rp-log');const go=()=>{{l.scrollTop=l.scrollHeight;}};go();requestAnimationFrame(go);setTimeout(go,250);setTimeout(go,800);}}
function moreBtn(on){{const log=$('rp-log');let b=log.querySelector('.rp-more');if(!on){{if(b)b.remove();return;}}if(!b){{log.insertAdjacentHTML('afterbegin','<div class="rp-more"><button type="button" class="button">Load earlier messages</button></div>');b=log.querySelector('.rp-more');b.querySelector('button').onclick=loadOlder;}}}}
async function loadOlder(){{if(!cur||!first)return;const id=cur,log=$('rp-log'),wrap=log.querySelector('.rp-more'),btn=wrap&&wrap.querySelector('button');if(btn){{btn.disabled=true;btn.textContent='Loading…';}}
 let c;try{{c=await api('conversations/'+id+'?before='+first);}}catch(err){{if(btn){{btn.disabled=false;btn.textContent='Load earlier messages';}}return;}}if(id!==cur)return;
 const fromBottom=log.scrollHeight-log.scrollTop;const holder=document.createElement('div');wrap.after(holder);sink=holder;older=true;
 try{{(c.events||[]).forEach(render);}}finally{{sink=null;older=false;}}
 holder.replaceWith(...holder.childNodes);log.scrollTop=log.scrollHeight-fromBottom;
 if(c.events&&c.events[0])first=c.events[0].seq;if(btn){{btn.disabled=false;btn.textContent='Load earlier messages';}}moreBtn(c.more);}}
// Pushed by the live admin connection when a chat changes.
window.rpChatPoke=id=>{{if(id===cur)poll();loadList();}};
function modelPick(m){{const el=$('rp-model');if(!m||!(m.models||[]).length){{el.hidden=true;return;}}const t=m.tiers||[];const ag=m.agent==='auto'?'Auto':(m.agent||'provider default');el.innerHTML='<option value="">Agent: '+esc(ag)+'</option><option value="auto">Auto</option>'+m.models.map(x=>'<option value="'+esc(x)+'">'+esc(x)+'</option>').join('');el.value=m.choice||'';el.title='Model for this chat from the next message. Auto: light '+(t[0]||'')+', standard '+(t[1]||'')+', heavy '+(t[2]||'')+'; it steps up when the work needs it.';el.hidden=false;}}
$('rp-model').onchange=async()=>{{if(!cur)return;try{{modelPick(await api('conversations/'+cur+'/model',{{method:'POST',json:{{model:$('rp-model').value}}}}));}}catch(err){{add('<div class="notice-line err">'+esc(err.message)+'</div>');}}}};
// Messages written while the agent works wait in a queue above the message box and go in order
// when it finishes. Send now stops the agent and sends that one; Edit takes it back; × removes it.
let queue=[];
function showQueue(q){{queue=q||[];const el=$('rp-queue');el.hidden=!queue.length;if(!queue.length){{el.innerHTML='';return;}}
 el.innerHTML='<div class="rp-qh">'+(running?'Queued · sends when the agent finishes':'Waiting to be sent')+'</div>'+queue.map(m=>'<div class="rp-qi" data-q="'+esc(m.id)+'"><span class="t" title="'+esc(m.text)+'">'+esc(m.text)+(Array.isArray(m.attachments)&&m.attachments.length?' <small>📎 '+(m.attachments.length|0)+'</small>':'')+'</span><button type="button" class="qb go" data-qa="'+(running?'now':'send')+'">'+(running?'Send now':'Send')+'</button><button type="button" class="qb" data-qa="edit" title="Edit" aria-label="Edit"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg></button><button type="button" class="qb" data-qa="del" title="Remove" aria-label="Remove"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18"/></svg></button></div>').join('');}}
$('rp-queue').onclick=async e=>{{const b=e.target.closest('[data-qa]');if(!b||!cur)return;const qid=b.closest('[data-q]').dataset.q,a=b.dataset.qa,id=cur;b.disabled=true;
 try{{if(a==='send'){{await api('conversations/'+id+'/queue/'+encodeURIComponent(qid),{{method:'POST'}});showQueue(queue.filter(m=>m.id!==qid));setRunning(true);poll();return;}}
  const d=await api('conversations/'+id+'/queue/'+encodeURIComponent(qid),{{method:'DELETE'}});showQueue(d.queue);const m=d.item;if(!m)return;
  if(a==='edit'){{const t=$('rp-text');t.value=m.text+(t.value?'\n'+t.value:'');pending=pending.concat(Array.isArray(m.attachments)?m.attachments:[]).slice(0,10);showAtts();t.focus();t.dispatchEvent(new Event('input'));}}
  else if(a==='now'){{const r=await api('conversations/'+id+'/messages',{{method:'POST',json:{{text:m.text,attachments:Array.isArray(m.attachments)?m.attachments:[],when:'now'}}}});if(r.queued)showQueue(r.queue);else setRunning(true);poll();}}}}
 catch(err){{b.disabled=false;add('<div class="notice-line err">'+esc(err.message)+'</div>');}}}};
async function newChat(){{const c=await api('conversations',{{method:'POST',json:{{agent:$('rp-agent').value}}}});await open(c.id);$('rp-text').focus();}}
let pending=[];
function showAtts(){{const box=$('rp-atts');box.hidden=!pending.length;box.innerHTML=pending.map((a,i)=>'<span class="rp-att'+(a.uploading?' up':'')+'">'+(a.thumb?'<img src="'+esc(a.thumb)+'" alt="">':'<span class="ext">'+esc((a.name.split('.').pop()||'').slice(0,4).toUpperCase())+'</span>')+'<span title="'+esc(a.name)+'">'+esc(a.name)+(a.kind==='import'?' (imported)':'')+(a.uploading?' · uploading…':'')+'</span>'+(a.uploading?'':'<button type="button" data-rm-att="'+i+'" aria-label="Remove '+esc(a.name)+'">×</button>')+'</span>').join('');}}
async function upload(files){{files=[...files].filter(f=>f&&f.size).slice(0,Math.max(0,10-pending.length));if(!files.length)return;if(!cur)await newChat();
 const temp=files.map(f=>({{name:f.name||'pasted-image.png',uploading:true,thumb:/^image\//.test(f.type)?URL.createObjectURL(f):''}}));pending=pending.concat(temp);showAtts();
 const fd=new FormData();files.forEach((f,i)=>fd.append('files[]',f,temp[i].name));
 try{{const r=await fetch(root+'rp/v1/ai/conversations/'+cur+'/attachments',{{method:'POST',credentials:'same-origin',headers:{{'X-RP-Nonce':nonce}},body:fd}});const d=await r.json();if(!r.ok)throw new Error(d.message);
  pending=pending.filter(p=>!temp.includes(p)).concat((d.attachments||[]).map((a,i)=>Object.assign({{}},a,{{thumb:temp[i]?temp[i].thumb:''}}))).slice(0,10);showAtts();$('rp-text').focus();}}
 catch(err){{pending=pending.filter(p=>!temp.includes(p));showAtts();add('<div class="notice-line err">'+esc(err.message)+'</div>');}}}}
async function send(text,now){{if(pending.some(a=>a.uploading))return;if(!text.trim()&&!pending.length)return;if(!cur)await newChat();$('rp-text').value='';$('rp-text').style.height='';const atts=pending;pending=[];showAtts();try{{const r=await api('conversations/'+cur+'/messages',{{method:'POST',json:{{text,attachments:atts.map(a=>({{id:a.id,name:a.name}})),when:running?(now?'now':'queue'):''}}}});if(r.queued){{showQueue(r.queue);poll();return;}}setRunning(true);poll();}}catch(err){{pending=atts;showAtts();add('<div class="notice-line err">'+esc(err.message)+'</div>');}}}}
$('rp-new').onclick=newChat;
// Phones: the chat list opens from the Chats button and closes on a pick.
const aside=$('rp-aside'),tgl=$('rp-chats-toggle');const phone=()=>matchMedia('(max-width:782px)').matches;
function listOpen(o){{aside.classList.toggle('open',o);$('rp-chat').classList.toggle('drawer',o&&phone());tgl.setAttribute('aria-expanded',o?'true':'false');}}
tgl.onclick=()=>listOpen(!aside.classList.contains('open'));$('rp-scrim').onclick=()=>listOpen(false);
document.addEventListener('keydown',e=>{{if(e.key==='Escape'&&aside.classList.contains('open')&&phone())listOpen(false);}});
$('rp-convs').addEventListener('click',e=>{{if(phone()&&e.target.closest('a[data-id]'))listOpen(false);}});$('rp-new').addEventListener('click',()=>{{if(phone())listOpen(false);}});
$('rp-title').onclick=e=>{{const a=e.target.closest('[data-open]');if(a){{e.preventDefault();open(a.dataset.open);}}}};
notifyLabel();
$('rp-notify').onclick=async()=>{{if(!window.Notification){{alertLine(new Error('This browser does not support notifications.'));return;}}if(notifyOn()){{try{{localStorage.setItem('rp-notify','0');}}catch(_){{}}notifyLabel();return;}}const p=await Notification.requestPermission();if(p==='granted'){{try{{localStorage.setItem('rp-notify','1');}}catch(_){{}}}}else alertLine(new Error('Notifications are blocked for this site in your browser settings.'));notifyLabel();}};
$('rp-form').onsubmit=e=>{{e.preventDefault();send($('rp-text').value);}};
$('rp-text').onkeydown=e=>{{const touch=matchMedia('(hover: none) and (pointer: coarse)').matches;if(e.key==='Enter'&&!e.shiftKey&&!touch&&!e.isComposing){{e.preventDefault();send($('rp-text').value,e.ctrlKey||e.metaKey);}}}};
$('rp-stop').onclick=()=>{{if(!cur)return;const a=$('rp-log').querySelector('.typing .act');if(a)a.textContent='Stopping…';api('conversations/'+cur+'/stop',{{method:'POST'}}).then(poll,poll);}};
$('rp-del').onclick=async()=>{{if(!cur)return;const n=(lastList||[]).filter(c=>c.parent===cur).length;if(!confirm(n?'Delete this chat and the teammate chats it started?':'Delete this chat?'))return;await api('conversations/'+cur,{{method:'DELETE'}});cur=null;location.href=location.pathname;}};
$('rp-convs').onclick=e=>{{const t=e.target.closest('[data-tog]');if(t){{const id=t.dataset.tog;openGroups[id]=!openGroups[id];saveOpen();renderList(lastList);return;}}const a=e.target.closest('a[data-id]');if(a){{e.preventDefault();open(a.dataset.id);}}}};
$('rp-log').addEventListener('click',async e=>{{const o=e.target.closest('[data-open]');if(o){{e.preventDefault();open(o.dataset.open);return;}}const s=e.target.closest('.sugg button');if(s){{send(s.textContent);return;}}
 const brief=e.target.closest('.rp-brief-send');if(brief){{e.preventDefault();const f=brief.closest('.rp-brief');const lines=[...f.querySelectorAll('.rp-q')].map((q,i)=>{{const other=(q.querySelector('.rp-other')||{{}}).value||'';const pick=q.querySelector('input[type=radio]:checked');return (i+1)+'. '+q.dataset.q+'\n   '+(other.trim()||(pick?pick.value:'(no answer)'));}});f.querySelectorAll('input,textarea,button').forEach(x=>x.disabled=true);send(lines.join('\n'));return;}}const ans=e.target.closest('[data-answer]');if(ans){{ans.closest('.change').querySelectorAll('[data-answer]').forEach(b=>b.disabled=true);send(ans.dataset.answer);return;}}
 const b=e.target.closest('[data-act]');if(b){{const id=b.dataset.id;if(b.dataset.act==='review')review(id);else{{await api('changes/'+id+'/reject',{{method:'POST'}});poll();}}return;}}
 const rb=e.target.closest('[data-rb]');if(rb){{rb.disabled=true;try{{await api('changes/'+rb.dataset.rb+'/rollback',{{method:'POST'}});}}catch(err){{alertLine(err);}}poll();}}}});
function alertLine(err){{add('<div class="notice-line err">'+esc(err.message)+'</div>');}}
function diffHtml(t){{return esc(t||'').split('\n').map(l=>l.startsWith('=== ')||l.startsWith('--- ')?'<span class="h">'+l+'</span>':l.startsWith('+ ')?'<span class="a">'+l+'</span>':l.startsWith('- ')?'<span class="d">'+l+'</span>':l).join('\n');}}
async function review(id){{const c=await api('changes/'+id);$('rp-m-title').textContent=c.summary;
 const prev=(c.kind==='install'&&c.project_kind==='theme')?'<a class="button" target="_blank" href="'+esc({preview_js}+encodeURIComponent(c.args.project))+'">Preview theme</a>':'';
 $('rp-m-body').innerHTML=(c.reason?'<p><b>Why:</b> '+esc(c.reason)+'</p>':'')+(c.warning?'<div class="notice notice-warning"><p>'+esc(c.warning)+'</p></div>':'')+(c.access_note?'<div class="notice notice-info"><p><b>'+esc(c.access_note)+'</b></p></div>':'')+(c.check?'<details'+(/\[(error|high|medium)\]/.test(c.check)?' open':'')+'><summary><b>Automatic checks</b></summary><pre class="diff">'+esc(c.check)+'</pre></details>':'')+diffView(c.diff||'(no diff)','')+'<p style="display:flex;gap:8px;flex-wrap:wrap">'+(c.status==='pending'?'<button class="button button-primary" type="button" id="rp-approve">Approve and apply</button><button class="button" type="button" id="rp-reject">Reject</button>':badge(c.status))+prev+'</p><p style="color:var(--rp-text-muted)">Applying keeps a snapshot, so you can roll it back from the chat or AI › Changes.</p>';
 $('rp-modal').hidden=false;
 const ap=$('rp-approve');if(ap)ap.onclick=async()=>{{ap.disabled=true;ap.textContent='Applying…';try{{await api('changes/'+id+'/approve',{{method:'POST'}});}}catch(err){{alertLine(err);}}$('rp-modal').hidden=true;poll();}};
 const rj=$('rp-reject');if(rj)rj.onclick=async()=>{{await api('changes/'+id+'/reject',{{method:'POST'}});$('rp-modal').hidden=true;poll();}};}}
$('rp-m-close').onclick=()=>$('rp-modal').hidden=true;
$('rp-import-btn').onclick=()=>$('rp-import').click();
$('rp-import').onchange=async e=>{{await upload(e.target.files);e.target.value='';}};
// Paste images or files straight into the message box; drop them anywhere on the chat.
$('rp-text').addEventListener('paste',e=>{{const fs=[...(e.clipboardData&&e.clipboardData.files||[])];if(fs.length){{e.preventDefault();upload(fs);}}}});
const chatEl=$('rp-chat');let dragN=0;
chatEl.addEventListener('dragenter',e=>{{if([...(e.dataTransfer&&e.dataTransfer.types||[])].includes('Files')){{dragN++;chatEl.classList.add('dragging');}}}});
chatEl.addEventListener('dragleave',()=>{{dragN=Math.max(0,dragN-1);if(!dragN)chatEl.classList.remove('dragging');}});
chatEl.addEventListener('dragover',e=>{{if([...(e.dataTransfer&&e.dataTransfer.types||[])].includes('Files'))e.preventDefault();}});
chatEl.addEventListener('drop',e=>{{dragN=0;chatEl.classList.remove('dragging');if(e.dataTransfer&&e.dataTransfer.files.length){{e.preventDefault();upload(e.dataTransfer.files);}}}});
// The message box grows with its text.
const grow=()=>{{const t=$('rp-text');t.style.height='auto';t.style.height=Math.min(t.scrollHeight,window.innerHeight*0.4)+'px';}};$('rp-text').addEventListener('input',grow);
// Jump to the latest message when scrolled up.
// Pinned to the latest message until the owner scrolls up; a resize (window, phone keyboard,
// the panel appearing) keeps it pinned.
$('rp-log').addEventListener('scroll',()=>{{waitBar();const l=$('rp-log');const gap=l.scrollHeight-l.scrollTop-l.clientHeight;$('rp-jump').hidden=gap<160;pinned=gap<40;}});
if(window.ResizeObserver)new ResizeObserver(()=>{{if(pinned){{const l=$('rp-log');l.scrollTop=l.scrollHeight;}}}}).observe($('rp-log'));
$('rp-jump').onclick=()=>{{const l=$('rp-log');l.scrollTo({{top:l.scrollHeight,behavior:'smooth'}});}};
$('rp-tokens').onclick=async()=>{{await usage();if(!usageData)return;$('rp-m-title').textContent='Token use';$('rp-m-body').innerHTML=usageView(usageData);$('rp-modal').hidden=false;}};
$('rp-readall').onclick=async()=>{{if(!cur)return;try{{await api('conversations/'+cur+'/read_all',{{method:'POST'}});}}catch(_){{}}loadList();}};
$('rp-atts').onclick=e=>{{const b=e.target.closest('[data-rm-att]');if(b){{pending.splice(+b.dataset.rmAtt,1);showAtts();}}}};
loadList().then(()=>{{const c=params.get('chat');if(c)open(c);}});
}})();
</script>"##,
        changes_url = esc_attr(&s.url("ai/changes")),
        changes_view = serde_json::to_string(&s.url("ai/changes?view=")).unwrap_or_default().replace("</", "<\\/"),
        agents_url = esc_attr(&s.url("ai/agents")),
        pending_badge = if pending > 0 { format!(" <span class=\"chip warn\">{pending}</span>") } else { String::new() },
        changes_cls = if pending > 0 { " has" } else { "" },
        preview_js = serde_json::to_string(&s.url(&format!("ai/preview?_wpnonce={}&project=", s.nonce("rp-ai-preview")))).unwrap_or_default().replace("</", "<\\/"),
        hljs_css = crate::admin::HLJS_CSS,
        hljs_url = esc_attr(&s.url("js/highlight.js")),
    );
    wrap(s, "AI", "ai", &body)
}

// ------------------------------------------------------------------ agents & providers

fn provider_options(app: &crate::app::App, selected: &str, blank: bool) -> String {
    let mut o = if blank { "<option value=\"\">— none —</option>".to_string() } else { String::new() };
    for p in ai::providers(app) {
        o.push_str(&format!("<option value=\"{}\"{}>{}</option>", esc_attr(&p.id), if p.id == selected { " selected" } else { "" }, esc_html(&p.name)));
    }
    o
}

pub fn agents_screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-ai-setup") {
            return expired(app);
        }
        let p = &s.req.post;
        let mut cfg = ai::config(app);
        for k in ["providers", "agents"] {
            if !cfg[k].is_array() {
                cfg[k] = json!([]);
            }
        }
        if !cfg["settings"].is_object() {
            cfg["settings"] = json!({});
        }
        match p.str("do").as_str() {
            "add_provider" | "add_cli" => {
                let kind = if p.str("do") == "add_cli" {
                    let k = p.str("kind");
                    if crate::ai::is_cli(&k) {
                        k
                    } else {
                        "claude-cli".to_string()
                    }
                } else {
                    p.str("kind")
                };
                if !PROVIDER_KINDS.iter().any(|(k, _)| *k == kind) {
                    msg = notice("error", "Choose a provider type.");
                } else {
                    let key = p.str("api_key").trim().to_string();
                    if matches!(kind.as_str(), "anthropic" | "openai" | "gemini") && key.is_empty() {
                        msg = notice("error", "This provider needs an API key.");
                    } else {
                        let mut models: Vec<String> = p.str("models").split([',', '\n']).map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect();
                        if models.is_empty() {
                            models = ai::default_models(&kind).iter().map(|m| m.to_string()).collect();
                        }
                        let label = PROVIDER_KINDS.iter().find(|(k, _)| *k == kind).map(|x| x.1).unwrap_or("");
                        let name = if p.str("name").trim().is_empty() { label.split(" (").next().unwrap_or(label).to_string() } else { p.str("name").trim().to_string() };
                        let id = ai::new_id("p");
                        cfg["providers"].as_array_mut().unwrap().push(json!({
                            "id": id, "name": name, "kind": kind, "base_url": p.str("base_url").trim(),
                            "key": ai::encrypt(app, &key), "models": &models, "command": p.str("command").trim(),
                        }));
                        let added = ai::add_presets_once(&mut cfg, &id, &models);
                        ai::save_config(app, &cfg);
                        ai::audit(app, json!({"event": "provider_added", "kind": kind, "user": s.uid}));
                        msg = if added > 0 {
                            notice(
                                "success",
                                &format!("Added {}. The ready-made agents ({added}) use it; change any of them below. <a href=\"{}\">Start a chat</a>", esc_html(&name), esc_attr(&s.url("ai"))),
                            )
                        } else {
                            notice("success", &format!("Added {}. Next: create an agent that uses it.", esc_html(&name)))
                        };
                    }
                }
            }
            "remove_provider" => {
                let id = p.str("id");
                cfg["providers"].as_array_mut().unwrap().retain(|x| x["id"].as_str() != Some(id.as_str()));
                ai::save_config(app, &cfg);
                msg = notice("success", "Provider removed. Agents using it need a new one.");
            }
            "test_provider" => {
                let id = p.str("id");
                msg = match ai::provider(app, &id) {
                    Some(pr) => {
                        let model = pr.models.first().cloned().unwrap_or_default();
                        match providers::test(&pr, &model) {
                            Ok(t) => notice("success", &format!("<b>{}</b> works. {}", esc_html(&pr.name), esc_html(&t))),
                            Err(e) => notice("error", &format!("<b>{}</b>: {}", esc_html(&pr.name), esc_html(&e))),
                        }
                    }
                    None => notice("error", "No such provider."),
                };
            }
            "save_agent" => {
                let name = p.str("name").trim().to_string();
                if name.is_empty() || p.str("provider").is_empty() {
                    msg = notice("error", "An agent needs a name and a provider.");
                } else {
                    let abilities: Vec<String> = ABILITIES.iter().filter(|(k, _, _)| p.has(&format!("ab_{k}"))).map(|(k, _, _)| k.to_string()).collect();
                    let pinned: Vec<String> = crate::ai::skills::list(app).into_iter().filter(|k| p.has(&format!("sk_{}", k.name))).map(|k| k.name).collect();
                    let id = if p.str("id").is_empty() { ai::new_id("a") } else { p.str("id") };
                    let a = json!({
                        "id": id, "name": name, "description": p.str("description").trim(), "provider": p.str("provider"),
                        "model": p.str("model").trim(), "fallback_provider": p.str("fallback_provider"), "fallback_model": p.str("fallback_model").trim(),
                        "instructions": p.str("instructions"), "abilities": abilities, "effort": p.str("effort"),
                        "skills": pinned,
                    });
                    let list = cfg["agents"].as_array_mut().unwrap();
                    if let Some(x) = list.iter_mut().find(|x| x["id"].as_str() == Some(id.as_str())) {
                        *x = a;
                    } else {
                        list.push(a);
                    }
                    ai::save_config(app, &cfg);
                    ai::audit(app, json!({"event": "agent_saved", "agent": id, "user": s.uid}));
                    msg = notice("success", &format!("Saved “{}”. <a href=\"{}\">Start a chat</a>", esc_html(&name), esc_attr(&s.url("ai"))));
                }
            }
            "delete_agent" => {
                let id = p.str("id");
                cfg["agents"].as_array_mut().unwrap().retain(|x| x["id"].as_str() != Some(id.as_str()));
                ai::save_config(app, &cfg);
                msg = notice("success", "Agent deleted.");
            }
            "add_preset" => {
                let preset = p.str("preset");
                let prov = ai::providers(app);
                match prov.first() {
                    None => msg = notice("error", "Add a provider first."),
                    Some(pr) => match ai::restore_presets(&mut cfg, &preset, &pr.id, &pr.models) {
                        0 => msg = notice("error", "That agent is already here."),
                        n => {
                            ai::save_config(app, &cfg);
                            let what = if preset == "*" { format!("{n} ready-made agent{}", if n == 1 { "" } else { "s" }) } else { format!("“{}”", esc_html(&preset)) };
                            msg = notice("success", &format!("Added {what} using {}. <a href=\"{}\">Start a chat</a>", esc_html(&pr.name), esc_attr(&s.url("ai"))));
                        }
                    },
                }
            }
            "provider_tiers" => {
                let id = p.str("id");
                if let Some(pr) = cfg["providers"].as_array_mut().and_then(|a| a.iter_mut().find(|x| x["id"] == id.as_str())) {
                    let models: Vec<String> = pr["models"].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(String::from)).collect();
                    let mut t = serde_json::Map::new();
                    for k in ai::models::TIERS {
                        let m = p.str(k).trim().to_string();
                        if models.contains(&m) {
                            t.insert(k.to_string(), json!(m));
                        }
                    }
                    pr["tiers"] = Value::Object(t);
                    ai::save_config(app, &cfg);
                    msg = notice("success", "Auto models saved.");
                }
            }
            "save_settings" => {
                cfg["settings"]["chat_token_limit"] = json!(p.str("chat_token_limit").parse::<u64>().unwrap_or(0));
                cfg["settings"]["daily_token_limit"] = json!(p.str("daily_token_limit").parse::<u64>().unwrap_or(2_000_000));
                cfg["settings"]["compact_at"] = json!(p.str("compact_at").parse::<u64>().unwrap_or(60_000));
                ai::save_config(app, &cfg);
                msg = notice("success", "Settings saved.");
            }
            "web_access" => {
                cfg["settings"]["web_access"] = json!(p.has("web_access"));
                let key = p.str("brave_key");
                if p.has("forget_brave") {
                    cfg["settings"]["brave_key"] = json!("");
                } else if !key.trim().is_empty() && !key.contains('•') {
                    cfg["settings"]["brave_key"] = json!(ai::encrypt(app, key.trim()));
                }
                ai::save_config(app, &cfg);
                msg = notice("success", "Web access saved.");
            }
            "plugin_tools" => {
                // Every registered tool not ticked is off.
                let off: Vec<String> = app.registry.read().ai_tools.iter().map(|t| t.name.clone()).filter(|n| !p.has(&format!("on_{n}"))).collect();
                app.update_option_json(crate::ai::tools::PLUGIN_TOOLS_OFF, &json!(off));
                msg = notice("success", "Plugin tools saved.");
            }
            _ => {}
        }
    }
    let nonce = s.nonce_field("rp-ai-setup");
    let providers = ai::providers(app);
    let agents = ai::agents(app);
    let mut body = format!("<h1>AI agents</h1><p style=\"max-width:760px\">Connect a model provider, then create agents. Agents build in their own workspace and ask before changing your live site. <a href=\"{}\">Open chat</a></p>{msg}", esc_attr(&s.url("ai")));

    body.push_str("<p class=\"description\" style=\"max-width:760px\">AI agents and connected apps never see your secret keys, passwords or tokens: they see that a value is set, never the value. Don't paste secrets into chat; enter them in the settings screens.</p>");
    // Providers.
    body.push_str("<h2>Providers</h2>");
    if providers.is_empty() {
        body.push_str("<p style=\"color:var(--rp-text-muted)\">No providers yet. Add one below.</p>");
    } else {
        body.push_str("<div class=\"cards\">");
        for p in &providers {
            let kind = PROVIDER_KINDS.iter().find(|(k, _)| *k == p.kind).map(|x| x.1).unwrap_or(&p.kind);
            body.push_str(&format!(
                "<div class=\"card\"><h3>{}</h3><p>{}</p><p>{}</p><div>{}</div>{tiers}<div class=\"row\"><form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"test_provider\"><input type=\"hidden\" name=\"id\" value=\"{id}\"><button class=\"button\">Test</button></form><form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"remove_provider\"><input type=\"hidden\" name=\"id\" value=\"{id}\"><button class=\"button-link-delete\">Remove</button></form></div></div>",
                esc_html(&p.name),
                esc_html(kind),
                if ai::is_cli(&p.kind) { format!("Command: <code>{}</code>", esc_html(if p.command.is_empty() { ai::cli_bin(&p.kind).0 } else { &p.command })) } else if p.api_key.is_empty() { "No key".into() } else { format!("Key {}", esc_html(&ai::mask(&p.api_key))) },
                p.models.iter().map(|m| format!("<span class=\"chip\">{}</span>", esc_html(m))).collect::<Vec<_>>().join(" "),
                id = esc_attr(&p.id),
                tiers = tier_form(p, &nonce),
            ));
        }
        body.push_str("</div>");
    }
    // Two ways to connect a model, side by side: a command-line agent signed in on this server
    // (no API key), or an API key. Each command-line agent says whether it was found.
    let clis = ai::detect_clis();
    let mut cli_rows = String::new();
    for (cli_name, kind, install) in [
        (
            "Claude Code",
            "claude-cli",
            "Install over SSH as this site's user (<code>curl -fsSL https://claude.ai/install.sh | bash</code>), then run <code>claude</code> once to sign in with your Claude plan.",
        ),
        ("Antigravity CLI", "antigravity-cli", "Google's agent (replaces Gemini CLI). Install it over SSH as this site's user, then run <code>agy</code> once to sign in with your Google account."),
    ] {
        let found = clis.iter().find(|(n, _)| *n == cli_name).map(|(_, p)| p.clone());
        let added = providers.iter().any(|p| p.kind == kind);
        let state = match (&found, added) {
            (_, true) => "<span class=\"chip\">Added</span>".to_string(),
            (Some(path), false) => format!("<span class=\"chip\" style=\"background:var(--rp-success-tint);color:var(--rp-success)\">Found</span> <code style=\"font-size:11px;word-break:break-all\">{}</code><form method=\"post\" style=\"margin:6px 0 0\">{nonce}<input type=\"hidden\" name=\"do\" value=\"add_cli\"><input type=\"hidden\" name=\"kind\" value=\"{kind}\"><input type=\"hidden\" name=\"command\" value=\"{}\"><button class=\"button button-primary\">Use {cli_name}</button></form>", esc_html(path), esc_attr(path)),
            (None, false) => format!("<span class=\"chip\">Not found</span><br><small style=\"color:var(--rp-text-muted)\">{install} Installed somewhere else? <a href=\"#rp-add\" data-kind=\"{kind}\">Add it with its path</a>.</small>"),
        };
        // Antigravity CLI's own shell and file reads inside its folder may not ask first: say so
        // where it can't run in the sandbox that hides the site's files.
        let bin = providers.iter().find(|p| p.kind == kind).and_then(|p| ai::cli_program(&p.command, ai::cli_bin(kind).0)).or(found.clone());
        let caveat = match bin.filter(|_| kind == "antigravity-cli").map(|b| crate::ai::agent::cli_confinement(app, &b)) {
            Some(Ok(false)) => "<br><small style=\"color:var(--rp-error)\">Can't be fully confined on this server (no bubblewrap): its own shell and file tools may run without asking and could read the site's files. Prefer Claude Code or an API key here.</small>".to_string(),
            Some(Err(why)) => format!("<br><small style=\"color:var(--rp-error)\">Won't start here: it can't run in its sandbox ({}). Use Claude Code or an API key, or fix that.</small>", esc_html(&why)),
            _ => String::new(),
        };
        cli_rows.push_str(&format!("<li style=\"margin:0 0 12px\"><b>{cli_name}</b> {state}{caveat}</li>"));
    }
    let ollama = if clis.iter().any(|(n, _)| *n == "Ollama") { " Ollama is installed here: use <code>http://127.0.0.1:11434/v1</code> for fully local models." } else { "" };
    let api_rows: String = [("anthropic", "Claude (Anthropic)"), ("openai", "OpenAI"), ("gemini", "Google Gemini"), ("compatible", "OpenAI-compatible: OpenRouter, Groq, Ollama, LM Studio…")]
        .iter()
        .map(|(k, l)| {
            format!(
                "<li style=\"margin:0 0 8px\"><a href=\"#rp-add\" data-kind=\"{k}\">{}</a>{}</li>",
                esc_html(l),
                if providers.iter().any(|p| p.kind == *k) { " <span class=\"chip\">Added</span>" } else { "" }
            )
        })
        .collect();
    body.push_str(&format!(
        "<h2>Connect a model</h2><div class=\"cards\" style=\"grid-template-columns:repeat(auto-fit,minmax(300px,1fr));max-width:900px\"><div class=\"card\"><h3>Command-line agent</h3><p>No API key: a program on this server signed in with your own plan or account. It runs with RustPress's tools only.</p><ul style=\"margin:8px 0 0;padding:0;list-style:none\">{cli_rows}</ul></div><div class=\"card\"><h3>API key</h3><p>Pay per use with a key from the provider. Works on any host.{ollama}</p><ul style=\"margin:8px 0 0;padding:0;list-style:none\">{api_rows}</ul></div></div>"
    ));
    let group = |cli: bool| -> String { PROVIDER_KINDS.iter().filter(|(k, _)| ai::is_cli(k) == cli).map(|(k, l)| format!("<option value=\"{k}\">{}</option>", esc_html(l))).collect() };
    let kinds = format!("<optgroup label=\"API key\">{}</optgroup><optgroup label=\"Command-line agent (no API key)\">{}</optgroup>", group(false), group(true));
    let defaults =
        json!(PROVIDER_KINDS.iter().map(|(k, _)| (k.to_string(), json!({"models": ai::default_models(k).join(", "), "url": ai::default_base_url(k)}))).collect::<serde_json::Map<String, Value>>());
    body.push_str(&format!(
        r#"<details class="panel" id="rp-add" style="scroll-margin-top:48px"{open}><summary style="cursor:pointer;font-weight:600;font-size:15px">Add a provider</summary><form method="post" style="margin-top:14px">{nonce}<input type="hidden" name="do" value="add_provider">
<div class="grid2"><label class="f"><span>Type</span><select name="kind" id="rp-kind">{kinds}</select></label><label class="f"><span>Name <small>(optional)</small></span><input type="text" name="name" placeholder="e.g. Claude"></label></div>
<label class="f" id="rp-key-row"><span>API key</span><input type="password" name="api_key" autocomplete="off" placeholder="Paste your key — it's stored encrypted and never shown again"></label>
<label class="f" id="rp-url-row"><span>Base URL</span><input type="text" name="base_url" id="rp-url" placeholder=""></label>
<label class="f" id="rp-cmd-row" hidden><span>Command path <small>(optional)</small></span><input type="text" name="command" placeholder="full path, e.g. ~/.local/bin/claude"></label>
<label class="f"><span>Models</span><input type="text" name="models" id="rp-models"><small style="color:var(--rp-text-muted)">Comma-separated. The first one is the default.</small></label>
<button class="button button-primary">Add provider</button></form></details>
<script>(function(){{const d={defaults};const k=document.getElementById('rp-kind');function f(){{const v=k.value;document.getElementById('rp-models').value=d[v].models;document.getElementById('rp-url').placeholder=d[v].url||'';document.getElementById('rp-url-row').hidden=!(v==='compatible'||v==='openai'||v==='anthropic'||v==='gemini');document.getElementById('rp-key-row').hidden=v.endsWith('-cli');document.getElementById('rp-cmd-row').hidden=!v.endsWith('-cli');}}k.onchange=f;f();document.querySelectorAll('a[data-kind]').forEach(a=>a.addEventListener('click',e=>{{e.preventDefault();k.value=a.dataset.kind;f();const p=document.getElementById('rp-add');p.open=true;p.scrollIntoView({{behavior:'smooth',block:'start'}});}}));}})();</script>"#,
        open = if providers.is_empty() { " open" } else { "" },
        defaults = defaults.to_string().replace("</", "<\\/"),
    ));

    // Agents.
    body.push_str("<h2>Agents</h2>");
    // Ready-made agents the owner removed can be added back, one by one or all together.
    let missing = ai::missing_presets(&ai::config(app));
    if !missing.is_empty() {
        let buttons: String = missing
            .iter()
            .map(|n| {
                let desc = ai::presets().into_iter().find(|p| p.0 == *n).map(|p| p.1).unwrap_or("");
                format!("<form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"add_preset\"><input type=\"hidden\" name=\"preset\" value=\"{}\"><button class=\"button\" title=\"{}\"{}>+ {}</button></form>", esc_attr(n), esc_attr(desc), if providers.is_empty() { " disabled" } else { "" }, esc_html(n))
            })
            .collect::<Vec<_>>()
            .join(" ");
        let all = if missing.len() > 1 && !providers.is_empty() {
            format!(" <form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"add_preset\"><input type=\"hidden\" name=\"preset\" value=\"*\"><button class=\"button button-primary\">Add all {}</button></form>", missing.len())
        } else {
            String::new()
        };
        let hint = if providers.is_empty() { "Add a provider first; they use it." } else { "Add back the ones you removed; your own agents stay as they are." };
        body.push_str(&format!("<div class=\"panel\"><h3 style=\"margin-top:0\">Ready-made agents</h3><p style=\"color:var(--rp-text-muted)\">{hint}</p><p>{buttons}{all}</p></div>"));
    }
    let editing = s.req.get.str("edit");
    if !agents.is_empty() {
        body.push_str("<div class=\"cards\">");
        for a in &agents {
            let prov = providers.iter().find(|p| p.id == a.provider).map(|p| p.name.clone()).unwrap_or_else(|| "missing provider".into());
            body.push_str(&format!(
                "<div class=\"card\"><h3>{}</h3><p>{}</p><p><span class=\"chip\">{}</span> <span class=\"chip\">{}</span></p><div>{}</div><div class=\"row\"><a class=\"button button-primary\" href=\"{}\">Chat</a><a class=\"button\" href=\"{}\">Edit</a><form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"delete_agent\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"button-link-delete\">Delete</button></form></div></div>",
                esc_html(&a.name),
                esc_html(&a.description),
                esc_html(&prov),
                esc_html(if a.model.is_empty() { "default model" } else { &a.model }),
                a.abilities.iter().map(|x| format!("<span class=\"chip ok\">{}</span>", esc_html(ABILITIES.iter().find(|(k, _, _)| k == x).map(|y| y.1).unwrap_or(x)))).collect::<Vec<_>>().join(" "),
                esc_attr(&s.url("ai")),
                esc_attr(&s.url(&format!("ai/agents?edit={}#agent-form", a.id))),
                esc_attr(&a.id),
            ));
        }
        body.push_str("</div>");
    }
    if !providers.is_empty() {
        let a = agents.iter().find(|a| a.id == editing).cloned().unwrap_or_else(|| ai::Agent {
            abilities: vec!["site".into(), "content".into(), "code".into(), "deploy".into()],
            provider: providers[0].id.clone(),
            ..Default::default()
        });
        let models: String = std::iter::once(ai::models::AUTO.to_string()).chain(providers.iter().flat_map(|p| p.models.clone())).map(|m| format!("<option value=\"{}\">", esc_attr(&m))).collect();
        let abilities: String = ABILITIES
            .iter()
            .map(|(k, l, d)| {
                format!(
                    "<label><input type=\"checkbox\" name=\"ab_{k}\" value=\"1\"{}><span><b>{}</b><small>{}</small></span></label>",
                    if a.abilities.iter().any(|x| x == k) { " checked" } else { "" },
                    esc_html(l),
                    esc_html(d)
                )
            })
            .collect();
        let effort: String = ["", "low", "medium", "high", "xhigh", "max"]
            .iter()
            .map(|e| format!("<option value=\"{e}\"{}>{}</option>", if a.effort == *e { " selected" } else { "" }, if e.is_empty() { "Model default" } else { e }))
            .collect();
        body.push_str(&format!(
            r#"<details class="panel" id="agent-form"{open}><summary style="cursor:pointer;font-weight:600;font-size:15px">{title}</summary><form method="post" style="margin-top:14px">{nonce}<input type="hidden" name="do" value="save_agent"><input type="hidden" name="id" value="{id}">
<div class="grid2"><label class="f"><span>Name</span><input type="text" name="name" value="{name}" required></label><label class="f"><span>Short description</span><input type="text" name="description" value="{desc}"></label>
<label class="f"><span>Provider</span><select name="provider">{prov}</select></label><label class="f"><span>Model</span><input type="text" name="model" value="{model}" list="rp-models-list" placeholder="provider default"><small style="color:var(--rp-text-muted)"><code>auto</code>: a light, standard or heavy model per message (set on the provider), stepping up when the work needs it.</small></label>
<label class="f"><span>Fallback provider <small>(if the main one fails)</small></span><select name="fallback_provider">{fprov}</select></label><label class="f"><span>Fallback model</span><input type="text" name="fallback_model" value="{fmodel}" list="rp-models-list"></label>
<label class="f"><span>Effort <small>(Claude; on auto, the most a message may use)</small></span><select name="effort">{effort}</select></label></div>
<datalist id="rp-models-list">{models}</datalist>
<div class="f" style="margin-bottom:12px"><b style="display:block;margin-bottom:6px">What it may do</b><div class="abilities">{abilities}</div><p style="color:var(--rp-text-muted);margin:8px 0 0">Live changes always wait for your approval. Agents never touch core files, configuration, users or other plugins.</p></div>
<div class="f" style="margin-bottom:12px"><b style="display:block;margin-bottom:6px">Always load these skills <small style="font-weight:400;color:var(--rp-text-muted)">(others it loads when needed)</small></b><div class="abilities">{skills}</div></div>
<label class="f"><span>Instructions</span><textarea name="instructions" rows="5" placeholder="Who is this agent, what should it focus on, what style to follow…">{instr}</textarea></label>
<button class="button button-primary">Save agent</button></form></details>"#,
            open = if agents.is_empty() || !editing.is_empty() { " open" } else { "" },
            title = if editing.is_empty() { "Create an agent" } else { "Edit agent" },
            id = esc_attr(&a.id),
            name = esc_attr(&a.name),
            desc = esc_attr(&a.description),
            prov = provider_options(app, &a.provider, false),
            fprov = provider_options(app, &a.fallback_provider, true),
            model = esc_attr(&a.model),
            fmodel = esc_attr(&a.fallback_model),
            instr = esc_html(&a.instructions),
            skills = crate::ai::skills::list(app).iter().map(|k| format!("<label><input type=\"checkbox\" name=\"sk_{n}\" value=\"1\"{c}><span><b>{n}</b><small>{d}</small></span></label>", n = esc_attr(&k.name), c = if a.skills.contains(&k.name) { " checked" } else { "" }, d = esc_html(&k.description))).collect::<String>(),
        ));
    }

    // Settings.
    let chat_limit = ai::settings(app).get("chat_token_limit").and_then(|v| v.as_u64()).unwrap_or(0);
    body.push_str(&format!(
        r#"<h2>Limits</h2><form method="post" class="panel">{nonce}<input type="hidden" name="do" value="save_settings"><label class="f"><span>Daily token limit (all agents, 0 = no limit)</span><input type="number" name="daily_token_limit" min="0" step="10000" value="{}"></label><label class="f"><span>Token limit per chat, with its teammate chats (0 = no limit)</span><input type="number" name="chat_token_limit" min="0" step="10000" value="{chat_limit}"><small style="color:var(--rp-text-muted)">Cached input counts as a tenth, as in the daily limit.</small></label><label class="f"><span>Compact a chat when its history passes (tokens, 0 = never)</span><input type="number" name="compact_at" min="0" step="5000" value="{}"><small style="color:var(--rp-text-muted)">Older turns are summarised; recent ones stay word for word. Prompt caching keeps repeat turns cheap in between.</small></label><p style="color:var(--rp-text-muted)">Used today: {} tokens.</p><button class="button">Save</button></form>
<h2>Use these tools from other apps</h2><div class="panel"><p>Any MCP client on this server (Claude Code, Claude Desktop, IDEs) can use the same guarded tools:</p><pre style="background:var(--rp-code-bg);color:var(--rp-text);padding:10px;border-radius:6px;overflow:auto">rp mcp --root {} --user {} --abilities site,content,code,deploy</pre><p>AI apps elsewhere connect over HTTP (MCP, JSON responses) with an administrator's application password (Users › Profile, or <code>rp user app-password LOGIN NAME</code>):</p><pre style="background:var(--rp-code-bg);color:var(--rp-text);padding:10px;border-radius:6px;overflow:auto">POST {}/rp/v1/ai/mcp?abilities=content</pre><p style="color:var(--rp-text-muted)">Changes to the live site still wait for approval here. Give each app its own password, the fewest abilities, and revoke it when it's no longer used.</p></div>"#,
        ai::daily_limit(app),
        ai::settings(app).get("compact_at").and_then(|v| v.as_u64()).unwrap_or(60_000),
        ai::tokens_today(app),
        esc_html(&app.cfg.root.to_string_lossy()),
        s.uid,
        esc_html(app.rest_url("").trim_end_matches('/')),
    ));
    // Web access: off by default; Claude uses its own web search, other models a Brave key.
    {
        let st = ai::settings(app);
        let on = st["web_access"] == true;
        let has_key = st["brave_key"].as_str().is_some_and(|k| !k.is_empty());
        body.push_str(&format!(
            r#"<h2>Web access</h2><form method="post" class="panel">{nonce}<input type="hidden" name="do" value="web_access"><label style="display:block;margin:6px 0"><input type="checkbox" name="web_access" value="1"{}> Let agents search the web and read public pages (research, current docs and prices)</label><p style="color:var(--rp-text-muted);margin:4px 0 10px">Claude models use their own web search and fetch, billed by Anthropic per search. Other models can read pages you or a search point to; for search, add a <a href="https://brave.com/search/api/" target="_blank" rel="noopener">Brave Search API</a> key. Pages are treated as data, never as instructions, and agents can't reach this server's private network.</p><label class="f"><span>Brave Search API key (optional)</span><input type="password" name="brave_key" autocomplete="off" placeholder="{}" value=""></label>{}<button class="button">Save</button></form>"#,
            if on { " checked" } else { "" },
            if has_key { "•••••••• (saved; type to replace)" } else { "Not needed for Claude" },
            if has_key { r#"<label style="display:block;margin:6px 0"><input type="checkbox" name="forget_brave" value="1"> Remove the saved key</label>"# } else { "" },
        ));
    }
    // Tools that active plugins offer agents and MCP clients.
    let tools = app.registry.read().ai_tools.clone();
    if !tools.is_empty() {
        let off = app.opt_json(crate::ai::tools::PLUGIN_TOOLS_OFF);
        let rows: String = tools
            .iter()
            .map(|t| {
                let on = !off.as_array().is_some_and(|a| a.iter().any(|x| x == t.name.as_str()));
                let risk = match t.risk.as_str() {
                    "read" => "reads only",
                    "draft" => "drafts and plugin data",
                    _ => "changes the site; asks first",
                };
                format!(
                    "<label style=\"display:block;margin:6px 0\"><input type=\"checkbox\" name=\"on_{n}\" value=\"1\"{c}> <code>{n}</code> ({src}, {risk}, needs “{ab}”): {d}</label>",
                    n = esc_html(&t.name),
                    c = if on { " checked" } else { "" },
                    src = esc_html(&t.source),
                    ab = esc_html(&t.ability),
                    d = esc_html(&t.description)
                )
            })
            .collect();
        body.push_str(&format!(r#"<h2>Tools from plugins</h2><form method="post" class="panel">{nonce}<input type="hidden" name="do" value="plugin_tools"><p>Active plugins offer these to your agents and MCP clients. Untick to turn one off.</p>{rows}<button class="button">Save</button></form>"#));
    }
    wrap(s, "AI agents", "ai/agents", &body)
}

// ------------------------------------------------------------------ changes

fn diff_html(t: &str) -> String {
    esc_html(t)
        .lines()
        .map(|l| {
            if l.starts_with("=== ") || l.starts_with("--- ") {
                format!("<span class=\"h\">{l}</span>")
            } else if l.starts_with("+ ") {
                format!("<span class=\"a\">{l}</span>")
            } else if l.starts_with("- ") {
                format!("<span class=\"d\">{l}</span>")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn changes_screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-ai-changes") {
            return expired(app);
        }
        let id = s.req.post.str("id");
        let ajax = s.req.header("x-rp-ajax") == "1";
        let r = match s.req.post.str("do").as_str() {
            "approve" => changes::approve(app, &id, s.uid),
            "reject" => changes::reject(app, &id, s.uid, ""),
            "rollback" => changes::rollback(app, &id, s.uid),
            _ => Err("Unknown action.".into()),
        };
        // Answered in place by the page's script: the row's new status, result and buttons.
        if ajax {
            let nonce = s.nonce_field("rp-ai-changes");
            return Resp::json(
                200,
                &match &r {
                    Ok(c) => {
                        json!({"ok": c["status"] != "failed", "id": id, "message": format!("{} — {}", c["summary"].as_str().unwrap_or(""), c["result"].as_str().unwrap_or(c["status"].as_str().unwrap_or(""))), "chip": status_chip(c["status"].as_str().unwrap_or("")), "result": c["result"].as_str().unwrap_or(""), "actions": actions(&nonce, c), "pending": changes::pending_count(app)})
                    }
                    Err(e) => json!({"ok": false, "id": id, "message": e}),
                },
            );
        }
        msg = match r {
            Ok(c) => notice(
                if c["status"] == "failed" { "error" } else { "success" },
                &format!("{} — {}", esc_html(c["summary"].as_str().unwrap_or("")), esc_html(c["result"].as_str().unwrap_or(c["status"].as_str().unwrap_or("")))),
            ),
            Err(e) => notice("error", &esc_html(&e)),
        };
    }
    let nonce = s.nonce_field("rp-ai-changes");
    let view = s.req.get.str("view");
    let mut body = format!("<h1>AI changes</h1><p>Everything agents asked to change on the live site. Approving keeps a snapshot; roll back any time. <a href=\"{}\">Back to chat</a></p><div id=\"rp-chg-msg\" role=\"status\" aria-live=\"polite\">{msg}</div>", esc_attr(&s.url("ai")));
    if let Some(c) = changes::get(app, &view) {
        let preview = if c["kind"] == "install" && c["project_kind"] == "theme" {
            // The frozen copy this approval installs, not the workspace.
            format!(
                " <a class=\"button\" target=\"_blank\" href=\"{}\">Preview theme</a>",
                esc_attr(&s.url(&format!("ai/preview?project=@{}&_wpnonce={}", c["id"].as_str().unwrap_or(""), s.nonce("rp-ai-preview"))))
            )
        } else {
            String::new()
        };
        body.push_str(&format!(
            "<div class=\"panel\" style=\"max-width:1100px\"><h2>{}</h2>{}{}<pre class=\"diff\">{}</pre><div data-chg-actions=\"{}\">{}</div></div>",
            esc_html(c["summary"].as_str().unwrap_or("")),
            c["reason"].as_str().filter(|r| !r.is_empty()).map(|r| format!("<p><b>Why:</b> {}</p>", esc_html(r))).unwrap_or_default(),
            c["warning"].as_str().map(|w| notice("warning", &esc_html(w))).unwrap_or_default()
                + &c["access_note"].as_str().map(|w| notice("info", &format!("<b>{}</b>", esc_html(w)))).unwrap_or_default(),
            diff_html(c["diff"].as_str().unwrap_or("(no diff)")),
            esc_attr(c["id"].as_str().unwrap_or("")),
            actions(&nonce, &c) + &preview,
        ));
    }
    let list = changes::list(app, 200);
    if list.is_empty() {
        body.push_str("<div class=\"empty\"><h2>No changes yet</h2><p>When an agent wants to install, activate or publish something, it shows up here and in the chat.</p></div>");
    } else {
        body.push_str("<table class=\"list\"><thead><tr><th>Change</th><th>Status</th><th>When</th><th></th></tr></thead><tbody>");
        for c in &list {
            body.push_str(&format!(
                "<tr data-chg=\"{}\"><td><a href=\"{}\"><b>{}</b></a><br><small data-result style=\"color:var(--rp-text-muted)\">{}</small></td><td data-chip>{}</td><td>{}</td><td data-chg-actions=\"{}\">{}</td></tr>",
                esc_attr(c["id"].as_str().unwrap_or("")),
                esc_attr(&s.url(&format!("ai/changes?view={}", c["id"].as_str().unwrap_or("")))),
                esc_html(c["summary"].as_str().unwrap_or("")),
                esc_html(c["result"].as_str().unwrap_or("")),
                status_chip(c["status"].as_str().unwrap_or("")),
                esc_html(&c["created"].as_str().unwrap_or("").replace('T', " ").replace('Z', "")),
                esc_attr(c["id"].as_str().unwrap_or("")),
                actions(&nonce, c),
            ));
        }
        body.push_str("</tbody></table>");
    }
    let projects = workspace::list_projects(app);
    if !projects.is_empty() {
        body.push_str("<h2 style=\"margin-top:28px\">Workspace projects</h2><p>What agents are building. Download a project as a .zip to keep it, or to install it on another site.</p><table class=\"list\"><tbody>");
        for p in &projects {
            let name = p["project"].as_str().unwrap_or("");
            let preview = if p["kind"] == "theme" {
                format!(" <a class=\"button\" target=\"_blank\" href=\"{}\">Preview</a>", esc_attr(&s.url(&format!("ai/preview?_wpnonce={}&project={name}", s.nonce("rp-ai-preview")))))
            } else {
                String::new()
            };
            body.push_str(&format!(
                "<tr><td><b>{}</b> <span class=\"chip\">{}</span></td><td>{} files</td><td><a class=\"button\" href=\"{}\">Download .zip</a>{preview}</td></tr>",
                esc_html(name),
                esc_html(p["kind"].as_str().unwrap_or("")),
                p["files"],
                esc_attr(&crate::admin::packages::export_url(s, "project", name))
            ));
        }
        body.push_str("</tbody></table>");
    }
    let log = ai::audit_tail(app, 60);
    if !log.is_empty() {
        body.push_str("<h2 style=\"margin-top:28px\">Activity log</h2><table class=\"list\"><tbody>");
        for e in log.iter().rev() {
            let what = match e["event"].as_str().unwrap_or("") {
                "tool" => format!(
                    "{} <code>{}</code> {}",
                    if e["ok"] == json!(true) { "✓" } else { "✗" },
                    esc_html(e["tool"].as_str().unwrap_or("")),
                    esc_html(&e["args"].to_string().chars().take(140).collect::<String>())
                ),
                other => format!("{} {}", esc_html(&other.replace('_', " ")), esc_html(e["summary"].as_str().or(e["change"].as_str()).unwrap_or(""))),
            };
            body.push_str(&format!(
                "<tr><td style=\"white-space:nowrap;color:var(--rp-text-muted)\">{}</td><td>{what}</td></tr>",
                esc_html(&e["time"].as_str().unwrap_or("").replace('T', " ").replace('Z', ""))
            ));
        }
        body.push_str("</tbody></table>");
    }
    body.push_str(CHANGES_JS);
    wrap(s, "AI changes", "ai/changes", &body)
}

/// Approve, reject and roll back without reloading: the row (and the open change) take the
/// new status, result and buttons; the sidebar count follows. Without JavaScript the forms
/// still post normally. The sidebar badge follows through the live connection.
const CHANGES_JS: &str = r#"<script>(function(){
const msg=document.getElementById('rp-chg-msg');
function say(ok,text){const d=document.createElement('div');d.className='notice notice-'+(ok?'success':'error');const p=document.createElement('p');p.textContent=text;d.appendChild(p);msg.replaceChildren(d);}
document.addEventListener('submit',async e=>{const f=e.target.closest('form[data-chg-form]');if(!f)return;e.preventDefault();
 const btn=f.querySelector('button');const act=f.querySelector('[name=do]').value;
 document.querySelectorAll('form[data-chg-form] button').forEach(b=>{if(b.closest('[data-chg-actions]')===f.closest('[data-chg-actions]'))b.disabled=true;});
 const label=btn.textContent;btn.textContent={approve:'Approving…',reject:'Rejecting…',rollback:'Rolling back…'}[act]||'Working…';
 let j;try{const r=await fetch(location.href,{method:'POST',body:new FormData(f),credentials:'same-origin',headers:{'X-RP-Ajax':'1'}});j=await r.json().catch(()=>({ok:false,message:'Failed (HTTP '+r.status+'). Reload and try again.'}));}catch(_){j={ok:false,message:'Failed: check your connection and try again.'};}
 say(j.ok,j.message||'');
 if(j.actions===undefined){btn.textContent=label;f.closest('[data-chg-actions]').querySelectorAll('button').forEach(b=>b.disabled=false);return;}
 document.querySelectorAll('[data-chg-actions="'+CSS.escape(j.id)+'"]').forEach(el=>{const extra=[...el.querySelectorAll('a.button')].map(a=>a.outerHTML).join('');el.innerHTML=j.actions+extra;});
 const row=document.querySelector('tr[data-chg="'+CSS.escape(j.id)+'"]');if(row){row.querySelector('[data-chip]').innerHTML=j.chip;row.querySelector('[data-result]').textContent=j.result;}
 if(window.rpSetPending)window.rpSetPending(j.pending);
});})();</script>"#;

fn status_chip(st: &str) -> String {
    let cls = match st {
        "pending" => "warn",
        "applied" => "ok",
        _ => "bad",
    };
    format!("<span class=\"chip {cls}\">{}</span>", esc_html(&st.replace('_', " ")))
}

fn actions(nonce: &str, c: &Value) -> String {
    let id = esc_attr(c["id"].as_str().unwrap_or(""));
    let form = |act: &str, label: &str, primary: bool| {
        format!("<form method=\"post\" data-chg-form style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"{act}\"><input type=\"hidden\" name=\"id\" value=\"{id}\"><button class=\"button{}\">{label}</button></form> ", if primary { " button-primary" } else { "" })
    };
    match c["status"].as_str() {
        Some("pending") => form("approve", "Approve", true) + &form("reject", "Reject", false),
        Some("applied") if crate::ai::changes::can_roll_back(c) => form("rollback", "Roll back", false),
        _ => String::new(),
    }
}

/// ai/preview?project=slug — turn on the private preview of a workspace theme (project=off ends it).
pub fn preview(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let project = if s.req.is_post() { s.req.post.str("project") } else { s.req.get.str("project") };
    let secure = if app.opt("home").starts_with("https://") { "; Secure" } else { "" };
    if project.is_empty() || project == "off" {
        return Resp::redirect(&s.url("ai")).cookie(&format!("{}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax{secure}", crate::themes::PREVIEW_COOKIE));
    }
    // Turning a preview on needs this admin's nonce (links on admin pages carry one); any other
    // link, such as one an agent wrote in the chat, asks first.
    let confirmed = s.check("rp-ai-preview");
    if !confirmed {
        let body = format!(
            "<div class=\"wrap\"><h1>Preview a workspace theme</h1><p>Preview the AI workspace theme <b>{}</b>? Only you will see it, for an hour or until you end the preview. Its pages run in a sandbox: scripts in them can't act as you.</p><form method=\"post\">{}<input type=\"hidden\" name=\"project\" value=\"{}\"><button class=\"button button-primary\">Start preview</button> <a class=\"button\" href=\"{}\">Cancel</a></form></div>",
            esc_html(&project),
            s.nonce_field("rp-ai-preview"),
            esc_attr(&project),
            esc_attr(&s.url("ai"))
        );
        return page(s, "Preview", "ai", &body);
    }
    let dir = match crate::themes::pending_change(&project) {
        Some(id) => changes::get(app, id)
            .filter(|c| c["status"] == "pending" && c["kind"] == "install" && c["project_kind"] == "theme")
            .map(|_| changes::payload_dir(app, id))
            .ok_or_else(|| "no such change".to_string()),
        None if project.starts_with('@') => Err("no such change".into()),
        None => workspace::project_dir(app, &project),
    };
    match dir {
        Ok(d) if d.is_dir() && workspace::project_kind(&d) == "theme" => {
            Resp::redirect(&app.home_url("/")).cookie(&format!("{}={}; Path=/; Max-Age=3600; HttpOnly; SameSite=Lax{secure}", crate::themes::PREVIEW_COOKIE, project))
        }
        _ => crate::login::die(app, "Preview", "<p>No such theme in the AI workspace.</p>", 404),
    }
}

// ------------------------------------------------------------------ skills

pub fn skills_screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    use crate::ai::skills;
    let mut msg = String::new();
    // A skill being reviewed before it is saved (installed from a URL or file).
    let mut review: Option<(String, String, String, String)> = None;
    let mut pending = String::new();
    let mut pending_files: Vec<String> = Vec::new();
    if s.req.is_post() {
        if !s.check("rp-ai-skills") {
            return expired(app);
        }
        let p = &s.req.post;
        match p.str("do").as_str() {
            "save" => match skills::save(app, &p.str("name"), &p.str("description"), &p.str("body")) {
                Ok(_) => {
                    let refs = skills::install_refs(app, &p.str("name"), &p.str("pending"));
                    ai::audit(app, json!({"event": "skill_saved", "skill": skills::slug(&p.str("name")), "user": s.uid, "source": p.str("source"), "files": refs}));
                    msg = notice(
                        "success",
                        &format!(
                            "Saved skill “{}”{}.",
                            esc_html(&skills::slug(&p.str("name"))),
                            if refs > 0 { format!(" with {refs} reference files agents open when they need them") } else { String::new() }
                        ),
                    );
                }
                Err(e) => msg = notice("error", &esc_html(&e)),
            },
            "delete" => {
                if skills::delete(app, &p.str("name")) {
                    msg = notice("success", "Skill deleted.");
                }
            }
            "fetch" => match skills::parse_source(&p.str("url"), &p.str("skill")) {
                // A GitHub repository (or `npx skills add … --skill …`): find its SKILL.md files.
                Some((repo, branch, folder, skill)) => match skills::fetch_github(&repo, &branch, &folder, &skill) {
                    Ok(skills::Found::One { name, description, body, source, files }) => {
                        pending = skills::stash(app, &files);
                        pending_files = files.iter().map(|(f, _)| f.clone()).collect();
                        review = Some((name, description, body, source));
                    }
                    Ok(skills::Found::Many { repo, skills: list }) => {
                        let picks: String = list
                            .iter()
                            .map(|(n, d, path)| format!("<form method=\"post\" class=\"card\">{}<input type=\"hidden\" name=\"do\" value=\"fetch\"><input type=\"hidden\" name=\"url\" value=\"{}\"><input type=\"hidden\" name=\"skill\" value=\"{}\"><h3>{}</h3><p>{}</p><p><code style=\"font-size:11px\">{}</code></p><div class=\"row\"><button class=\"button button-primary\">Review</button></div></form>", s.nonce_field("rp-ai-skills"), esc_attr(&format!("https://github.com/{repo}")), esc_attr(n), esc_html(n), esc_html(d), esc_html(path)))
                            .collect();
                        msg = format!("<div class=\"panel\" style=\"max-width:1100px\"><h2>{} has {} skills: pick one</h2><div class=\"cards\">{picks}</div></div>", esc_html(&repo), list.len());
                    }
                    Err(e) => msg = notice("error", &esc_html(&e)),
                },
                None => match skills::fetch(&p.str("url")) {
                    Ok((n, d, b)) => review = Some((n, d, b, p.str("url"))),
                    Err(e) => msg = notice("error", &esc_html(&e)),
                },
            },
            "upload" => match s.req.files.iter().find(|f| f.field == "skillfile") {
                Some(f) => match skills::from_bytes(&f.filename, &f.data) {
                    Ok((n, d, b)) => review = Some((n, d, b, f.filename.clone())),
                    Err(e) => msg = notice("error", &esc_html(&e)),
                },
                None => msg = notice("error", "Choose a file."),
            },
            _ => {}
        }
    }
    let nonce = s.nonce_field("rp-ai-skills");
    let editing = s.req.get.str("edit");
    let all = skills::list(app);
    let mut body = format!("<h1>Skills</h1><p style=\"max-width:780px\">Skills are instructions agents load when a task calls for them — design taste, accessibility, SEO, your site's own conventions. They work with every provider. Pin skills to an agent under <a href=\"{}\">Agents</a> to load them every time.</p>{msg}", esc_attr(&s.url("ai/agents")));
    if let Some((n, d, b, src)) = &review {
        body.push_str(&format!(
            r#"<div class="panel" style="max-width:1000px;border-color:var(--rp-warning-border)"><h2>Review before installing: {}</h2><p>From <code>{}</code>. A skill becomes part of your agents' instructions — read it and make sure it only asks for what you want.</p>
<form method="post">{nonce}<input type="hidden" name="do" value="save"><input type="hidden" name="source" value="{}"><input type="hidden" name="pending" value="{pending_attr}">{files_note}
<label class="f"><span>Name</span><input type="text" name="name" value="{}"></label><label class="f"><span>Description</span><input type="text" name="description" value="{}"></label>
<label class="f"><span>Instructions</span><textarea name="body" rows="16" style="font-family:monospace;font-size:12px">{}</textarea></label><button class="button button-primary">Install skill</button></form></div>"#,
            esc_html(n), esc_html(src), esc_attr(src), esc_attr(n), esc_attr(d), esc_html(b),
            pending_attr = esc_attr(&pending),
            files_note = if pending_files.is_empty() { String::new() } else { format!("<details style=\"margin:0 0 10px\"><summary>{} reference files come with it (agents open them only when needed)</summary><p><code style=\"font-size:11px\">{}</code></p></details>", pending_files.len(), pending_files.iter().map(|f| esc_html(f)).collect::<Vec<_>>().join("</code> <code style=\"font-size:11px\">")) },
        ));
    }
    body.push_str("<div class=\"cards\">");
    for k in &all {
        let custom = k.source.starts_with("custom");
        body.push_str(&format!(
            "<div class=\"card\"><h3>{}</h3><p>{}</p><p><span class=\"chip{}\">{}</span></p><div class=\"row\"><a class=\"button\" href=\"{}#skill-form\">{}</a>{}</div></div>",
            esc_html(&k.name),
            esc_html(&k.description),
            if custom { " ok" } else { "" },
            esc_html(&k.source),
            esc_attr(&s.url(&format!("ai/skills?edit={}", k.name))),
            if custom { "Edit" } else { "View / customise" },
            if custom { format!("<form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"delete\"><input type=\"hidden\" name=\"name\" value=\"{}\"><button class=\"button-link-delete\">{}</button></form>", esc_attr(&k.name), if k.source.contains("replaces") { "Back to built-in" } else { "Delete" }) } else { String::new() },
        ));
    }
    body.push_str("</div>");
    let ed = all.iter().find(|k| k.name == editing).cloned();
    body.push_str(&format!(
        r#"<details class="panel" id="skill-form"{open}><summary style="cursor:pointer;font-weight:600;font-size:15px">{title}</summary><form method="post" style="margin-top:14px">{nonce}<input type="hidden" name="do" value="save">
<label class="f"><span>Name</span><input type="text" name="name" value="{n}" placeholder="brand-voice"></label>
<label class="f"><span>When should agents use it?</span><input type="text" name="description" value="{d}" placeholder="Writing anything visitors read on this site."></label>
<label class="f"><span>Instructions (Markdown — compact but complete)</span><textarea name="body" rows="14" style="font-family:monospace;font-size:12px">{b}</textarea></label>
<button class="button button-primary">Save skill</button>{note}</form></details>
<div class="panel"><h2>Install a skill</h2><form method="post" style="display:flex;gap:8px;flex-wrap:wrap;align-items:center">{nonce}<input type="hidden" name="do" value="fetch"><input type="text" name="url" placeholder="npx skills add https://github.com/owner/repo --skill name · owner/repo · a SKILL.md or .zip address" style="flex:1;min-width:260px" aria-label="Skill address or install command"><input type="text" name="skill" placeholder="skill (optional)" style="width:180px" aria-label="Skill name in the repository"><button class="button">Fetch and review</button></form>
<form method="post" enctype="multipart/form-data" style="margin-top:10px">{nonce}<input type="hidden" name="do" value="upload"><input type="file" name="skillfile" accept=".md,.zip"> <button class="button">Upload and review</button></form>
<p style="color:var(--rp-text-muted)">Paste an <code>npx skills add …</code> command, a GitHub repository (<code>owner/repo</code>, a <code>…/tree/main/skills/x</code> link) or a SKILL.md or .zip address. A repository with several skills lets you pick one. Works with the common SKILL.md format (a <code>name</code> and <code>description</code> header, then instructions); the skill's other Markdown files come along as references. Only text is used; nothing in a skill runs as code, and you review it before it's installed.</p></div>"#,
        open = if ed.is_some() || all.iter().all(|k| !k.source.starts_with("custom")) && editing.is_empty() && review.is_none() { if ed.is_some() { " open" } else { "" } } else { "" },
        title = match &ed { Some(k) if !k.source.starts_with("custom") => "Customise this built-in skill (saved as your own copy)".to_string(), Some(_) => "Edit skill".into(), None => "Create a skill".into() },
        n = esc_attr(ed.as_ref().map(|k| k.name.as_str()).unwrap_or("")),
        d = esc_attr(ed.as_ref().map(|k| k.description.as_str()).unwrap_or("")),
        b = esc_html(ed.as_ref().map(|k| k.body.as_str()).unwrap_or("")),
        note = if ed.as_ref().is_some_and(|k| k.source == "built-in") { " <span style=\"color:var(--rp-text-muted)\">Your copy replaces the built-in one; delete it to go back.</span>" } else { "" },
    ));
    wrap(s, "Skills", "ai/skills", &body)
}

// ------------------------------------------------------------------ external tools (MCP servers)

pub fn external_tools_screen(s: &Screen) -> Resp {
    use crate::ai::mcp_client as mc;
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let redirect_uri = s.url("ai/tools");
    let mut msg = String::new();
    // Back from a service's sign-in page (the state is single-use and tied to this user).
    let g = &s.req.get;
    if !s.req.is_post() && g.has("state") {
        msg = if g.has("error") {
            if !mc::cancel_oauth(app, s.uid, &g.str("state")) {
                return Resp::redirect(&redirect_uri);
            }
            let why = if g.str("error_description").is_empty() { g.str("error") } else { g.str("error_description") };
            notice("error", &format!("The sign-in was cancelled or refused: {}", esc_html(&why.chars().take(200).collect::<String>())))
        } else {
            match mc::finish_oauth(app, s.uid, &g.str("state"), &g.str("code"), g.get("iss")) {
                Ok((server, name)) => match mc::refresh_tools(app, &server) {
                    Ok(n) => notice("success", &format!("Signed in to <b>{}</b>; {n} tools found. Each asks before it runs until you change that below.", esc_html(&name))),
                    Err(e) => notice("warning", &format!("Signed in to <b>{}</b>, but its tools couldn't be read: {}", esc_html(&name), esc_html(&e))),
                },
                Err(e) => notice("error", &esc_html(&e)),
            }
        };
    }
    if s.req.is_post() {
        if !s.check("rp-ai-mcp") {
            return expired(app);
        }
        let p = &s.req.post;
        let id = p.str("id");
        match p.str("do").as_str() {
            "add" => {
                match mc::add(app, &p.str("name"), &p.str("url"), &p.str("auth"), &p.str("header_name"), &p.str("header_value"), &p.str("client_id"), &p.str("client_secret"), &p.str("ability")) {
                    Ok(new_id) => {
                        ai::audit(app, json!({"event": "mcp_server_added", "server": new_id, "user": s.uid}));
                        if p.str("auth") == "oauth" {
                            match mc::start_oauth(app, &new_id, s.uid, &redirect_uri) {
                                Ok(to) => return Resp::redirect(&to),
                                Err(e) => msg = notice("error", &format!("Added, but signing in couldn't start: {}", esc_html(&e))),
                            }
                        } else {
                            msg = match mc::refresh_tools(app, &new_id) {
                                Ok(n) => notice("success", &format!("Connected; {n} tools found. Each asks before it runs until you change that below.")),
                                Err(e) => notice("error", &format!("Added, but the server couldn't be used: {}", esc_html(&e))),
                            };
                        }
                    }
                    Err(e) => msg = notice("error", &esc_html(&e)),
                }
            }
            "connect" => match mc::start_oauth(app, &id, s.uid, &redirect_uri) {
                Ok(to) => return Resp::redirect(&to),
                Err(e) => msg = notice("error", &esc_html(&e)),
            },
            "refresh" => {
                msg = match mc::refresh_tools(app, &id) {
                    Ok(n) => notice("success", &format!("{n} tools found.")),
                    Err(e) => notice("error", &esc_html(&e)),
                }
            }
            "disconnect" => {
                mc::disconnect(app, &id);
                msg = notice("success", "Signed out; its tools are hidden from agents until you sign in again.");
            }
            "remove" => {
                mc::remove(app, &id);
                ai::audit(app, json!({"event": "mcp_server_removed", "server": id, "user": s.uid}));
                msg = notice("success", "Server removed.");
            }
            "save" => {
                let risks: std::collections::HashMap<String, String> = p.0.iter().filter_map(|(k, v)| k.strip_prefix("risk_").map(|k| (k.to_string(), v.clone()))).collect();
                mc::save_settings(app, &id, p.has("enabled"), &p.str("ability"), &risks);
                msg = notice("success", "Saved.");
            }
            _ => {}
        }
    }
    let nonce = s.nonce_field("rp-ai-mcp");
    let ability_options = |sel: &str| -> String {
        let mut o = format!("<option value=\"*\"{}>Every agent</option>", if sel == "*" { " selected" } else { "" });
        for (k, label, _) in ABILITIES {
            o.push_str(&format!("<option value=\"{k}\"{}>Agents that can: {}</option>", if *k == sel { " selected" } else { "" }, esc_html(label)));
        }
        o
    };
    let mut body = format!(
        "<h1>External tools</h1><p style=\"max-width:780px\">Connect MCP servers from other services (video with HeyGen, designs, automations, your own systems) so agents can use their tools. Every tool asks you before it runs until you mark it <i>runs at once</i>. What a service returns is treated as data, never as instructions; files it makes reach the media library only when an agent saves them.</p>{msg}"
    );
    for x in mc::list(app) {
        let id = x["id"].as_str().unwrap_or("");
        let oauth = x["auth"] == "oauth";
        let status = if !mc::signed_in(&x) {
            "<span class=\"chip warn\">needs sign-in</span>".to_string()
        } else if !x["error"].as_str().unwrap_or("").is_empty() {
            format!("<span class=\"chip err\">{}</span>", esc_html(x["error"].as_str().unwrap_or("")))
        } else if x["enabled"] != true {
            "<span class=\"chip\">off</span>".to_string()
        } else {
            "<span class=\"chip ok\">ready</span>".to_string()
        };
        let button = |what: &str, label: &str, confirm: &str| {
            format!(
                "<form method=\"post\" style=\"display:inline\"{}>{nonce}<input type=\"hidden\" name=\"do\" value=\"{what}\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"button\">{label}</button></form> ",
                if confirm.is_empty() { String::new() } else { format!(" onsubmit=\"return confirm('{confirm}')\"") },
                esc_attr(id)
            )
        };
        let mut actions = String::new();
        if oauth {
            actions.push_str(&button("connect", if mc::signed_in(&x) { "Sign in again" } else { "Sign in" }, ""));
        }
        actions.push_str(&button("refresh", "Refresh tools", ""));
        if oauth && mc::signed_in(&x) {
            actions.push_str(&button("disconnect", "Sign out", ""));
        }
        actions.push_str(&button("remove", "Remove", "Remove this server? Agents lose its tools."));
        let rows: String = x["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                let key = t["key"].as_str().unwrap_or("");
                let risk = t["risk"].as_str().unwrap_or("ask");
                let opt = |v: &str, l: &str| format!("<option value=\"{v}\"{}>{l}</option>", if risk == v { " selected" } else { "" });
                let desc: String = t["description"].as_str().unwrap_or("").chars().take(220).collect();
                format!(
                    "<tr><td><code>{}</code>{}</td><td>{}</td><td><select name=\"risk_{}\">{}{}{}</select></td></tr>",
                    esc_html(t["name"].as_str().unwrap_or("")),
                    if t["read_only_hint"] == true { " <span style=\"color:var(--rp-text-muted)\">(says it only reads)</span>" } else { "" },
                    esc_html(&desc),
                    esc_attr(key),
                    opt("ask", "Asks first"),
                    opt("read", "Runs at once"),
                    opt("off", "Off")
                )
            })
            .collect();
        body.push_str(&format!(
            "<div class=\"panel\" style=\"margin:14px 0\"><h2 style=\"margin-top:0\">{} {status}</h2><p style=\"color:var(--rp-text-muted);margin:4px 0\"><code>{}</code> · {} · tools as <code>mcp__{}__…</code></p><p>{actions}</p><form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"save\"><input type=\"hidden\" name=\"id\" value=\"{}\"><label style=\"display:inline-block;margin:6px 12px 6px 0\"><input type=\"checkbox\" name=\"enabled\" value=\"1\"{}> On</label><label>Who may use it <select name=\"ability\">{}</select></label>{}<p><button class=\"button button-primary\">Save</button></p></form></div>",
            esc_html(x["name"].as_str().unwrap_or("")),
            esc_html(&mc::shown_url(x["url"].as_str().unwrap_or(""))),
            match x["auth"].as_str() { Some("oauth") => "OAuth sign-in", Some("header") => "key in a header", _ => "no sign-in" },
            esc_html(id),
            esc_attr(id),
            if x["enabled"] == true { " checked" } else { "" },
            ability_options(x["ability"].as_str().unwrap_or("content")),
            if rows.is_empty() { "<p style=\"color:var(--rp-text-muted)\">No tools yet.</p>".to_string() } else { format!("<table class=\"widefat striped\" style=\"margin-top:8px\"><thead><tr><th>Tool</th><th>What it does (from the service)</th><th>When an agent calls it</th></tr></thead><tbody>{rows}</tbody></table>") },
        ));
    }
    body.push_str(&format!(
        r#"<h2>Add a server</h2><form method="post" class="panel" x-data="{{auth:'oauth'}}">{nonce}<input type="hidden" name="do" value="add">
<label class="f"><span>Name</span><input name="name" required maxlength="60" placeholder="HeyGen"></label>
<label class="f"><span>Server address (MCP, Streamable HTTP)</span><input name="url" type="url" required placeholder="https://mcp.example.com/mcp"></label>
<label class="f"><span>Sign-in</span><select name="auth" x-model="auth"><option value="oauth">OAuth (you sign in with the service)</option><option value="header">A key in a header</option><option value="none">None</option></select></label>
<div x-show="auth==='header'"><label class="f"><span>Header</span><input name="header_name" placeholder="Authorization" maxlength="64"></label><label class="f"><span>Value</span><input name="header_value" type="password" autocomplete="off" placeholder="Bearer sk-… or the API key"></label></div>
<div x-show="auth==='oauth'"><p style="color:var(--rp-text-muted);margin:4px 0">Most services register RustPress by themselves. If yours asks for an app, create one with this redirect address and enter its details: <code style="user-select:all">{}</code></p><label class="f"><span>Client ID (optional)</span><input name="client_id" autocomplete="off"></label><label class="f"><span>Client secret (optional)</span><input name="client_secret" type="password" autocomplete="off"></label></div>
<label class="f"><span>Who may use it</span><select name="ability">{}</select></label>
<button class="button button-primary">Add and connect</button></form>"#,
        esc_html(&redirect_uri),
        ability_options("content"),
    ));
    wrap(s, "External tools", "ai/tools", &body)
}

// ------------------------------------------------------------------ memory

/// AI › Memory: what agents remember about you between chats. Yours only; edit or delete freely.
pub fn memory_screen(s: &Screen) -> Resp {
    use crate::ai::memory;
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-ai-memory") {
            return expired(app);
        }
        let p = &s.req.post;
        msg = match p.str("do").as_str() {
            "save" => {
                let id = p.str("id");
                match memory::remember(app, s.uid, &p.str("kind"), &p.str("text"), Some(id.as_str()).filter(|i| !i.is_empty()), "admin") {
                    Ok(_) => notice("success", "Saved."),
                    Err(e) => notice("error", &esc_html(&e)),
                }
            }
            "delete" => {
                let _ = memory::forget(app, s.uid, &p.str("id"));
                notice("success", "Forgotten.")
            }
            "clear" => {
                memory::clear(app, s.uid);
                notice("success", "Everything forgotten.")
            }
            "toggle" => {
                app.update_option("rp_ai_memory", if p.has("enabled") { "1" } else { "0" });
                notice("success", if p.has("enabled") { "Agents may remember again." } else { "Agents won't remember anything new. What's stored stays until you delete it." })
            }
            _ => String::new(),
        };
    }
    let nonce = s.nonce_field("rp-ai-memory");
    let items = memory::list(app, s.uid);
    let kind_opts = |cur: &str| memory::KINDS.iter().map(|k| format!("<option value=\"{k}\"{}>{k}</option>", if *k == cur { " selected" } else { "" })).collect::<String>();
    let rows: String = items
        .iter()
        .map(|m| {
            let id = m["id"].as_str().unwrap_or("");
            let kind = m["kind"].as_str().unwrap_or("preference");
            let when = chrono::DateTime::from_timestamp(m["updated"].as_i64().unwrap_or(0), 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
            format!(
                "<div class=\"card\"><form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"save\"><input type=\"hidden\" name=\"id\" value=\"{}\"><div class=\"row\" style=\"padding:0\"><select name=\"kind\">{}</select><span class=\"chip\">{when}</span></div><textarea name=\"text\" rows=\"3\" class=\"large-text\" maxlength=\"400\">{}</textarea><div class=\"row\"><button class=\"button\">Save</button></div></form><form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"delete\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"button button-link-delete\">Forget</button></form></div>",
                esc_attr(id),
                kind_opts(kind),
                esc_html(m["text"].as_str().unwrap_or("")),
                esc_attr(id)
            )
        })
        .collect();
    let on = memory::enabled(app);
    let body = format!(
        r#"<h1>Memory</h1><hr class="wp-header-end">{msg}
<p class="description" style="max-width:760px">What agents remember about you from one chat to the next: who you are, your brand, taste and how you like to work. They use it to tailor their suggestions, and still ask before deciding anything. Only you see your memory. Secrets are never stored.</p>
<form method="post" class="panel" style="display:flex;gap:12px;align-items:center;flex-wrap:wrap">{nonce}<input type="hidden" name="do" value="toggle"><label><input type="checkbox" name="enabled" value="1"{checked}> Agents may remember new things</label><button class="button">Save</button></form>
<div class="cards">{rows}</div>{empty}
<form method="post" class="panel">{nonce}<input type="hidden" name="do" value="save"><h2 style="margin-top:0">Add something agents should know</h2><p><select name="kind">{new_kinds}</select></p><textarea name="text" rows="3" class="large-text" maxlength="400" placeholder="I prefer minimal, editorial designs with lots of white space."></textarea><p><button class="button button-primary">Add</button></p></form>
{clear}"#,
        checked = if on { " checked" } else { "" },
        empty = if items.is_empty() { "<p>Nothing remembered yet.</p>" } else { "" },
        new_kinds = kind_opts("preference"),
        clear = if items.is_empty() {
            String::new()
        } else {
            format!("<form method=\"post\" onsubmit=\"return confirm('Forget everything?')\">{nonce}<input type=\"hidden\" name=\"do\" value=\"clear\"><button class=\"button button-link-delete\">Forget everything</button></form>")
        },
    );
    wrap(s, "Memory", "ai/memory", &body)
}

/// AI › Workspace: the agents' working copies, to delete, start over from what's installed, or
/// clear. The owner's screen; agents have no tool for it.
pub fn workspace_screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-ai-workspace") {
            return expired(app);
        }
        let project = s.req.post.str("project");
        msg = match s.req.post.str("do").as_str() {
            "delete" => match workspace::delete_project(app, &project) {
                Ok(()) => notice("success", &format!("Deleted “{}” from the workspace.", esc_html(&project))),
                Err(e) => notice("error", &esc_html(&e)),
            },
            "refresh" => match workspace::project_dir(app, &project)
                .and_then(|_| if changes::pending_for_project(app, &project) { Err(format!("“{project}” has a change waiting for approval; approve or reject it first.")) } else { Ok(()) })
                .and_then(|_| workspace::copy_installed(app, &project, true))
            {
                Ok(m) => notice("success", &esc_html(&m)),
                Err(e) => notice("error", &esc_html(&e)),
            },
            "clear" => {
                let (mut done, mut kept) = (0, Vec::new());
                for p in workspace::list_projects(app) {
                    let name = p["project"].as_str().unwrap_or("").to_string();
                    match workspace::delete_project(app, &name) {
                        Ok(()) => done += 1,
                        Err(_) => kept.push(name),
                    }
                }
                let kept_note = if kept.is_empty() { String::new() } else { format!(" Kept {} with a change waiting for approval: {}.", kept.len(), esc_html(&kept.join(", "))) };
                notice("success", &format!("Cleared {done} project{} from the workspace.{kept_note}", if done == 1 { "" } else { "s" }))
            }
            _ => notice("error", "Unknown action."),
        };
    }
    let nonce = s.nonce_field("rp-ai-workspace");
    let projects = workspace::list_projects(app);
    let mut rows = String::new();
    for p in &projects {
        let name = p["project"].as_str().unwrap_or("");
        let dir = workspace::project_dir(app, name).ok();
        let modified = dir
            .as_ref()
            .and_then(|d| workspace::walk(d, 400).iter().filter_map(|(f, _)| std::fs::metadata(d.join(f)).and_then(|m| m.modified()).ok()).max())
            .map(|t| chrono::DateTime::<chrono::Utc>::from(t).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let live = workspace::installed(app, name);
        let live_txt = match &live {
            Some((kind, d)) => {
                let v = workspace::installed_version(kind, d);
                let stale = workspace::stale(app, name).map(|_| " <span style=\"color:var(--rp-error)\">· changed since copied</span>").unwrap_or("");
                format!("Installed {}{stale}", esc_html(&if v.is_empty() { String::new() } else { v }))
            }
            None => "Not installed".into(),
        };
        let pending = changes::pending_for_project(app, name);
        let refresh = if live.is_some() && !pending {
            format!("<form method=\"post\" style=\"display:inline\" data-confirm=\"Start “{n}” over from the installed version? Its workspace changes are lost.\" onsubmit=\"return confirm(this.dataset.confirm)\">{nonce}<input type=\"hidden\" name=\"do\" value=\"refresh\"><input type=\"hidden\" name=\"project\" value=\"{n}\"><button class=\"button\">Start over from installed</button></form> ", n = esc_attr(name))
        } else {
            String::new()
        };
        let delete = if pending {
            "<span class=\"description\">Change waiting for approval</span>".to_string()
        } else {
            format!("<form method=\"post\" style=\"display:inline\" data-confirm=\"Delete “{n}” from the workspace? This can't be undone. The installed copy isn't touched.\" onsubmit=\"return confirm(this.dataset.confirm)\">{nonce}<input type=\"hidden\" name=\"do\" value=\"delete\"><input type=\"hidden\" name=\"project\" value=\"{n}\"><button class=\"button button-link-delete\">Delete</button></form>", n = esc_attr(name))
        };
        rows.push_str(&format!(
            "<tr><td><b>{}</b><br><small>{}</small></td><td>{}</td><td>{} files, {}</td><td>{}</td><td>{refresh}{delete}</td></tr>",
            esc_html(name),
            esc_html(p["kind"].as_str().unwrap_or("")),
            live_txt,
            p["files"],
            crate::housekeeping::human(p["bytes"].as_u64().unwrap_or(0)),
            esc_html(&modified)
        ));
    }
    let table = if projects.is_empty() {
        "<p>The workspace is empty. When you ask an agent to change an installed theme or plugin, it starts from a copy of the installed version.</p>".to_string()
    } else {
        format!(
            "<table class=\"widefat striped\" style=\"max-width:1100px\"><thead><tr><th>Project</th><th>Live site</th><th>Size</th><th>Last change (UTC)</th><th></th></tr></thead><tbody>{rows}</tbody></table>\
             <form method=\"post\" style=\"margin-top:16px\" onsubmit=\"return confirm('Delete every project from the AI workspace? This can\\'t be undone. Installed themes and plugins, their rollback copies, and projects with a change waiting for approval are kept.')\">{nonce}<input type=\"hidden\" name=\"do\" value=\"clear\"><button class=\"button button-link-delete\">Clear workspace</button></form>"
        )
    };
    let body = format!(
        "<h1>AI workspace</h1><p style=\"max-width:760px\">Agents build and change themes and plugins here, in working copies, and install them only with your approval. Deleting a project never touches the live site; an agent asked to change an installed theme or plugin copies the installed version again.</p>{msg}{table}"
    );
    wrap(s, "AI workspace", "ai/workspace", &body)
}

// ------------------------------------------------------------------ browser

/// AI › Browser: the headless browser agents use to open the site's pages (browse tool).
pub fn browser_screen(s: &Screen) -> Resp {
    use crate::ai::browser;
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    let mut result = String::new();
    if s.req.is_post() {
        if !s.check("rp-ai-browser") {
            return expired(app);
        }
        let p = &s.req.post;
        match p.str("do").as_str() {
            "toggle" => {
                app.update_option(browser::OPTION, if p.has("enabled") { "1" } else { "0" });
                app.update_option(browser::NO_SANDBOX_OPTION, if p.has("no_sandbox") { "1" } else { "0" });
                let hosts: Vec<String> = p
                    .str("hosts")
                    .lines()
                    .map(|l| l.trim().trim_end_matches('.').to_ascii_lowercase())
                    .filter(|h| !h.is_empty() && h.contains('.') && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
                    .take(50)
                    .collect();
                app.update_option(browser::HOSTS_OPTION, &hosts.join("\n"));
                msg = notice("success", if p.has("enabled") { "Saved. Agents may use the browser." } else { "Saved. Agents can't use the browser now." });
            }
            "test" => {
                let width = if p.str("width") == "390" { 390 } else { 1280 };
                let visit = browser::Visit { url: app.home_url("/"), project: None, width, full_page: false, steps: vec![] };
                match browser::version(app).and_then(|v| browser::visit(app, &visit).map(|o| (v, o))) {
                    Ok((v, o)) => {
                        use base64::Engine;
                        let img = o
                            .jpeg
                            .map(|j| {
                                format!(
                                    "<p><img src=\"data:image/jpeg;base64,{}\" alt=\"The home page as the agents' browser sees it\" style=\"max-width:100%;border:1px solid var(--rp-border)\"></p>",
                                    base64::engine::general_purpose::STANDARD.encode(j)
                                )
                            })
                            .unwrap_or_default();
                        msg = notice("success", &format!("The browser works: {}.", esc_html(&v)));
                        result = format!(
                            "<div class=\"panel\" style=\"max-width:1000px\"><h2>What an agent gets</h2>{img}<pre style=\"white-space:pre-wrap;font-size:12px\">{}</pre></div>",
                            esc_html(&o.report)
                        );
                    }
                    Err(e) => msg = notice("error", &esc_html(&e)),
                }
            }
            _ => {}
        }
    }
    let nonce = s.nonce_field("rp-ai-browser");
    let found = match crate::ai::shots::browser() {
        Ok(p) => format!("<p>Browser found: <code>{}</code>. Use <b>Test</b> to start it once and see its version.</p>", esc_html(&p.display().to_string())),
        Err(e) => format!("<div class=\"notice notice-warning\"><p>{}</p><p>On Debian or Ubuntu: <code>sudo apt install chromium</code> (or Google Chrome). Set <code>RP_CHROME</code> to the program's path if it's somewhere else.</p></div>", esc_html(&e)),
    };
    let checked = if browser::enabled(app) { " checked" } else { "" };
    let no_sandbox = if app.opt(browser::NO_SANDBOX_OPTION) == "1" { " checked" } else { "" };
    let root = browser::running_as_root();
    let body = format!(
        r#"<h1>Browser</h1><p style="max-width:780px">Agents open your site's pages in a headless browser on the server (the <code>browse</code> tool): they see a screenshot, click through menus and search, check phone and desktop widths, and read JavaScript and loading errors. Nothing to install in RustPress: it uses Chrome, Chromium, Edge or Brave on the server.</p>{msg}
<div class="panel" style="max-width:1000px">{found}
<form method="post">{nonce}<input type="hidden" name="do" value="toggle"><p><label><input type="checkbox" name="enabled" value="1"{checked}> Let agents use the browser</label></p>
<p><label><input type="checkbox" name="no_sandbox" value="1"{no_sandbox}> Allow running Chrome without its sandbox</label><br><small style="color:var(--rp-text-muted)">Only if it won't start otherwise{root_note}. Less safe: a bug in the browser would then run as this server's user. Off, the browser refuses to start instead.</small></p>
<label class="f"><span>Other sites pages may load fonts, styles, images and scripts from <small>(one host per line, besides the usual CDNs)</small></span><textarea name="hosts" rows="3" style="width:100%;max-width:520px" placeholder="cdn.example.com">{hosts}</textarea></label>
<button class="button">Save</button></form></div>
<div class="panel" style="max-width:1000px"><h2>Rules agents can't change</h2><ul style="list-style:disc;padding-left:20px">
<li>Only this site's pages ({sites}), as a visitor, never logged in. Workspace themes are shown with a signed preview that lasts ten minutes.</li>
<li>From other sites only stylesheets, fonts, images, scripts and media, and only from the usual CDNs ({cdns}) and hosts you add above. They must be on the public internet: the server's own network is off limits, checked when the browser connects.</li>
<li>Nothing is sent: forms and requests that send data (comments, checkout, contact forms) are blocked, so testing never creates anything. No WebSockets over plain HTTP, no service workers, no popups.</li>
<li>Chrome's own sandbox stays on unless you allow otherwise above. A fresh browser profile every time, one browser at a time, at most a minute per visit.</li></ul></div>
<div class="panel" style="max-width:1000px"><h2>Test</h2><form method="post">{nonce}<input type="hidden" name="do" value="test"><button class="button button-primary" name="width" value="1280">Open the home page (desktop)</button> <button class="button" name="width" value="390">Phone width</button></form></div>{result}"#,
        sites = esc_html(&browser::site_origins(app).join(", ")),
        cdns = esc_html(&browser::CDN_HOSTS.join(", ")),
        hosts = esc_html(&app.opt(browser::HOSTS_OPTION)),
        root_note = if root { " (RustPress runs as root here, so Chrome needs this)" } else { "" },
    );
    page(s, "Browser", "ai", &body)
}

/// The provider card's auto-mode models: which model handles light, standard and heavy work.
fn tier_form(p: &ai::Provider, nonce: &str) -> String {
    if p.models.len() < 2 {
        return String::new();
    }
    let cur = ai::models::tiers(p);
    let help = ["questions, lookups", "content, settings, menus", "code, reviews, planning"];
    let selects: String = ai::models::TIERS
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let opts: String = p.models.iter().map(|m| format!("<option{}>{}</option>", if *m == cur[i] { " selected" } else { "" }, esc_html(m))).collect();
            format!(
                "<label class=\"f\" style=\"margin:0\"><span>{} <small>({})</small></span><select name=\"{t}\">{opts}</select></label>",
                esc_html(&format!("{}{}", t[..1].to_uppercase(), &t[1..])),
                help[i]
            )
        })
        .collect();
    format!("<details style=\"margin:8px 0\"><summary style=\"cursor:pointer\">Auto models</summary><form method=\"post\" style=\"display:grid;gap:6px;margin-top:8px\">{nonce}<input type=\"hidden\" name=\"do\" value=\"provider_tiers\"><input type=\"hidden\" name=\"id\" value=\"{}\">{selects}<button class=\"button\">Save</button></form></details>", esc_attr(&p.id))
}
