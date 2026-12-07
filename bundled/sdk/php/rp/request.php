<?php
/*
 * The request being answered: the JSON from the core, the visitor's request as $_GET/$_SERVER, and __wprs_ctx() to read it.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

$GLOBALS['__wprs'] = array(
	'filters'     => array(),
	'shortcodes'  => array(),
	'routes'      => array(),
	'post_types'  => array(),
	'post_statuses' => array(),
	'page_templates' => array(),
	'taxonomies'  => array(),
	'admin_pages' => array(),
	'public_pages' => array(),
	'ai_tools'     => array(),
	'meta_boxes'   => array(),
	'meta'         => array(),
	'blocks'      => array(),
	'block_types' => array(),
	'rewrite_rules' => array(),
	'query_vars'  => array(),
	'dashboard_widgets' => array(),
	'activate'    => array(),
	'deactivate'  => array(),
	'actions'     => array(),
	'options'     => array(),
);

// Served over HTTP, only the core may call: it sends the token it started this service with.
if ( PHP_SAPI === 'cli-server' ) {
	$__wprs_expect = (string) ( getenv( 'WP_RS_CALL_TOKEN' ) ?: getenv( 'WP_RS_TOKEN' ) );
	if ( '' !== $__wprs_expect && ! hash_equals( $__wprs_expect, (string) ( $_SERVER['HTTP_X_WP_RS_TOKEN'] ?? '' ) ) ) {
		http_response_code( 403 );
		header( 'Content-Type: application/json' );
		echo '{"error":"forbidden"}';
		exit;
	}
	unset( $__wprs_expect );
}

/**
 * Start answering one request: the JSON the core sent, and the visitor's request the PHP way.
 * Called once per run, or per call in a kept-running worker (after it forks a fresh copy).
 */
function __wprs_begin( $raw ) {
	$GLOBALS['__wprs_request'] = json_decode( (string) $raw, true ) ?: array( 'kind' => 'describe', 'args' => array(), 'context' => array() );

	// The visitor's request, the PHP way: $_GET, $_COOKIE (this plugin's own cookies) and $_SERVER.
	$__wprs_req = $GLOBALS['__wprs_request']['context']['request'] ?? array();
	if ( is_array( $__wprs_req ) && isset( $__wprs_req['method'] ) ) {
		$_GET    = (array) ( $__wprs_req['get'] ?? array() );
		$_COOKIE = (array) ( $__wprs_req['cookies'] ?? array() );
		$_REQUEST = $_GET;
		$_SERVER['REQUEST_METHOD']  = (string) $__wprs_req['method'];
		$_SERVER['REQUEST_URI']     = (string) ( $__wprs_req['path'] ?? '/' ) . ( empty( $_GET ) ? '' : '?' . http_build_query( $_GET ) );
		$_SERVER['REMOTE_ADDR']     = (string) ( $__wprs_req['ip'] ?? '' );
		$_SERVER['HTTP_USER_AGENT'] = (string) ( $__wprs_req['user_agent'] ?? '' );
		$_SERVER['HTTP_REFERER']    = (string) ( $__wprs_req['referer'] ?? '' );
		if ( ! empty( $__wprs_req['https'] ) ) {
			$_SERVER['HTTPS'] = 'on';
		}
		$_REQUEST = array_merge( $_GET, $_COOKIE );
	}

	// While the editor saves a post, plugins' save_post handlers read the form as $_POST.
	if ( ! empty( $GLOBALS['__wprs_request']['context']['request']['post'] ) && is_array( $GLOBALS['__wprs_request']['context']['request']['post'] ) ) {
		$_POST = $GLOBALS['__wprs_request']['context']['request']['post'];
	}

	// Anything the plugin prints while loading is discarded; replies are JSON only.
	ob_start();
}

// The request: the HTTP body under `php -S`; else stdin (one line when the core talks over the
// pipes, everything otherwise). A worker reads one per call at the end of this file.
if ( 'worker' !== getenv( 'WP_RS_MODE' ) ) {
	__wprs_begin( PHP_SAPI === 'cli-server' ? file_get_contents( 'php://input' ) : ( getenv( 'WP_RS_PIPE' ) ? (string) fgets( STDIN ) : stream_get_contents( STDIN ) ) );
}

function __wprs_ctx( $key = null, $default = null ) {
	$c = $GLOBALS['__wprs_request']['context'] ?? array();
	if ( null === $key ) {
		return $c;
	}
	$v = $c;
	foreach ( explode( '.', $key ) as $k ) {
		if ( ! is_array( $v ) || ! array_key_exists( $k, $v ) ) {
			return $default;
		}
		$v = $v[ $k ];
	}
	return $v;
}
