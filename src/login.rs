//! /rp-login: log in, log out, register, lost password, reset password, post passwords.

use crate::app::{current_user_id, App};
use crate::hooks;
use crate::http::{Req, Resp};
use crate::posts::Post;
use crate::util::{self, esc_attr, esc_html};
use serde_json::json;

pub const LOGIN_CSS: &str = r#"
*{box-sizing:border-box}body{margin:0;background:#f0f0f1;color:#3c434a;font:13px/1.4 -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,Oxygen-Sans,Ubuntu,Cantarell,"Helvetica Neue",sans-serif;min-height:100vh}
#login{width:320px;max-width:calc(100% - 32px);padding:8% 0 0;margin:auto}
.login-logo{display:flex;justify-content:center;margin:0 auto 25px}
.login-logo a{display:block;width:84px;height:84px;text-decoration:none}.login-logo img{width:84px;height:84px}
.login form{margin-top:20px;padding:26px 24px 34px;font-weight:400;overflow:hidden;background:#fff;border:1px solid #c3c4c7;box-shadow:0 1px 3px rgba(0,0,0,.04)}
.login label{font-size:14px;line-height:1.5;display:inline-block;margin-bottom:3px}
.login input[type=text],.login input[type=password],.login input[type=email]{width:100%;font-size:24px;line-height:1.33;padding:3px 5px;margin:2px 6px 16px 0;min-height:40px;border:1px solid #8c8f94;border-radius:4px;background:#fff;color:#2c3338}
.login input:focus{border-color:#2271b1;box-shadow:0 0 0 1px #2271b1;outline:2px solid transparent}
.forgetmenot{float:left;margin-bottom:0;font-size:12px}.forgetmenot label{font-size:12px}
.submit{float:right}.submit:after{content:"";display:table;clear:both}
.button-primary{background:#2271b1;border:1px solid #2271b1;color:#fff;border-radius:3px;cursor:pointer;font-size:13px;line-height:2.15384615;min-height:32px;padding:0 12px;text-decoration:none}
.button-primary:hover{background:#135e96;border-color:#135e96}
.message,.notice,#login_error{border-left:4px solid #72aee6;padding:12px;margin:0 0 20px;background:#fff;box-shadow:0 1px 1px rgba(0,0,0,.04);word-wrap:break-word}
#login_error{border-left-color:#d63638}.message.success{border-left-color:#00a32a}
#nav,#backtoblog{font-size:13px;padding:0 24px;margin:24px 0 0}#backtoblog{margin:16px 0}
#nav a,#backtoblog a{text-decoration:none;color:#50575e}#nav a:hover,#backtoblog a:hover{color:#135e96}
.description{font-size:12px;color:#646970}
code{background:#f0f0f1;padding:2px 4px;word-break:break-all}
"#;

fn page(app: &App, title: &str, body: &str, status: u16) -> Resp {
    let html = format!(
        "<!DOCTYPE html><html lang=\"en-US\"><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"robots\" content=\"noindex, nofollow\"><title>{} &lsaquo; {} &#8212; {}</title><style>{LOGIN_CSS}</style>{}{}</head><body class=\"login\"><div id=\"login\"><h1 class=\"login-logo\"><a href=\"{}\" title=\"{}\">{}</a></h1>{body}<p id=\"backtoblog\"><a href=\"{}\">&larr; Go to {}</a></p></div>{pwjs}{footer_assets}</body></html>",
        esc_html(title),
        esc_html(&app.blogname()),
        crate::app::PRODUCT,
        crate::brand::icons_for(app),
        {
            crate::assets::collect(app, "login", &[]);
            format!("{}{}", crate::assets::print(app, false), hooks::do_action(app, "login_head", &[]))
        },
        esc_attr(&app.home_url("/")),
        esc_attr(&app.blogname()),
        crate::brand::logo_img(84),
        esc_attr(&app.home_url("/")),
        esc_html(&app.blogname()),
        footer_assets = crate::assets::print(app, true),
    pwjs = crate::password::script(),
    );
    Resp::html(crate::fingerprint::rewrite(app, &html)).with_status(status).header("X-Frame-Options", "SAMEORIGIN").header("Cache-Control", "no-store")
}

/// wp_die(): a simple error page.
pub fn die(app: &App, title: &str, message: &str, status: u16) -> Resp {
    let html = format!(
        "<!DOCTYPE html><html lang=\"en-US\"><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{} &lsaquo; {}</title>{fav}<style>body{{background:#f0f0f1;font:14px/1.5 -apple-system,BlinkMacSystemFont,\"Segoe UI\",Roboto,sans-serif;color:#3c434a}}#error-page{{background:#fff;max-width:700px;margin:2em auto;padding:1em 2em;box-shadow:0 1px 1px rgba(0,0,0,.04);border:1px solid #c3c4c7}}h1{{border-bottom:1px solid #dcdcde;font-size:24px;font-weight:400;padding-bottom:7px}}a{{color:#2271b1}}</style></head><body id=\"error-page\"><h1>{}</h1>{message}</body></html>",
        esc_html(title),
        esc_html(&app.blogname()),
        esc_html(title),
        fav = crate::brand::icons_for(app)
    );
    Resp::html(html).with_status(status)
}

/// The log-out link carries a nonce, so another site can't sign people out.
pub fn logout_url(app: &App) -> String {
    let uid = crate::app::current_user_id();
    logout_url_for(app, (uid > 0).then(|| (uid, crate::app::session_token())), "")
}

/// wp_logout_url( $redirect ): the log-out link for this session, then on to `redirect` (this
/// site only; empty: the sign-in page).
pub fn logout_url_for(app: &App, session: Option<(i64, String)>, redirect: &str) -> String {
    let mut url = app.site_url("/rp-login?action=logout");
    if !redirect.is_empty() {
        url.push_str(&format!("&redirect_to={}", crate::util::url_encode(redirect)));
    }
    if let Some((uid, token)) = session {
        url.push_str(&format!("&_wpnonce={}", app.create_nonce("log-out", uid, &token)));
    }
    url
}

fn nav(app: &App, current: &str) -> String {
    let mut links = Vec::new();
    if current != "login" {
        links.push(format!("<a href=\"{}\">Log in</a>", esc_attr(&app.site_url("/rp-login"))));
    }
    if current != "register" && app.opt_bool("users_can_register") {
        links.push(format!("<a href=\"{}\">Register</a>", esc_attr(&app.site_url("/rp-login?action=register"))));
    }
    if current != "lostpassword" {
        links.push(format!("<a href=\"{}\">Lost your password?</a>", esc_attr(&app.site_url("/rp-login?action=lostpassword"))));
    }
    format!("<p id=\"nav\">{}</p>", links.join(" | "))
}

pub(crate) fn safe_redirect(app: &App, to: &str) -> String {
    // wp_safe_redirect(): only this site.
    let home = app.home_url("/");
    let site = app.site_url("/");
    // Browsers read `\` as `/` and drop tabs and newlines, so `/\evil.com` or `/\t/evil.com`
    // would leave the site: refuse anything with those, then allow only local paths or this site.
    if to.chars().any(|c| c == '\\' || c.is_control() || c.is_whitespace()) {
        return app.admin_url("");
    }
    let local = to.starts_with('/') && !to[1..].starts_with('/');
    if local || to.starts_with(&home) || to.starts_with(&site) {
        to.to_string()
    } else {
        app.admin_url("")
    }
}

/// Sign-in pages in the site's language.
pub fn handle(app: &App, req: &Req) -> Resp {
    let locale = crate::i18n::site_locale(app);
    let r = {
        let _lang = crate::i18n::scope(locale.clone());
        handle_inner(app, req)
    };
    crate::i18n::localize_resp(app, r, &locale)
}

fn handle_inner(app: &App, req: &Req) -> Resp {
    crate::hooks::request_init(app, false);
    let action = req.param("action");
    match action.as_str() {
        "logout" => logout(app, req),
        "register" => register(app, req),
        "lostpassword" | "retrievepassword" => lost_password(app, req),
        "rp" | "resetpass" => reset_password(app, req),
        "postpass" => post_pass(app, req),
        "confirmaction" => confirm_action(app, req),
        _ => login(app, req),
    }
}

/// A form post from this site's own pages: the browser's Fetch Metadata says so, or (older
/// browsers) the Origin or Referer names this site. Requests with neither (scripts, old clients)
/// pass: a browser always sends one of them on a cross-site form post.
fn same_site_post(app: &App, req: &Req) -> bool {
    same_site(req, &[crate::csrf::host_of(&app.home_url("/")), crate::csrf::host_of(&app.site_url("/"))])
}

/// Login CSRF check: Fetch metadata when the browser sends it, else Origin, else Referer. A
/// request with none of them (old browsers, privacy add-ons) passes, as WordPress's form would.
fn same_site(req: &Req, hosts: &[String]) -> bool {
    let ours = |url: &str| {
        let h = crate::csrf::host_of(url);
        !h.is_empty() && (h == req.header("host").to_ascii_lowercase() || hosts.contains(&h))
    };
    let (origin, referer) = (req.header("origin"), req.header("referer"));
    match req.header("sec-fetch-site") {
        "same-origin" | "none" => true,
        "cross-site" | "same-site" => ours(origin),
        _ if origin == "null" => false,
        _ if !origin.is_empty() => ours(origin),
        _ => referer.is_empty() || ours(referer),
    }
}

fn login(app: &App, req: &Req) -> Resp {
    let redirect_to = req.param("redirect_to");
    let mut error = String::new();
    let mut user_login = String::new();
    if req.is_post() && !same_site_post(app, req) {
        // Login CSRF: another site posting this form would sign the visitor into an account the
        // attacker controls (and see what they then type into it).
        error = "<strong>Error:</strong> This sign-in came from another site. Sign in on this page.".into();
    } else if req.is_post() {
        user_login = req.post.str("log");
        let counted = app.throttle_name(&user_login);
        let result = match crate::throttle::gate("login", &req.remote, &counted) {
            crate::throttle::Gate::Wait(wait) => Err(crate::throttle::wait_message(wait)),
            crate::throttle::Gate::Hold => Err(app.refuse_sign_in(&user_login, &req.post.str("pwd"))),
            crate::throttle::Gate::Go => app.authenticate(&user_login, &req.post.str("pwd")),
        };
        // authenticate: plugins may add a second factor or a policy once the password is right.
        // They get the other form fields (a code from login_form), never the password.
        let result = result.and_then(|user| {
            if !crate::hooks::checks(app, "authenticate") {
                return Ok(user);
            }
            // A plugin that fails here (an error, a time-out, not running) refuses the sign-in:
            // a second factor that didn't answer is not a second factor that passed.
            let v = hooks::apply_filters_strict(app, "authenticate", json!({"user": user.id, "login": user.login}), &[form_fields(req, &["pwd"])])
                .map_err(|_| format!("<strong>Error:</strong> {}", hooks::SECURITY_CHECK_FAILED))?;
            match v["error"].as_str().filter(|e| !e.is_empty()) {
                Some(e) => Err(format!("<strong>Error:</strong> {}", util::esc_html(e))),
                None => Ok(user),
            }
        });
        if result.is_err() {
            crate::throttle::failed("login", &req.remote, &counted);
        }
        match result {
            Ok(user) => {
                crate::throttle::succeeded("login", &req.remote, &counted);
                let cookie = app.create_session(user.id, req.post.has("rememberme"), &req.remote, &req.user_agent());
                hooks::do_action(app, "wp_login", &[json!(user.login), json!(user.id)]);
                let default = if app.user_can(user.id, "edit_posts", None) { app.admin_url("") } else { app.admin_url("profile.php") };
                let to = if redirect_to.is_empty() { default } else { safe_redirect(app, &redirect_to) };
                let to = safe_redirect(app, &hooks::filter_str(app, "login_redirect", &to, &[json!(redirect_to), json!(user.id)]));
                return Resp::redirect(&to).cookie(&cookie);
            }
            Err(e) => error = e,
        }
    } else if current_user_id() > 0 && !req.get.has("reauth") {
        return Resp::redirect(&if redirect_to.is_empty() { app.admin_url("") } else { safe_redirect(app, &redirect_to) });
    }
    let mut messages = String::new();
    if req.get.str("loggedout") == "true" {
        messages.push_str("<p class=\"message\">You are now logged out.</p>");
    }
    if req.get.str("checkemail") == "registered" {
        messages.push_str("<p class=\"message success\">Registration complete. You can now log in.</p>");
    }
    if req.get.str("password") == "changed" {
        messages.push_str("<p class=\"message success\">Your password has been reset. You can now log in.</p>");
    }
    if req.get.str("checkemail") == "confirm" {
        if crate::mail::mode(app) == "log" {
            messages.push_str("<p class=\"message\">Check the site's server log for your password reset link (email is not set up yet: Settings › Email).</p>");
        } else {
            messages
                .push_str("<p class=\"message\">If an account matches what you entered, an email with a link to set a new password is on its way. Check your email, then visit the login page.</p>");
        }
    }
    if !error.is_empty() {
        messages.push_str(&format!("<div id=\"login_error\">{error}</div>"));
    }
    let messages = hooks::filter_str(app, "login_message", &messages, &[]);
    let extra = hooks::do_action(app, "login_form", &[]);
    let body = format!(
        r#"{messages}<form name="loginform" id="loginform" action="{action}" method="post">
<p><label for="user_login">Username or Email Address</label><input type="text" name="log" id="user_login" autocomplete="username" value="{login}" size="20" autocapitalize="off" required autofocus></p>
<div class="user-pass-wrap"><label for="user_pass">Password</label><input type="password" name="pwd" id="user_pass" autocomplete="current-password" size="20" required></div>
{extra}<p class="forgetmenot"><input name="rememberme" type="checkbox" id="rememberme" value="forever"> <label for="rememberme">Remember Me</label></p>
<p class="submit"><input type="submit" name="wp-submit" id="wp-submit" class="button-primary" value="Log In"><input type="hidden" name="redirect_to" value="{redirect}"></p>
</form>{nav}"#,
        action = esc_attr(&app.site_url("/rp-login")),
        login = esc_attr(&user_login),
        redirect = esc_attr(&redirect_to),
        nav = nav(app, "login")
    );
    page(app, "Log In", &body, if error.is_empty() { 200 } else { 200 })
}

fn logout(app: &App, req: &Req) -> Resp {
    // A link fetched ahead (browser speculation, Turbo's hover prefetch) isn't a click: nobody is
    // signed out by pointing at the link.
    if ["sec-purpose", "x-sec-purpose", "purpose", "x-moz"].iter().any(|h| req.header(h).to_ascii_lowercase().contains("prefetch")) {
        return Resp::new(204, "text/plain; charset=UTF-8", Vec::new()).header("Cache-Control", "no-store");
    }
    // Afterwards: `redirect_to` when it stays on this site (a shop's My account page), else the
    // sign-in page; the logout_redirect filter has the last word, as in WordPress.
    let asked = req.param("redirect_to");
    let fallback = app.site_url("/rp-login?loggedout=true");
    let to = if asked.is_empty() || safe_redirect(app, &asked) != asked { fallback.clone() } else { asked.clone() };
    let session = app.validate_cookie(req);
    let uid = session.as_ref().map(|s| s.0).unwrap_or(0);
    let filtered = hooks::filter_str(app, "logout_redirect", &to, &[json!(asked), json!(uid)]);
    let to = if safe_redirect(app, &filtered) == filtered { filtered } else { fallback };
    let mut r = Resp::redirect(&to);
    if let Some((uid, token)) = session {
        // Without a valid nonce (a link from another site), ask first, as WordPress does.
        if !app.verify_nonce(&req.param("_wpnonce"), "log-out", uid, &token) {
            let url = logout_url_for(app, Some((uid, token)), &asked);
            return page(
                app,
                "Log Out",
                &format!("<p class=\"message\">Do you really want to log out?</p><p><a class=\"button button-primary\" href=\"{}\">Log out</a></p>", crate::util::esc_attr(&url)),
                200,
            );
        }
        r = r.cookie(&app.destroy_session(uid, &token));
        hooks::do_action(app, "wp_logout", &[json!(uid)]);
    }
    r
}

fn register(app: &App, req: &Req) -> Resp {
    if !app.opt_bool("users_can_register") {
        return Resp::redirect(&app.site_url("/rp-login?registration=disabled"));
    }
    let mut error = String::new();
    let (login, email) = (req.post.str("user_login"), req.post.str("user_email"));
    if req.is_post() && !same_site_post(app, req) {
        error = "<strong>Error:</strong> Please submit the form from this site.".into();
    } else if req.is_post() && crate::throttle::blocked("register", &req.remote, "").is_some() {
        error = "<strong>Error:</strong> Too many sign-ups from your network. Try again later.".into();
    } else if req.is_post() {
        // Sign-ups are counted per network, so nobody can create accounts in bulk.
        crate::throttle::failed("register", &req.remote, "");
        let pass = req.post.str("user_pass");
        // registration_errors: plugins may refuse a sign-up (captcha, domains, invitations…).
        let plugin_errors: Vec<String> = if crate::hooks::checks(app, "registration_errors") {
            // A captcha or policy plugin that fails refuses the sign-up.
            match hooks::apply_filters_strict(app, "registration_errors", json!([]), &[json!(login), json!(email), form_fields(req, &["user_pass"])]) {
                Ok(v) => v.as_array().map(|a| a.iter().filter_map(|e| e.as_str().map(String::from)).collect()).unwrap_or_default(),
                Err(_) => vec![hooks::SECURITY_CHECK_FAILED.to_string()],
            }
        } else {
            vec![]
        };
        if let Some(e) = crate::password::problem(&pass, &[&login, &email]) {
            error = format!("<strong>Error:</strong> {}", util::esc_html(&e));
        } else if let Some(e) = plugin_errors.first() {
            error = format!("<strong>Error:</strong> {}", util::esc_html(e));
        } else {
            // Never administrator by sign-up, whatever default_role says.
            let role = app.opt("default_role");
            let role = if role.is_empty() || role == "administrator" { "subscriber".to_string() } else { role };
            match app.insert_user(&login, &email, &pass, &role, "") {
                Ok(_) => return Resp::redirect(&app.site_url("/rp-login?checkemail=registered")),
                Err(e) => error = format!("<strong>Error:</strong> {e}"),
            }
        }
    }
    let err = if error.is_empty() { String::new() } else { format!("<div id=\"login_error\">{error}</div>") };
    let body = format!(
        r#"<p class="message">Register For This Site</p>{err}<form name="registerform" id="registerform" action="{action}" method="post">
<p><label for="user_login">Username</label><input type="text" name="user_login" id="user_login" value="{login}" autocomplete="username" required></p>
<p><label for="user_email">Email</label><input type="email" name="user_email" id="user_email" value="{email}" autocomplete="email" required></p>
<p><label for="user_pass">Password</label><input type="password" name="user_pass" id="user_pass" autocomplete="new-password" minlength="8" required></p>
{extra}<p class="submit"><input type="submit" class="button-primary" value="Register"></p></form>{nav}"#,
        extra = hooks::do_action(app, "register_form", &[]),
        action = esc_attr(&app.site_url("/rp-login?action=register")),
        login = esc_attr(&login),
        email = esc_attr(&email),
        nav = nav(app, "register")
    );
    page(app, "Registration Form", &body, 200)
}

fn lost_password(app: &App, req: &Req) -> Resp {
    let mut error = String::new();
    if req.is_post() {
        let who = req.post.str("user_login").trim().to_string();
        if who.is_empty() {
            error = "<strong>Error:</strong> Please enter a username or email address.".into();
        } else {
            return send_reset(app, req, &who);
        }
    }
    let err = if error.is_empty() { String::new() } else { format!("<div id=\"login_error\">{error}</div>") };
    let body = format!(
        r#"<p class="message">Please enter your username or email address. You will receive a link to create a new password.</p>{err}<form name="lostpasswordform" id="lostpasswordform" action="{action}" method="post">
<p><label for="user_login">Username or Email Address</label><input type="text" name="user_login" id="user_login" autocomplete="username" required></p>
<p class="submit"><input type="submit" class="button-primary" value="Get New Password"></p></form>{nav}"#,
        action = esc_attr(&app.site_url("/rp-login?action=lostpassword")),
        nav = nav(app, "lostpassword")
    );
    page(app, "Lost Password", &body, 200)
}

/// Sends the reset email if the account exists; the same answer either way.
fn send_reset(app: &App, req: &Req, who: &str) -> Resp {
    // Reset emails are limited per address and per account, so nobody can flood a mailbox.
    if let Some(wait) = crate::throttle::blocked("reset", &req.remote, who) {
        return page(app, "Lost Password", &format!("<div id=\"login_error\" class=\"notice notice-error\">{}</div>", util::esc_html(&crate::throttle::wait_message(wait))), 429);
    }
    crate::throttle::failed("reset", &req.remote, who);
    let user = if who.contains('@') { app.get_user_by("email", who) } else { app.get_user_by("login", who) };
    match user {
        Some(u) => {
            // get_password_reset_key(): store a hash of the key, hand out the key.
            let key = util::random_token(20);
            let stored = format!("{}:{}", chrono::Utc::now().timestamp(), crate::users::hash_password(&key));
            let _ = app.db.execute("UPDATE {users} SET user_activation_key=?1 WHERE ID=?2", &crate::db::params![stored, u.id]);
            let link = app.site_url(&format!("/rp-login?action=rp&key={key}&login={}", util::url_encode(&u.login)));
            app.log(&format!("Password reset requested for {}", u.login));
            crate::mail::queue(
                app,
                &u.email,
                &format!("[{}] Password Reset", app.blogname()),
                &format!("Someone has requested a password reset for the following account:\n\nSite: {}\nUsername: {}\n\nIf this was a mistake, ignore this email and nothing will happen.\n\nTo reset your password, visit the following address:\n\n{link}\n", app.blogname(), u.login),
                None,
            );
            hooks::do_action(app, "retrieve_password_key", &[json!(u.login), json!(link)]);
        }
        // The same answer whether or not the account exists.
        None => {
            // The same hashing work too, so timing doesn't tell which accounts exist.
            let _ = crate::users::hash_password(&util::random_token(20));
            hooks::do_action(app, "lost_password_unknown", &[json!(who)]);
        }
    }
    Resp::redirect(&app.site_url("/rp-login?checkemail=confirm"))
}

fn reset_password(app: &App, req: &Req) -> Resp {
    let (key, login) = (req.param("key"), req.param("login"));
    // Each check costs a password hash: limited per address and account like sign-ins.
    if let Some(wait) = crate::throttle::blocked("resetkey", &req.remote, &login) {
        return page(app, "Password Reset", &format!("<div id=\"login_error\">{}</div>", util::esc_html(&crate::throttle::wait_message(wait))), 429);
    }
    let user = app.get_user_by("login", &login);
    let valid = user.as_ref().map(|u| {
        let (ts, hash) = u.activation_key.split_once(':').unwrap_or(("0", ""));
        let fresh = chrono::Utc::now().timestamp() - ts.parse::<i64>().unwrap_or(0) < 86400;
        fresh && !hash.is_empty() && crate::users::check_password(&key, hash)
    });
    let Some(user) = user.filter(|_| valid == Some(true)) else {
        crate::throttle::failed("resetkey", &req.remote, &login);
        return page(app, "Password Reset", &format!("<div id=\"login_error\">Your password reset link appears to be invalid. Please request a new link below.</div>{}", nav(app, "rp")), 200);
    };
    let mut error = String::new();
    if req.is_post() {
        let (p1, p2) = (req.post.str("pass1"), req.post.str("pass2"));
        if let Some(e) = crate::password::problem(&p1, &[&user.login, &user.email]) {
            error = e;
        } else if p1 != p2 {
            error = "The passwords do not match.".into();
        } else {
            app.set_password(user.id, &p1);
            hooks::do_action(app, "after_password_reset", &[json!(user.id)]);
            return Resp::redirect(&app.site_url("/rp-login?password=changed"));
        }
    }
    let err = if error.is_empty() { String::new() } else { format!("<div id=\"login_error\"><strong>Error:</strong> {error}</div>") };
    let body = format!(
        r#"<p class="message">Enter your new password below.</p>{err}<form name="resetpassform" action="{action}" method="post">
<p><label for="pass1">New password</label><input type="password" name="pass1" id="pass1" autocomplete="new-password" minlength="8" required></p>
<p><label for="pass2">Confirm new password</label><input type="password" name="pass2" id="pass2" autocomplete="new-password" required></p>
<input type="hidden" name="key" value="{key}"><input type="hidden" name="login" value="{login}">
<p class="submit"><input type="submit" class="button-primary" value="Save Password"></p></form>{nav}"#,
        action = esc_attr(&app.site_url("/rp-login?action=resetpass")),
        key = esc_attr(&key),
        login = esc_attr(&login),
        nav = nav(app, "rp")
    );
    page(app, "Reset Password", &body, 200)
}

/// The link in a personal data request's email (privacy.rs). Each try costs a password hash, so
/// wrong keys are limited per network (and per request) like sign-ins.
fn confirm_action(app: &App, req: &Req) -> Resp {
    let id = req.param("request_id");
    if let Some(wait) = crate::throttle::blocked("confirmaction", &req.remote, &id) {
        return page(app, "Personal data request", &format!("<div id=\"login_error\">{}</div>", util::esc_html(&crate::throttle::wait_message(wait))), 429);
    }
    match crate::privacy::confirm(app, id.parse().unwrap_or(0), &req.param("confirm_key")) {
        Ok(r) => {
            let msg = if r.is_export() {
                "Thanks for confirming your export request. A site administrator has been notified and will send you a copy of your data."
            } else {
                "Thanks for confirming your erasure request. A site administrator has been notified. You will receive an email confirmation when they erase your data."
            };
            page(app, "User action confirmed", &format!("<p class=\"message success\">{msg}</p>"), 200)
        }
        Err(e) => {
            crate::throttle::failed("confirmaction", &req.remote, &id);
            page(app, "Personal data request", &format!("<div id=\"login_error\">{}</div>", util::esc_html(e.message())), 403)
        }
    }
}

pub(crate) fn postpass_cookie(app: &App) -> String {
    format!("rp-postpass_{}", &util::sha256_hex(app.opt("siteurl").as_bytes())[..32])
}

/// post_password_required() inverted: the visitor entered this post's password.
pub fn post_password_ok(app: &App, p: &Post) -> bool {
    if p.password.is_empty() {
        return true;
    }
    if crate::app::ctx().export {
        return false;
    }
    let cookie = crate::app::REQUEST_COOKIES.with(|c| c.borrow().get(&postpass_cookie(app)).cloned());
    cookie.map(|v| util::ct_eq(v.as_bytes(), postpass_sig(app, &p.password).as_bytes())).unwrap_or(false)
}

/// The visitor chooses the password text, so it is signed under its own `postpass|` label: the
/// cookie can never be a signature another part of RustPress accepts (plugin host tokens,
/// previews, CSRF tokens all sign their own labels).
pub(crate) fn postpass_sig(app: &App, pass: &str) -> String {
    util::hmac_hex(&app.cfg.secret_key, &format!("postpass|{pass}"))
}

fn post_pass(app: &App, req: &Req) -> Resp {
    let pass = req.post.str("post_password");
    let to = safe_redirect(app, &req.post.str("redirect_to"));
    let cookie = format!("{}={}; Path=/; Max-Age=864000; HttpOnly; SameSite=Lax", postpass_cookie(app), postpass_sig(app, &pass));
    Resp::redirect(&to).cookie(&cookie)
}

/// The posted form fields for plugins, without the named secret ones (passwords).
fn form_fields(req: &Req, secret: &[&str]) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (k, v) in req.post.0.iter() {
        if !secret.contains(&k.as_str()) && !k.starts_with("_") {
            m.insert(k.clone(), json!(v));
        }
    }
    serde_json::Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(headers: &[(&str, &str)]) -> Req {
        let mut r = Req::default();
        r.method = "POST".into();
        r.headers.insert("host".into(), "site.example".into());
        for (k, v) in headers {
            r.headers.insert((*k).into(), (*v).into());
        }
        r
    }

    /// A signed log-out link (plugins: logoutUrl / wp_logout_url) signs out without asking and
    /// goes on to `redirect_to` on this site; other sites' addresses fall back to the sign-in page.
    #[test]
    fn logout_goes_back_to_the_site() {
        let app = crate::testsite::site("logout-redirect");
        let uid = app.insert_user("buyer", "buyer@example.com", &crate::util::random_token(16), "subscriber", "Buyer").unwrap();
        let get = |url: &str, cookie: &str| {
            let path = url.split_once("/rp-login").map(|(_, q)| format!("/rp-login{q}")).unwrap();
            let mut h = std::collections::HashMap::new();
            h.insert("cookie".to_string(), cookie.to_string());
            handle(&app, &Req::new("GET", &path, h, Vec::new(), "198.51.100.7"))
        };
        let location = |r: &Resp| r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| v.clone()).unwrap_or_default();
        let session = || {
            let c = app.create_session(uid, false, "198.51.100.7", "");
            let pair = c.split(';').next().unwrap().to_string();
            let token = app.validate_cookie(&Req::new("GET", "/", [("cookie".to_string(), pair.clone())].into(), Vec::new(), "")).unwrap().1;
            (pair, token)
        };
        // Signed: no question, out, and back to the shop.
        let (cookie, token) = session();
        let url = logout_url_for(&app, Some((uid, token.clone())), "/my-account/");
        // Fetched ahead (Turbo hover, Speculation Rules): still signed in.
        for (h, v) in [("x-sec-purpose", "prefetch"), ("sec-purpose", "prefetch;prerender")] {
            let path = url.split_once("/rp-login").map(|(_, q)| format!("/rp-login{q}")).unwrap();
            let headers = [("cookie".to_string(), cookie.clone()), (h.to_string(), v.to_string())].into();
            assert_eq!(handle(&app, &Req::new("GET", &path, headers, Vec::new(), "198.51.100.7")).status, 204);
            assert!(app.validate_cookie(&Req::new("GET", "/", [("cookie".to_string(), cookie.clone())].into(), Vec::new(), "")).is_some(), "not signed out by {h}");
        }
        let r = get(&url, &cookie);
        assert_eq!((r.status, location(&r)), (302, "/my-account/".to_string()));
        assert!(app.validate_cookie(&Req::new("GET", "/", [("cookie".to_string(), cookie.clone())].into(), Vec::new(), "")).is_none(), "signed out");
        // Unsigned: asked first, and the question's link keeps where to go.
        let (cookie, _) = session();
        let r = get(&app.site_url("/rp-login?action=logout&redirect_to=%2Fmy-account%2F"), &cookie);
        let body = String::from_utf8_lossy(&r.body);
        assert!(body.contains("Do you really want to log out?") && body.contains("redirect_to=%2Fmy%2Daccount%2F"), "{body}");
        // Another site: the sign-in page instead.
        let (cookie, token) = session();
        let r = get(&logout_url_for(&app, Some((uid, token)), "https://evil.example/"), &cookie);
        assert!(location(&r).ends_with("/rp-login?loggedout=true"), "{}", location(&r));
        // A visitor who isn't signed in just goes on.
        assert_eq!(location(&get(&app.site_url("/rp-login?action=logout&redirect_to=%2Fshop%2F"), "")), "/shop/");
    }

    #[test]
    fn login_form_refuses_other_sites() {
        let hosts = ["site.example".to_string()];
        let ok = |h: &[(&str, &str)]| same_site(&post(h), &hosts);
        assert!(ok(&[("sec-fetch-site", "same-origin")]));
        assert!(ok(&[("sec-fetch-site", "none")]));
        assert!(!ok(&[("sec-fetch-site", "cross-site"), ("origin", "https://evil.example")]));
        assert!(!ok(&[("sec-fetch-site", "cross-site")]));
        assert!(ok(&[("sec-fetch-site", "same-site"), ("origin", "https://site.example")]));
        assert!(!ok(&[("origin", "https://evil.example")]));
        assert!(!ok(&[("origin", "null")]));
        assert!(ok(&[("origin", "https://site.example")]));
        assert!(!ok(&[("referer", "https://evil.example/x")]));
        assert!(ok(&[("referer", "https://site.example/rp-login")]));
        assert!(ok(&[]));
        // A look-alike host is not ours.
        assert!(!ok(&[("origin", "https://site.example.evil.example")]));
    }
}
