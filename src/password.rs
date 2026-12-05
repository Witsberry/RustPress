//! Passwords people choose: how strong they are (the same rules in the browser and on the server)
//! and the small script that adds a show/hide button, a strength meter and a match check to
//! every password field.

/// Passwords that guessing tools try first (lowercase; compared without digits and symbols at the
/// ends too, so "Password1!" counts as "password").
const COMMON: &[&str] = &[
    "password",
    "passw0rd",
    "123456",
    "12345678",
    "123456789",
    "1234567890",
    "qwerty",
    "qwertyuiop",
    "azerty",
    "abc123",
    "111111",
    "000000",
    "123123",
    "letmein",
    "welcome",
    "admin",
    "administrator",
    "root",
    "login",
    "master",
    "monkey",
    "dragon",
    "football",
    "baseball",
    "iloveyou",
    "sunshine",
    "princess",
    "shadow",
    "superman",
    "batman",
    "trustno1",
    "secret",
    "changeme",
    "default",
    "guest",
    "test",
    "test123",
    "hello",
    "freedom",
    "whatever",
    "qazwsx",
    "zaq12wsx",
    "1q2w3e4r",
    "1qaz2wsx",
    "asdfgh",
    "asdfghjkl",
    "zxcvbnm",
    "starwars",
    "pokemon",
    "michael",
    "jordan",
    "charlie",
    "computer",
    "internet",
    "wordpress",
    "rustpress",
    "website",
    "mysite",
    "summer",
    "winter",
];

fn core_word(p: &str) -> String {
    p.to_lowercase().trim_matches(|c: char| !c.is_alphabetic()).to_string()
}

/// 0 very weak, 1 weak, 2 fair, 3 strong, 4 very strong. `hints` are words that make a password
/// easy to guess here (the username, the email, the site's name).
pub fn strength(pw: &str, hints: &[&str]) -> u8 {
    let n = pw.chars().count();
    if n < 8 {
        return 0;
    }
    let lower = pw.to_lowercase();
    if COMMON.contains(&lower.as_str()) || COMMON.contains(&core_word(pw).as_str()) {
        return 0;
    }
    let distinct: std::collections::HashSet<char> = pw.chars().collect();
    if distinct.len() <= 2 {
        return 0;
    }
    let mut score: i32 = match n {
        0..=9 => 1,
        10..=13 => 2,
        14..=19 => 3,
        _ => 4,
    };
    let classes =
        [pw.chars().any(|c| c.is_lowercase()), pw.chars().any(|c| c.is_uppercase()), pw.chars().any(|c| c.is_ascii_digit()), pw.chars().any(|c| !c.is_alphanumeric())].iter().filter(|x| **x).count();
    if classes >= 3 {
        score += 1;
    }
    if classes == 1 && n < 16 {
        score -= 1;
    }
    // Runs like 1234, abcd, qwerty.
    for seq in ["0123456789", "abcdefghijklmnopqrstuvwxyz", "qwertyuiop", "asdfghjkl", "zxcvbnm"] {
        if (0..seq.len().saturating_sub(3)).any(|i| lower.contains(&seq[i..i + 4])) {
            score -= 1;
            break;
        }
    }
    for h in hints {
        let h = h.to_lowercase();
        let h = h.split('@').next().unwrap_or("");
        if h.chars().count() >= 3 && lower.contains(h) {
            score -= 2;
            break;
        }
    }
    if distinct.len() * 2 < n && n < 16 {
        score -= 1;
    }
    score.clamp(0, 4) as u8
}

/// Why a new password can't be used, if it can't (the same rule the meter shows as "weak").
pub fn problem(pw: &str, hints: &[&str]) -> Option<String> {
    if pw.chars().count() < 8 {
        return Some("The password must be at least 8 characters.".into());
    }
    if strength(pw, hints) < 2 {
        return Some("That password is too easy to guess (a common password, your name or email, or a simple pattern). Use a longer one: several unrelated words work well.".into());
    }
    None
}

/// Show/hide, strength and match for every password field on the page (no libraries; works
/// without it too). New-password fields (`autocomplete="new-password"`) get the meter; a field
/// named pass2 / admin_password2 / `data-match="id"` must match its pair.
pub const SCRIPT: &str = r#"<style>
.rp-pw{position:relative;display:inline-block;max-width:100%;vertical-align:middle}.rp-pw.rp-pw-full{display:block}.rp-pw.rp-pw-full input{width:100%;box-sizing:border-box}.rp-pw input{padding-right:42px!important;box-sizing:border-box;max-width:100%;display:block}
.rp-pw-eye{position:absolute;right:4px;top:50%;transform:translateY(-50%);width:34px;height:34px;display:flex;align-items:center;justify-content:center;border:0;background:transparent;color:var(--rp-text-muted,#50575e);cursor:pointer;border-radius:4px;padding:0}
.rp-pw-eye:hover{color:var(--rp-text-strong,#1d2327);background:var(--rp-hover,#f0f0f1)}.rp-pw-eye:focus-visible{outline:2px solid var(--rp-focus,#2271b1);outline-offset:1px}
.rp-pw-meter{display:flex;gap:4px;margin:6px 0 2px;max-width:100%}.rp-pw-meter i{flex:1;height:5px;border-radius:3px;background:var(--rp-border,#dcdcde);transition:background .15s}
.rp-pw-note{font-size:12px;color:var(--rp-text-muted,#50575e);margin:0 0 8px;min-height:16px}.rp-pw-note b{font-weight:600}
.rp-pw-s0 i:nth-child(-n+1){background:#d63638}.rp-pw-s1 i:nth-child(-n+1){background:#d63638}.rp-pw-s2 i:nth-child(-n+2){background:#dba617}.rp-pw-s3 i:nth-child(-n+3){background:#68a42f}.rp-pw-s4 i{background:#00a32a}
.rp-pw-ok{color:var(--rp-success,#007017)}.rp-pw-bad{color:var(--rp-error,#b32d2e)}
</style>
<script>
(function(){
var COMMON=__COMMON__;
var EYE='<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/></svg>';
var EYE_OFF='<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M3 3l18 18M10.6 5.1A10 10 0 0 1 12 5c6.4 0 10 7 10 7a17 17 0 0 1-3.2 4M6.6 6.6A17 17 0 0 0 2 12s3.6 7 10 7a9.6 9.6 0 0 0 5.4-1.6M9.9 9.9a3 3 0 0 0 4.2 4.2"/></svg>';
function core(p){return p.toLowerCase().replace(/^[^a-zÀ-￿]+|[^a-zÀ-￿]+$/g,'');}
function strength(pw,hints){
 var n=Array.from(pw).length;if(n<8)return 0;var low=pw.toLowerCase();
 if(COMMON.indexOf(low)>=0||COMMON.indexOf(core(pw))>=0)return 0;
 var d=new Set(Array.from(pw));if(d.size<=2)return 0;
 var s=n<=9?1:n<=13?2:n<=19?3:4;
 var c=[/\p{Ll}/u.test(pw),/\p{Lu}/u.test(pw),/[0-9]/.test(pw),/[^\p{L}\p{N}]/u.test(pw)].filter(Boolean).length;
 if(c>=3)s++;if(c===1&&n<16)s--;
 var seqs=['0123456789','abcdefghijklmnopqrstuvwxyz','qwertyuiop','asdfghjkl','zxcvbnm'];
 outer:for(var k=0;k<seqs.length;k++){for(var i=0;i+4<=seqs[k].length;i++){if(low.indexOf(seqs[k].substr(i,4))>=0){s--;break outer;}}}
 for(var j=0;j<hints.length;j++){var h=(hints[j]||'').toLowerCase().split('@')[0];if(Array.from(h).length>=3&&low.indexOf(h)>=0){s-=2;break;}}
 if(d.size*2<n&&n<16)s--;
 return Math.max(0,Math.min(4,s));
}
var LABELS=['Very weak','Weak','Fair','Strong','Very strong'];
function hints(form){var out=[];if(!form)return out;['log','user_login','user_email','email','admin_user','admin_email','weblog_title','uname'].forEach(function(n){var f=form.elements[n];if(f&&f.value)out.push(f.value);});var u=document.body.getAttribute('data-user');if(u)out.push(u);return out;}
function enhance(input){
 if(input.dataset.rpPw)return;input.dataset.rpPw='1';
 // Keep the field's own width: full-width fields stay full width, others keep their size.
 var parent=input.parentNode,full=parent.clientWidth>0&&input.offsetWidth>=parent.clientWidth-4,w=input.offsetWidth;
 var wrap=document.createElement('span');wrap.className='rp-pw'+(full?' rp-pw-full':'');
 // The field's top and bottom margins go on the wrapper, so the eye centres on the field itself.
 var cs=getComputedStyle(input);wrap.style.marginTop=cs.marginTop;wrap.style.marginBottom=cs.marginBottom;
 parent.insertBefore(wrap,input);wrap.appendChild(input);input.style.marginTop=input.style.marginBottom='0';
 if(!full&&w)input.style.width=w+'px';
 var b=document.createElement('button');b.type='button';b.className='rp-pw-eye';b.setAttribute('aria-label','Show password');b.setAttribute('aria-pressed','false');b.innerHTML=EYE;
 b.addEventListener('click',function(){var show=input.type==='password';input.type=show?'text':'password';b.setAttribute('aria-pressed',String(show));b.setAttribute('aria-label',show?'Hide password':'Show password');b.innerHTML=show?EYE_OFF:EYE;input.focus();});
 wrap.appendChild(b);
 var form=input.form;
 // Shown as text again before sending, so browsers offer to save it as a password.
 if(form)form.addEventListener('submit',function(){input.type='password';});
 var isNew=input.autocomplete==='new-password'&&!isConfirm(input);
 if(isNew){
  var meter=document.createElement('div');meter.className='rp-pw-meter';if(!full&&w)meter.style.width=w+'px';meter.setAttribute('aria-hidden','true');meter.innerHTML='<i></i><i></i><i></i><i></i>';
  var note=document.createElement('p');note.className='rp-pw-note';note.setAttribute('aria-live','polite');note.id=(input.id||input.name)+'-strength';
  wrap.parentNode.insertBefore(note,wrap.nextSibling);wrap.parentNode.insertBefore(meter,note);
  input.setAttribute('aria-describedby',note.id);
  var upd=function(){var v=input.value;if(!v){meter.className='rp-pw-meter';note.textContent='';input.setCustomValidity('');return;}
   var s=strength(v,hints(form));meter.className='rp-pw-meter rp-pw-s'+s;
   var tip=Array.from(v).length<8?' Use at least 8 characters.':s<2?' Too easy to guess: try a longer password, or several unrelated words.':s<3?' Longer is stronger.':'';
   note.innerHTML='Strength: <b>'+LABELS[s]+'</b>.'+tip;input.setCustomValidity(s<2?'Choose a stronger password.':'');};
  input.addEventListener('input',upd);
 }
}
function isConfirm(i){return i.name==='pass2'||i.name==='admin_password2'||!!i.dataset.match;}
function pairOf(i){if(i.dataset.match)return document.getElementById(i.dataset.match);var f=i.form;if(!f)return null;return f.elements[i.name==='admin_password2'?'admin_password':'pass1'];}
function confirmField(c){var p=pairOf(c);if(!p)return;var note=document.createElement('p');note.className='rp-pw-note';note.setAttribute('aria-live','polite');var w=c.closest('.rp-pw')||c;w.parentNode.insertBefore(note,w.nextSibling);
 var upd=function(){if(!c.value){note.textContent='';c.setCustomValidity('');return;}var ok=c.value===p.value;note.className='rp-pw-note '+(ok?'rp-pw-ok':'rp-pw-bad');note.textContent=ok?'✓ Passwords match.':'✗ Passwords don’t match.';c.setCustomValidity(ok?'':'The passwords don’t match.');};
 c.addEventListener('input',upd);p.addEventListener('input',upd);}
function init(){document.querySelectorAll('input[type=password]').forEach(enhance);document.querySelectorAll('input[type=password],.rp-pw input').forEach(function(i){if(isConfirm(i)&&!i.dataset.rpMatch){i.dataset.rpMatch='1';confirmField(i);}});}
if(document.readyState==='loading')document.addEventListener('DOMContentLoaded',init);else init();
})();
</script>"#;

/// The script with the common-password list filled in.
pub fn script() -> &'static str {
    static S: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    S.get_or_init(|| SCRIPT.replace("__COMMON__", &serde_json::to_string(COMMON).unwrap_or_else(|_| "[]".into())))
}

#[cfg(test)]
mod tests {
    use super::strength;

    #[test]
    fn rates_passwords() {
        assert_eq!(strength("short", &[]), 0);
        assert_eq!(strength("password", &[]), 0);
        assert_eq!(strength("Password1!", &[]), 0);
        assert_eq!(strength("aaaaaaaaaaaa", &[]), 0);
        assert!(strength("12345678abc", &[]) < 2);
        assert!(strength("johnsmith2024", &["johnsmith"]) < 2);
        assert!(strength("Secret-pass-123", &[]) >= 2);
        assert!(strength("correct horse battery staple", &[]) >= 3);
        assert!(strength("T7#qLm2!vR9z", &[]) >= 3);
    }
}
