<?php
/*
 * Calling the core: __wprs_host() (host operations), rp_api() (the REST API) and the site log.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/** One host operation: get_option, update_option, apply_filters, do_action, rest, log. */
function __wprs_host( $op ) {
	$base  = __wprs_ctx( 'api.base', getenv( 'WP_RS_API' ) );
	$token = __wprs_ctx( 'api.token', getenv( 'WP_RS_TOKEN' ) );
	if ( ( ! $base || ! $token ) && ! getenv( 'WP_RS_PIPE' ) ) {
		return null;
	}
	// Over the pipes the core started this PHP with: no network needed (some hosts refuse local TCP).
	if ( getenv( 'WP_RS_PIPE' ) && PHP_SAPI === 'cli' ) {
		$name = (string) ( $op['op'] ?? '' );
		if ( ! preg_match( '/^(get_|query|count|cache_get|nonce_|can_|current_user|list_)/', $name ) ) {
			$GLOBALS['__wprs']['meta_cache'] = array();
		}
		fwrite( STDOUT, "\x1eRPHOST " . json_encode( $op, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR ) . "\n" );
		fflush( STDOUT );
		$res = fgets( STDIN );
		return false === $res ? null : json_decode( $res, true );
	}
	$url = rtrim( $base, '/' ) . '/rp/v1/host';
	// Anything but a plain read may change meta (saving a post, a query, another plugin): forget it.
	$name = (string) ( $op['op'] ?? '' );
	if ( ! preg_match( '/^(get_|query|count|cache_get|nonce_|can_|current_user|list_)/', $name ) ) {
		$GLOBALS['__wprs']['meta_cache'] = array();
	}
	// One connection kept open for all the core calls of this request (curl when available).
	if ( function_exists( 'curl_init' ) ) {
		static $ch = null;
		if ( null === $ch ) {
			$ch = curl_init();
		}
		curl_setopt_array( $ch, array(
			CURLOPT_URL            => $url,
			CURLOPT_POST           => true,
			CURLOPT_POSTFIELDS     => json_encode( $op ),
			CURLOPT_HTTPHEADER     => array( 'Content-Type: application/json', 'Authorization: Bearer ' . $token, 'Connection: keep-alive', 'X-RP-Request: ' . preg_replace( '/[^A-Za-z0-9]/', '', (string) __wprs_ctx( 'request.id', '' ) ) ),
			CURLOPT_RETURNTRANSFER => true,
			CURLOPT_TIMEOUT        => 30,
			CURLOPT_TCP_NODELAY    => true,
		) );
		$res = curl_exec( $ch );
		return false === $res ? null : json_decode( $res, true );
	}
	$ctx = stream_context_create( array( 'http' => array(
		'method'        => 'POST',
		'header'        => "Content-Type: application/json\r\nAuthorization: Bearer " . $token . "\r\nX-RP-Request: " . preg_replace( '/[^A-Za-z0-9]/', '', (string) __wprs_ctx( 'request.id', '' ) ) . "\r\n",
		'content'       => json_encode( $op ),
		'timeout'       => 30,
		'ignore_errors' => true,
	) ) );
	$res = @file_get_contents( $url, false, $ctx );
	return false === $res ? null : json_decode( $res, true );
}

/** Call any REST route of the site, e.g. wp_rs_api('GET', '/wp/v2/posts?per_page=3'). */
/* The site's REST API from the plugin (needs the matching permission): rp_api( 'GET', '/wp/v2/posts?per_page=3' ). */
function rp_api( $method, $path, $body = null ) {
	return wp_rs_api( $method, $path, $body );
}

function wp_rs_api( $method, $path, $body = null ) {
	$r = __wprs_host( array( 'op' => 'rest', 'method' => $method, 'path' => $path, 'body' => $body ) );
	return $r['data'] ?? null;
}

/** Write to the site log (Tools › Logs) under this plugin's name. $level: 'error', 'warning' or 'info'. */
function rp_log( $message, $level = 'info' ) {
	__wprs_host( array( 'op' => 'log', 'message' => (string) $message, 'level' => (string) $level ) );
}

function error_log_rs( $message ) {
	rp_log( $message, 'error' );
}
