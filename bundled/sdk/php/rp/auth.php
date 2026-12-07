<?php
/*
 * Logging in and out, cookies, nonces, passwords and random values.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/** Sign the visitor in as a customer the plugin just made (needs "users"; never staff accounts). */
function __wprs_pluggable_wp_set_auth_cookie( $user_id, $remember = false, $secure = '', $token = '' ) {
	$r = __wprs_host( array( 'op' => 'login_user', 'request' => __wprs_ctx( 'request.id', '' ), 'user_id' => (int) $user_id, 'remember' => (bool) $remember ) );
	return ! empty( $r['ok'] );
}

/** A sign-out link for this visitor, then on to $redirect on this site (no confirmation screen). */
function wp_logout_url( $redirect = '' ) {
	$r = __wprs_host( array( 'op' => 'logout_url', 'request' => __wprs_ctx( 'request.id', '' ), 'redirect_to' => (string) $redirect ) );
	return (string) ( $r['url'] ?? '' );
}

/** Sign the visitor out (needs "users"): in your own form handler, after your nonce check. */
function __wprs_pluggable_wp_logout() {
	$r = __wprs_host( array( 'op' => 'logout_user', 'request' => __wprs_ctx( 'request.id', '' ) ) );
	if ( ! empty( $r['ok'] ) ) {
		// As in WordPress: nobody is signed in for the rest of this request.
		$GLOBALS['__wprs_request']['context']['user'] = array( 'id' => 0, 'roles' => array() );
	} elseif ( ! empty( $r['error'] ) ) {
		trigger_error( (string) $r['error'], E_USER_WARNING );
	}
}

function __wprs_pluggable_wp_clear_auth_cookie() {
	__wprs_pluggable_wp_logout();
}

/*
 * Calling other websites (needs the "network" permission; list hosts with a "Network:" header to
 * limit it). Only public addresses; 15 s and 5 MB at most. WordPress's response shape.
 */
/*
 * A cookie for this visitor, stored as rp_<plugin>__<name>; this plugin reads it back as
 * $_COOKIE['<name>']. Same arguments as PHP's setcookie() (expires: a Unix time, 0 = session).
 */
function rp_setcookie( $name, $value = '', $expires = 0, $path = '/', $domain = '', $secure = false, $httponly = true ) {
	if ( is_array( $expires ) ) {
		$o        = $expires;
		$expires  = (int) ( $o['expires'] ?? 0 );
		$path     = (string) ( $o['path'] ?? '/' );
		$httponly = $o['httponly'] ?? true;
		$same     = (string) ( $o['samesite'] ?? 'Lax' );
	}
	$max_age = 0;
	if ( $expires > 0 ) {
		$max_age = $expires > time() ? $expires - time() : -1;
	}
	$r = __wprs_host( array( 'op' => 'set_cookie', 'request' => __wprs_ctx( 'request.id', '' ), 'name' => (string) $name, 'value' => (string) $value, 'max_age' => $max_age, 'path' => $path ?: '/', 'http_only' => (bool) $httponly, 'same_site' => $same ?? 'Lax', 'secure' => (bool) $secure ) );
	if ( ! empty( $r['ok'] ) ) {
		$_COOKIE[ $name ] = (string) $value;
	}
	return ! empty( $r['ok'] );
}

// Nonces are made by the core for this plugin only (the action is namespaced to it), for the
// visitor's request being answered: wp_create_nonce() in a form or script, wp_verify_nonce() /
// check_admin_referer() / check_ajax_referer() when it comes back.

function __wprs_pluggable_wp_create_nonce( $action = -1 ) {
	$r = __wprs_host( array( 'op' => 'nonce_create', 'request' => __wprs_ctx( 'request.id', '' ), 'action' => (string) $action ) );
	return (string) ( $r['nonce'] ?? '' );
}

function __wprs_pluggable_wp_verify_nonce( $nonce, $action = -1 ) {
	if ( ! is_string( $nonce ) || '' === $nonce ) {
		return false;
	}
	$r = __wprs_host( array( 'op' => 'nonce_verify', 'request' => __wprs_ctx( 'request.id', '' ), 'action' => (string) $action, 'nonce' => $nonce ) );
	return empty( $r['valid'] ) ? false : 1;
}

function wp_nonce_field( $action = -1, $name = '_wpnonce', $referer = true, $display = true ) {
	$name  = esc_attr( $name );
	$field = '<input type="hidden" id="' . $name . '" name="' . $name . '" value="' . esc_attr( wp_create_nonce( $action ) ) . '" />';
	if ( $referer ) {
		$field .= '<input type="hidden" name="_wp_http_referer" value="' . esc_attr( (string) ( $_SERVER['REQUEST_URI'] ?? '' ) ) . '" />';
	}
	if ( $display ) {
		echo $field;
	}
	return $field;
}

function wp_nonce_url( $url, $action = -1, $name = '_wpnonce' ) {
	return add_query_arg( $name, wp_create_nonce( $action ), str_replace( '&amp;', '&', (string) $url ) );
}

function __wprs_pluggable_check_admin_referer( $action = -1, $query_arg = '_wpnonce' ) {
	$r = wp_verify_nonce( (string) ( $_REQUEST[ $query_arg ] ?? '' ), $action );
	if ( ! $r ) {
		wp_die( 'The link you followed has expired.', 'Something went wrong.', array( 'response' => 403 ) );
	}
	return $r;
}

function __wprs_pluggable_check_ajax_referer( $action = -1, $query_arg = false, $stop = true ) {
	if ( $query_arg ) {
		$nonce = $_REQUEST[ $query_arg ] ?? '';
	} else {
		$nonce = $_REQUEST['_ajax_nonce'] ?? ( $_REQUEST['_wpnonce'] ?? '' );
	}
	$r = wp_verify_nonce( (string) $nonce, $action );
	if ( $stop && false === $r ) {
		echo '-1';
		throw new __WPRS_Exit();
	}
	return $r;
}

function __wprs_pluggable_wp_generate_password( $length = 12, $special_chars = true, $extra_special_chars = false ) {
	$chars = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789' . ( $special_chars ? '!@#$%^&*()' : '' ) . ( $extra_special_chars ? '-_ []{}<>~`+=,.;:/?|' : '' );
	$out   = '';
	for ( $i = 0; $i < $length; $i++ ) {
		$out .= $chars[ random_int( 0, strlen( $chars ) - 1 ) ];
	}
	return $out;
}

function __wprs_pluggable_wp_rand( $min = 0, $max = 0 ) {
	return random_int( (int) $min, $max ? (int) $max : 4294967295 );
}

function wp_generate_uuid4() {
	$b    = random_bytes( 16 );
	$b[6] = chr( ord( $b[6] ) & 0x0f | 0x40 );
	$b[8] = chr( ord( $b[8] ) & 0x3f | 0x80 );
	return vsprintf( '%s%s-%s-%s-%s-%s%s%s', str_split( bin2hex( $b ), 4 ) );
}
