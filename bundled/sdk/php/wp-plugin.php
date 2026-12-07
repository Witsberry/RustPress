<?php
/**
 * RustPress plugin SDK for PHP.
 *
 * Prepended automatically to PHP plugins (php -d auto_prepend_file=...), so a plugin written
 * the classic way — add_filter(), add_action(), add_shortcode(), register_rest_route(),
 * register_post_type(), add_menu_page() — runs against the Rust core unchanged.
 *
 * How it works: the core starts PHP with one JSON request (stdin, or the HTTP body when the
 * plugin is served with `php -S`). The plugin file runs and registers its callbacks; when it
 * finishes, this SDK runs the callbacks the request asks for and prints one JSON reply.
 */

if ( defined( 'WP_RS_SDK_LOADED' ) ) {
	return;
}
define( 'WP_RS_SDK_LOADED', true );
define( 'ABSPATH', __DIR__ . '/' );
define( 'WPINC', 'wp-includes' );
if ( ! defined( 'MINUTE_IN_SECONDS' ) ) {
	define( 'MINUTE_IN_SECONDS', 60 );
	define( 'HOUR_IN_SECONDS', 3600 );
	define( 'DAY_IN_SECONDS', 86400 );
}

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

/* ------------------------------------------------------------------ the page being rendered */

/** The current front-end page: url, is.*, title, post, archive, search, paged (empty in admin/REST). */
function rp_query( $key = null, $default = null ) {
	return __wprs_ctx( null === $key ? 'query' : 'query.' . $key, $default );
}
function is_singular() { return (bool) rp_query( 'is.singular', false ); }
function is_single() { return (bool) rp_query( 'is.single', false ); }
function is_page() { return (bool) rp_query( 'is.page', false ); }
function is_home() { return (bool) rp_query( 'is.home', false ); }
function is_front_page() { return (bool) rp_query( 'is.front_page', false ); }
function is_archive() { return (bool) rp_query( 'is.archive', false ); }
function is_search() { return (bool) rp_query( 'is.search', false ); }
function is_404() { return (bool) rp_query( 'is.404', false ); }
function is_paged() { return (int) rp_query( 'paged', 1 ) > 1; }
/** The block editor's canvas, Theme Options or a signed-in preview: not a visit (don't count it). */
function is_preview() { return (bool) rp_query( 'is.preview', false ); }
function get_queried_object_id() { return (int) rp_query( 'post.id', 0 ); }
function get_the_ID() { return ! empty( $GLOBALS['post'] ) && is_object( $GLOBALS['post'] ) ? (int) $GLOBALS['post']->ID : get_queried_object_id(); }
function get_post_type() { return rp_query( 'post.type', false ); }
function wp_get_document_title() { return (string) rp_query( 'title', '' ); }
/** The canonical URL of the current page. */
function wp_get_canonical_url() { return (string) ( rp_query( 'post.url' ) ?: rp_query( 'url', '' ) ); }

/* ------------------------------------------------------------------ email */

/**
 * Send email through the site's mail settings (needs the "mail" permission). The message is
 * queued and sent in the background with retries; true means it was accepted.
 */
function __wprs_pluggable_wp_mail( $to, $subject, $message, $headers = '', $attachments = array() ) {
	$reply = '';
	$html  = false;
	$cc    = array();
	$bcc   = array();
	foreach ( (array) $headers as $h ) {
		foreach ( preg_split( '/\r?\n/', (string) $h ) as $line ) {
			if ( stripos( $line, 'cc:' ) === 0 ) {
				$cc[] = trim( substr( $line, 3 ) );
			} elseif ( stripos( $line, 'bcc:' ) === 0 ) {
				$bcc[] = trim( substr( $line, 4 ) );
			} elseif ( stripos( $line, 'reply-to:' ) === 0 ) {
				$reply = trim( substr( $line, 9 ) );
			} elseif ( stripos( $line, 'content-type:' ) === 0 && stripos( $line, 'text/html' ) !== false ) {
				$html = true;
			}
		}
	}
	$html = 'text/html' === apply_filters( 'wp_mail_content_type', $html ? 'text/html' : 'text/plain' );
	// Attachments: the plugin's private files (a path under them, or relative to them).
	$files = array();
	foreach ( (array) $attachments as $a ) {
		$a = (string) $a;
		$at = strpos( $a, '/plugin-files/' );
		if ( false !== $at ) {
			$a = substr( $a, $at + 14 );
			$a = substr( $a, strpos( $a, '/' ) + 1 );
		}
		$files[] = ltrim( $a, '/' );
	}
	$args = array( 'op' => 'mail', 'to' => implode( ',', (array) $to ), 'cc' => implode( ',', $cc ), 'bcc' => implode( ',', $bcc ), 'subject' => (string) $subject, 'reply_to' => $reply, 'attachments' => $files );
	if ( $html ) {
		$args['message'] = '';
		$args['html']    = (string) $message;
	} else {
		$args['message'] = (string) $message;
	}
	$r = __wprs_host( $args );
	return ! empty( $r['ok'] );
}

/* ------------------------------------------------------------------ scheduled events (wp-cron) */

/** Run `$hook` (an action) every `$recurrence` (hourly, twicedaily, daily, weekly) from `$timestamp`. */
function wp_schedule_event( $timestamp, $recurrence, $hook, $args = array(), $wp_error = false ) {
	$r = __wprs_host( array( 'op' => 'cron_schedule', 'timestamp' => (int) $timestamp, 'recurrence' => $recurrence, 'hook' => $hook, 'args' => array_values( (array) $args ) ) );
	return ! empty( $r['ok'] ) ? true : ( $wp_error ? new WP_Error( 'schedule_event_false', $r['error'] ?? 'Could not schedule the event.' ) : false );
}

/** Run `$hook` once at `$timestamp`. */
function wp_schedule_single_event( $timestamp, $hook, $args = array(), $wp_error = false ) {
	$r = __wprs_host( array( 'op' => 'cron_schedule', 'timestamp' => (int) $timestamp, 'hook' => $hook, 'args' => array_values( (array) $args ) ) );
	return ! empty( $r['ok'] ) ? true : ( $wp_error ? new WP_Error( 'schedule_event_false', $r['error'] ?? 'Could not schedule the event.' ) : false );
}

/** Timestamp of the next run of `$hook` with these args, or false. */
function wp_next_scheduled( $hook, $args = array() ) {
	$r = __wprs_host( array( 'op' => 'cron_next', 'hook' => $hook, 'args' => array_values( (array) $args ) ) );
	return isset( $r['value'] ) && null !== $r['value'] ? (int) $r['value'] : false;
}

function wp_unschedule_event( $timestamp, $hook, $args = array() ) {
	$r = __wprs_host( array( 'op' => 'cron_unschedule', 'timestamp' => (int) $timestamp, 'hook' => $hook, 'args' => array_values( (array) $args ) ) );
	return ! empty( $r['ok'] );
}

/** Remove every scheduled `$hook` event (with these args; all of them when `$args` is null). */
function wp_clear_scheduled_hook( $hook, $args = null ) {
	$r = __wprs_host( array( 'op' => 'cron_clear', 'hook' => $hook, 'args' => null === $args ? null : array_values( (array) $args ) ) );
	return (int) ( $r['value'] ?? 0 );
}

function wp_unschedule_hook( $hook ) {
	return wp_clear_scheduled_hook( $hook, null );
}

function wp_get_schedules() {
	$r = __wprs_host( array( 'op' => 'cron_schedules' ) );
	return $r['value'] ?? array();
}

/* ------------------------------------------------------------------ hooks */

/* RustPress names for the core hooks that carry WordPress's wp_ prefix: rp_head is wp_head. */
function rp_hook_name( $hook ) {
	static $wp = array( 'enqueue_scripts', 'body_open', 'cron', 'dashboard_setup', 'footer', 'generate_attachment_metadata', 'get_attachment_url', 'handle_upload_prefilter', 'head', 'headers', 'insert_comment', 'insert_post', 'insert_post_data', 'loaded', 'login', 'login_failed', 'logout', 'mail', 'mail_failed', 'mail_from', 'mail_from_name', 'nav_menu_objects', 'set_comment_status', 'sitemaps_enabled', 'sitemaps_urls', 'update_nav_menu' );
	if ( is_string( $hook ) && 0 === strpos( $hook, 'rp_' ) && in_array( substr( $hook, 3 ), $wp, true ) ) {
		return 'wp_' . substr( $hook, 3 );
	}
	return $hook;
}

function add_filter( $hook, $callback, $priority = 10, $accepted_args = 1 ) {
	$hook = rp_hook_name( $hook );
	$GLOBALS['__wprs']['filters'][ $hook ][] = array( 'cb' => $callback, 'priority' => (int) $priority, 'args' => (int) $accepted_args, 'type' => 'filter' );
	return true;
}

function add_action( $hook, $callback, $priority = 10, $accepted_args = 1 ) {
	$hook = rp_hook_name( $hook );
	$GLOBALS['__wprs']['filters'][ $hook ][] = array( 'cb' => $callback, 'priority' => (int) $priority, 'args' => (int) $accepted_args, 'type' => 'action' );
	return true;
}

function remove_filter( $hook, $callback, $priority = 10 ) {
	if ( empty( $GLOBALS['__wprs']['filters'][ $hook ] ) ) {
		return false;
	}
	foreach ( $GLOBALS['__wprs']['filters'][ $hook ] as $i => $h ) {
		if ( $h['cb'] === $callback && $h['priority'] === (int) $priority ) {
			unset( $GLOBALS['__wprs']['filters'][ $hook ][ $i ] );
			return true;
		}
	}
	return false;
}

function remove_action( $hook, $callback, $priority = 10 ) {
	return remove_filter( $hook, $callback, $priority );
}

function has_filter( $hook, $callback = false ) {
	return ! empty( $GLOBALS['__wprs']['filters'][ $hook ] );
}

function has_action( $hook, $callback = false ) {
	return has_filter( $hook, $callback );
}

function __wprs_sorted( $hook ) {
	$list = $GLOBALS['__wprs']['filters'][ $hook ] ?? array();
	usort( $list, function ( $a, $b ) {
		return $a['priority'] <=> $b['priority'];
	} );
	return $list;
}

/**
 * Hooks reach every package, as in WordPress: this plugin's callbacks run here, then (when another
 * plugin or the core listens to the hook) theirs through the site. wp_rs_apply_filters() /
 * wp_rs_do_action() run only the others'. Lifecycle hooks the core fires (init, admin_menu…)
 * stay inside the plugin.
 */
function __wprs_elsewhere( $hook ) {
	$list = __wprs_ctx( 'hooks_elsewhere', array() );
	return is_array( $list ) && in_array( $hook, $list, true );
}

function apply_filters( $hook, $value, ...$args ) {
	foreach ( __wprs_sorted( $hook ) as $h ) {
		$value = call_user_func_array( $h['cb'], array_slice( array_merge( array( $value ), $args ), 0, max( 1, $h['args'] ) ) );
	}
	if ( __wprs_elsewhere( $hook ) ) {
		$value = wp_rs_apply_filters( $hook, $value, ...$args );
	}
	return $value;
}

function wp_rs_apply_filters( $hook, $value, ...$args ) {
	$r = __wprs_host( array( 'op' => 'apply_filters', 'hook' => $hook, 'value' => $value, 'args' => $args, 'request' => __wprs_ctx( 'request.id', '' ) ) );
	return ( is_array( $r ) && array_key_exists( 'value', $r ) ) ? $r['value'] : $value;
}

/**
 * Optional integrations: is another plugin running? Accepts WordPress's 'dir/file.php' form too.
 * Check, never assume ("Requires Plugins:" in the header is for hard needs).
 */
if ( ! function_exists( 'is_plugin_active' ) ) {
	function is_plugin_active( $plugin ) {
		$slug   = strtolower( (string) preg_replace( '#[/\\\\].*$|\.php$#', '', (string) $plugin ) );
		$active = __wprs_ctx( 'active_plugins', array() );
		return is_array( $active ) && in_array( $slug, $active, true );
	}
}

/**
 * Background jobs with retries: $hook (registered with add_action) runs later in a worker; throw
 * to fail it and it runs again after a growing pause (30 s, 2 min, 10 min by default).
 * $opts: delay, attempts, backoff (seconds per retry), timeout, unique, queue. Returns the job id.
 */
function wp_rs_queue_push( $hook, $args = array(), $opts = array() ) {
	$r = __wprs_host( array_merge( array( 'attempts' => 3 ), (array) $opts, array( 'op' => 'queue_push', 'hook' => (string) $hook, 'args' => array_values( (array) $args ) ) ) );
	if ( is_array( $r ) && ! empty( $r['error'] ) ) {
		throw new RuntimeException( $r['error'] );
	}
	return (int) ( $r['id'] ?? 0 );
}

function wp_rs_queue_cancel( $id = 0, $unique = '' ) {
	$r = __wprs_host( array( 'op' => 'queue_cancel', 'id' => (int) $id, 'unique' => (string) $unique ) );
	return (int) ( $r['cancelled'] ?? 0 );
}

/**
 * Private files (rp-content/plugin-files/<slug>/, never served directly): invoices, downloads,
 * exports. Hand one to a visitor from a page or route after your own checks:
 * return array( 'file' => 'invoices/42.pdf', 'download_name' => 'Invoice 42.pdf' ) ('inline' => true shows it).
 * Bytes you made: array( 'body_base64' => base64_encode( $png ), 'headers' => array( 'Content-Type' => 'image/png' ) ).
 */
function rp_file_put( $path, $data ) {
	$r = __wprs_host( array( 'op' => 'file_put', 'path' => (string) $path, 'data_base64' => base64_encode( (string) $data ) ) );
	if ( is_array( $r ) && ! empty( $r['error'] ) ) {
		throw new RuntimeException( $r['error'] );
	}
	return (int) ( $r['size'] ?? 0 );
}

/** A public file (generated CSS, fonts, images; no scripts, pages or SVG): returns its address, which changes with the content. */
function rp_public_file_put( $path, $data ) {
	$r = __wprs_host( array( 'op' => 'public_file_put', 'path' => (string) $path, 'data_base64' => base64_encode( (string) $data ) ) );
	if ( is_array( $r ) && ! empty( $r['error'] ) ) {
		throw new RuntimeException( $r['error'] );
	}
	return (string) ( $r['url'] ?? '' );
}

function rp_public_file_delete( $path ) {
	$r = __wprs_host( array( 'op' => 'public_file_delete', 'path' => (string) $path ) );
	return ! empty( $r['deleted'] );
}

function rp_file_get( $path ) {
	$r = __wprs_host( array( 'op' => 'file_get', 'path' => (string) $path, 'base64' => true ) );
	if ( ! is_array( $r ) || ! empty( $r['error'] ) ) {
		return false;
	}
	return base64_decode( (string) ( $r['data_base64'] ?? '' ) );
}

function rp_file_delete( $path ) {
	$r = __wprs_host( array( 'op' => 'file_delete', 'path' => (string) $path ) );
	return ! empty( $r['deleted'] );
}

/**
 * Realtime: send an event to browsers on one of the plugin's own channels ('<slug>-…',
 * 'private-<slug>-…', 'presence-<slug>-…') of a realtime app (Settings › Realtime; '' = the first).
 * Returns true, or a WP_Error-like array with 'error'.
 */
function rp_realtime_publish( $channel, $event, $data = null, $app_id = '' ) {
	$r = __wprs_host( array( 'op' => 'realtime_publish', 'app' => (string) $app_id, 'channel' => (string) $channel, 'event' => (string) $event, 'data' => $data ) );
	return empty( $r['error'] ) ? true : $r;
}

/** A notification in the admin bell for administrators; $group replaces an earlier one with the same group. */
function rp_notify_admins( $title, $body = '', $url = '', $group = null ) {
	$op = array( 'op' => 'notify', 'title' => (string) $title, 'body' => (string) $body, 'url' => (string) $url );
	if ( null !== $group ) {
		$op['group'] = (string) $group;
	}
	$r = __wprs_host( $op );
	return empty( $r['error'] );
}

function rp_file_exists( $path ) {
	$r = __wprs_host( array( 'op' => 'file_exists', 'path' => (string) $path ) );
	return ! empty( $r['value'] );
}

/** [ [ 'path' => …, 'size' => …, 'modified' => … ], … ] */
function rp_file_list( $prefix = '' ) {
	$r = __wprs_host( array( 'op' => 'file_list', 'prefix' => (string) $prefix ) );
	return is_array( $r ) ? ( $r['files'] ?? array() ) : array();
}

// Action Scheduler (WooCommerce's job library) functions, on the RustPress queue.
function __wprs_as_key( $hook, $args, $group ) {
	return 'as:' . md5( $hook . '|' . wp_json_encode( array_values( (array) $args ) ) . '|' . $group );
}
if ( ! function_exists( 'as_enqueue_async_action' ) ) {
	function as_enqueue_async_action( $hook, $args = array(), $group = '', $unique = false, $priority = 10 ) {
		return wp_rs_queue_push( $hook, $args, array( 'queue' => $group, 'unique' => $unique ? __wprs_as_key( $hook, $args, $group ) : '' ) );
	}
	function as_schedule_single_action( $timestamp, $hook, $args = array(), $group = '', $unique = false, $priority = 10 ) {
		return wp_rs_queue_push( $hook, $args, array( 'queue' => $group, 'delay' => max( 0, (int) $timestamp - time() ), 'unique' => $unique ? __wprs_as_key( $hook, $args, $group ) : '' ) );
	}
	function as_unschedule_action( $hook, $args = array(), $group = '' ) {
		return wp_rs_queue_cancel( 0, __wprs_as_key( $hook, $args, $group ) ) > 0 ? 1 : null;
	}
}

/** The installed version of another plugin (null when it isn't installed). */
function wp_rs_plugin_version( $slug ) {
	$r = __wprs_host( array( 'op' => 'plugin_active', 'slug' => (string) $slug ) );
	return ( is_array( $r ) && ! empty( $r['installed'] ) ) ? (string) $r['version'] : null;
}

function wp_rs_do_action( $hook, ...$args ) {
	$r = __wprs_host( array( 'op' => 'do_action', 'hook' => $hook, 'args' => $args, 'request' => __wprs_ctx( 'request.id', '' ) ) );
	return $r['output'] ?? '';
}

function do_action( $hook, ...$args ) {
	foreach ( __wprs_sorted( $hook ) as $h ) {
		call_user_func_array( $h['cb'], array_slice( $args, 0, max( 0, $h['args'] ) ) );
	}
	if ( __wprs_elsewhere( $hook ) ) {
		$out = wp_rs_do_action( $hook, ...$args );
		if ( is_string( $out ) && '' !== $out ) {
			echo $out; // phpcs:ignore -- other plugins' output, already escaped by them
		}
	}
}

function __wprs_is_dispatching() {
	return ! empty( $GLOBALS['__wprs_dispatching'] );
}

/* ------------------------------------------------------------------ registrations */

function add_shortcode( $tag, $callback ) {
	$GLOBALS['__wprs']['shortcodes'][ $tag ] = $callback;
}

function shortcode_atts( $pairs, $atts, $shortcode = '' ) {
	$atts = (array) $atts;
	$out  = array();
	foreach ( $pairs as $name => $default ) {
		$out[ $name ] = array_key_exists( $name, $atts ) ? $atts[ $name ] : $default;
	}
	return $out;
}

function register_rest_route( $namespace, $route, $args = array(), $override = false ) {
	$list = isset( $args['callback'] ) ? array( $args ) : $args;
	foreach ( $list as $a ) {
		$methods = $a['methods'] ?? 'GET';
		if ( is_string( $methods ) ) {
			$methods = array_map( 'trim', explode( ',', $methods ) );
		}
		$GLOBALS['__wprs']['routes'][] = array(
			'namespace' => trim( $namespace, '/' ),
			'route'     => '/' . ltrim( $route, '/' ),
			'methods'   => array_map( 'strtoupper', $methods ),
			'callback'  => $a['callback'] ?? null,
			'permission_callback' => $a['permission_callback'] ?? null,
			'csrf'      => ( $a['csrf'] ?? true ) !== false,
		);
	}
	return true;
}

function register_post_type( $name, $args = array() ) {
	$labels = $args['labels'] ?? array();
	$GLOBALS['__wprs']['post_types'][] = array(
		'name'         => $name,
		'label'        => $args['label'] ?? ( $labels['name'] ?? ucfirst( $name ) . 's' ),
		'singular'     => $labels['singular_name'] ?? ucfirst( $name ),
		'public'       => (bool) ( $args['public'] ?? false ),
		'hierarchical' => (bool) ( $args['hierarchical'] ?? false ),
		'show_ui'      => (bool) ( $args['show_ui'] ?? ( $args['public'] ?? false ) ),
		'show_in_rest' => isset( $args['show_in_rest'] ) ? (bool) $args['show_in_rest'] : null,
		'rest_base'    => $args['rest_base'] ?? $name,
		'supports'     => $args['supports'] ?? array( 'title', 'editor' ),
		'taxonomies'   => $args['taxonomies'] ?? array(),
		// true, false or the archive's own address ('shop'); unset: an archive at the type's base.
		'has_archive'  => isset( $args['has_archive'] ) ? ( is_string( $args['has_archive'] ) ? $args['has_archive'] : (bool) $args['has_archive'] ) : null,
		'publicly_queryable'  => isset( $args['publicly_queryable'] ) ? (bool) $args['publicly_queryable'] : null,
		'exclude_from_search' => isset( $args['exclude_from_search'] ) ? (bool) $args['exclude_from_search'] : null,
		'query_var'    => false === ( $args['query_var'] ?? null ) ? false : null,
		'rewrite'      => false === ( $args['rewrite'] ?? null ) ? false : null,
		'rewrite_slug' => is_array( $args['rewrite'] ?? null ) ? ( $args['rewrite']['slug'] ?? $name ) : $name,
		'menu_icon'    => $args['menu_icon'] ?? '',
		'show_in_menu' => isset( $args['show_in_menu'] ) ? ( is_string( $args['show_in_menu'] ) ? $args['show_in_menu'] : (bool) $args['show_in_menu'] ) : null,
		'menu_position' => isset( $args['menu_position'] ) ? (float) $args['menu_position'] : null,
		// 'product' or array( 'product', 'products' ): edit_products, publish_products…
		'capability_type' => is_array( $args['capability_type'] ?? null ) ? array_map( 'strval', array_values( $args['capability_type'] ) ) : (string) ( $args['capability_type'] ?? '' ),
		'capabilities' => (object) array_map( 'strval', (array) ( $args['capabilities'] ?? array() ) ),
	);
	return (object) array( 'name' => $name );
}

/* A template in the editor's Template list, from your templates/ folder (pages unless $post_types says otherwise). Extend "rp/canvas.html" for a page without the theme's header and footer. */
function rp_register_page_template( $file, $label = '', $post_types = array() ) {
	$GLOBALS['__wprs']['page_templates'][] = array( 'file' => (string) $file, 'label' => (string) $label, 'post_types' => array_values( (array) $post_types ) );
}

/* A status for your types (never public: like drafts); names <plugin>_… or wc-…, at most 20 characters. */
function register_post_status( $name, $args = array() ) {
	$GLOBALS['__wprs']['post_statuses'][] = array(
		'name'                   => $name,
		'label'                  => (string) ( $args['label'] ?? $name ),
		'post_types'             => array_values( (array) ( $args['post_types'] ?? array() ) ),
		'show_in_admin_all_list' => (bool) ( $args['show_in_admin_all_list'] ?? true ),
		'show_in_admin_status_list' => (bool) ( $args['show_in_admin_status_list'] ?? true ),
		'public'                 => ! empty( $args['public'] ),
	);
	return (object) array( 'name' => $name );
}

function register_taxonomy( $name, $object_type, $args = array() ) {
	$labels = $args['labels'] ?? array();
	$GLOBALS['__wprs']['taxonomies'][] = array(
		'name'         => $name,
		'label'        => $args['label'] ?? ( $labels['name'] ?? ucfirst( $name ) ),
		'singular'     => $labels['singular_name'] ?? ucfirst( $name ),
		'object_types' => (array) $object_type,
		'hierarchical' => (bool) ( $args['hierarchical'] ?? false ),
		'public'       => (bool) ( $args['public'] ?? true ),
		'show_ui'      => isset( $args['show_ui'] ) ? (bool) $args['show_ui'] : null,
		'publicly_queryable' => isset( $args['publicly_queryable'] ) ? (bool) $args['publicly_queryable'] : null,
		'show_in_rest' => isset( $args['show_in_rest'] ) ? (bool) $args['show_in_rest'] : null,
		'query_var'    => false === ( $args['query_var'] ?? null ) ? false : null,
		'rest_base'    => $args['rest_base'] ?? $name,
		'rewrite'      => false === ( $args['rewrite'] ?? null ) ? false : null,
		'rewrite_slug' => is_array( $args['rewrite'] ?? null ) ? ( $args['rewrite']['slug'] ?? $name ) : $name,
		// manage_terms, edit_terms, delete_terms, assign_terms: the capability each needs.
		'capabilities' => (object) array_map( 'strval', (array) ( $args['capabilities'] ?? array() ) ),
	);
	return true;
}

/**
 * register_block_type( 'shop/card', array( 'render_callback' => $cb, 'title' => 'Product card',
 * 'attributes' => array( 'title' => array( 'type' => 'string', 'default' => '' ) ) ) ), or a folder
 * with a block.json (its "render": "file:./render.php" is included with $attributes and $content).
 * Blocks with a title or attributes appear in the editor with a settings form and a live preview.
 */
function register_block_type( $name, $args = array() ) {
	if ( is_string( $name ) && ( is_dir( $name ) || substr( $name, -10 ) === 'block.json' ) ) {
		$file = is_dir( $name ) ? rtrim( $name, '/' ) . '/block.json' : $name;
		$meta = is_file( $file ) ? json_decode( (string) file_get_contents( $file ), true ) : null;
		if ( ! is_array( $meta ) || empty( $meta['name'] ) ) {
			return false;
		}
		$dir = dirname( $file );
		if ( ! isset( $args['render_callback'] ) && isset( $meta['render'] ) && strpos( $meta['render'], 'file:' ) === 0 ) {
			$render_file = realpath( $dir . '/' . ltrim( substr( $meta['render'], 5 ), './' ) );
			if ( $render_file && strpos( $render_file, realpath( $dir ) ) === 0 ) {
				$args['render_callback'] = function ( $attributes, $content ) use ( $render_file ) {
					$block = (object) array( 'attributes' => $attributes );
					ob_start();
					include $render_file;
					return ob_get_clean();
				};
			}
		}
		$args = array_merge( $meta, $args );
		$name = $meta['name'];
	}
	$GLOBALS['__wprs']['blocks'][ $name ] = $args['render_callback'] ?? function ( $attributes, $content ) { return $content; };
	if ( isset( $args['title'] ) || ! empty( $args['attributes'] ) ) {
		$GLOBALS['__wprs']['block_types'][ $name ] = array(
			'name'        => $name,
			'title'       => (string) ( $args['title'] ?? '' ),
			'description' => (string) ( $args['description'] ?? '' ),
			'category'    => (string) ( $args['category'] ?? '' ),
			'icon'        => is_string( $args['icon'] ?? null ) ? $args['icon'] : '',
			'keywords'    => array_values( (array) ( $args['keywords'] ?? array() ) ),
			'attributes'  => (object) ( $args['attributes'] ?? array() ),
			'post_types'  => array_values( (array) ( $args['post_types'] ?? array() ) ),
			'preview'     => (bool) ( $args['preview'] ?? true ),
		);
	}
	return true;
}
function unregister_block_type( $name ) {
	unset( $GLOBALS['__wprs']['blocks'][ $name ], $GLOBALS['__wprs']['block_types'][ $name ] );
	return true;
}
function register_block_type_from_metadata( $path, $args = array() ) {
	return register_block_type( $path, $args );
}

/**
 * Answer a public address at the site root, e.g. rp_register_page( '/sitemap.xml', $cb ).
 * {name} matches one path segment, a trailing * the rest. The callback gets
 * array( method, path, params, body, headers ) and returns HTML, or array( 'status', 'body', 'headers' ).
 */
function rp_register_page( $path, $callback, $methods = array( 'GET' ), $args = array() ) {
	// 'csrf' => false: accept posts from other sites carrying the visitor's cookies (a payment
	// page posting back). Webhooks from other servers carry no cookies and need nothing.
	$GLOBALS['__wprs']['public_pages'][ '/' . ltrim( $path, '/' ) ] = array( 'cb' => $callback, 'methods' => (array) $methods, 'csrf' => ( $args['csrf'] ?? true ) !== false );
}
/** An admin-ajax action (wp_ajax_<action>) that accepts requests from other sites. */
function rp_csrf_except_ajax( $action ) {
	$GLOBALS['__wprs']['csrf_except_ajax'][] = (string) $action;
}

/*
 * A tool for the site's AI agents and MCP clients:
 * rp_register_ai_tool( 'create_product', array( 'description' => 'Create a product as a draft', 'risk' => 'draft',
 *     'input_schema' => array( 'type' => 'object', 'properties' => array( 'title' => array( 'type' => 'string' ) ), 'required' => array( 'title' ) ) ),
 *     function ( $args, $ctx ) { return array( 'id' => rp_db_insert( 'products', array( 'title' => sanitize_text_field( $args['title'] ) ) ) ); } );
 * risk: 'read' (looks only), 'draft' (drafts or plugin data, nothing live) or 'ask' (changes the
 * site: runs once the owner approves; the default). ability: 'content' (default) or 'site'.
 * Validate $args like any input; return a string or an array with only what the agent needs.
 */
function rp_register_ai_tool( $name, $args, $callback ) {
	$GLOBALS['__wprs']['ai_tools'][ $name ] = array(
		'description'  => (string) ( $args['description'] ?? '' ),
		'input_schema' => $args['input_schema'] ?? array( 'type' => 'object', 'properties' => new stdClass() ),
		'risk'         => (string) ( $args['risk'] ?? 'ask' ),
		'ability'      => (string) ( $args['ability'] ?? 'content' ),
		'cb'           => $callback,
	);
}

/*
 * A box of fields on the post editor that RustPress draws, checks and saves as post meta:
 * rp_register_meta_box( 'product-data', array( 'title' => 'Product', 'post_types' => array( 'product' ),
 *     'context' => 'normal', 'fields' => array( array( 'key' => 'price', 'label' => 'Price', 'type' => 'number', 'min' => 0 ) ) ) );
 * Types: text, textarea, html, number, url, email, date, time, datetime, color, checkbox, select,
 * radio, image, file, post, user, repeater (with 'fields').
 */
function rp_register_meta_box( $id, $args ) {
	$GLOBALS['__wprs']['meta_boxes'][ $id ] = array(
		'id'         => $id,
		'title'      => (string) ( $args['title'] ?? $id ),
		'post_types' => array_values( (array) ( $args['post_types'] ?? $args['screen'] ?? array( 'post' ) ) ),
		'context'    => ( $args['context'] ?? 'normal' ) === 'side' ? 'side' : 'normal',
		'fields'     => array_values( (array) ( $args['fields'] ?? array() ) ),
		'keys'       => array_values( (array) ( $args['keys'] ?? array() ) ),
		'capability' => (string) ( $args['capability'] ?? '' ),
		'object'     => (string) ( $args['object'] ?? 'post' ),
		'taxonomies' => array_values( (array) ( $args['taxonomies'] ?? array() ) ),
	);
}
/* WordPress's add_meta_box(): the callback prints the box (receives the post); save in save_post from $_POST. */
function add_meta_box( $id, $title, $callback, $screen = null, $context = 'advanced', $priority = 'default', $callback_args = null ) {
	$GLOBALS['__wprs']['meta_boxes'][ $id ] = array(
		'id'         => $id,
		'title'      => (string) $title,
		'post_types' => array_values( (array) ( $screen ?: array( 'post' ) ) ),
		'context'    => 'side' === $context ? 'side' : 'normal',
		'fields'     => array(),
		'keys'       => array(),
		'capability' => '',
		'cb'         => $callback,
		'cb_args'    => $callback_args,
	);
}
function remove_meta_box( $id, $screen = null, $context = null ) {
	unset( $GLOBALS['__wprs']['meta_boxes'][ $id ] );
}
/* Post meta with a type (string, integer, number, boolean, array, object); show_in_rest puts it in the REST API. */
function register_post_meta( $post_type, $meta_key, $args = array() ) {
	$GLOBALS['__wprs']['meta'][] = array(
		'post_type'    => $post_type ? $post_type : '*',
		'key'          => $meta_key,
		'type'         => (string) ( $args['type'] ?? 'string' ),
		'default'      => $args['default'] ?? null,
		'show_in_rest' => ! empty( $args['show_in_rest'] ),
		'description'  => (string) ( $args['description'] ?? '' ),
		'revisions'    => ! empty( $args['revisions_enabled'] ),
	);
	return true;
}
/* The active theme's colours and fonts: array( 'colors' => [ name, value, css ], 'fonts', 'variables' ). */
function rp_design_tokens() {
	return __wprs_host( array( 'op' => 'design_tokens' ) );
}
/* Your templates/<name> as HTML (shortcodes, block renders, routes), as wc_get_template_html():
   the theme overrides it with templates/plugins/<your-slug>/<name>. The template sees $context
   plus site and theme_url (.html only). Lists: one call, loop in the template. '' (and a warning) when it can't be rendered. */
function rp_render_template( $name, $context = array() ) {
	$r = __wprs_host( array( 'op' => 'render_template', 'name' => (string) $name, 'context' => (object) $context ) );
	if ( ! is_array( $r ) || ! isset( $r['html'] ) ) {
		trigger_error( (string) ( $r['error'] ?? 'The template could not be rendered.' ), E_USER_WARNING );
		return '';
	}
	return (string) $r['html'];
}
/* Revisions of a post, newest first, as WordPress: post objects keyed by ID (needs content:read). */
function wp_get_post_revisions( $post_id, $args = array() ) {
	$id  = (int) ( is_object( $post_id ) ? $post_id->ID : $post_id );
	$r   = __wprs_host( array( 'op' => 'revisions', 'id' => $id ) );
	$out = array();
	foreach ( (array) ( $r['revisions'] ?? array() ) as $rev ) {
		$out[ (int) $rev['id'] ] = (object) array(
			'ID'           => (int) $rev['id'],
			'post_author'  => (string) $rev['author'],
			'post_date'    => (string) $rev['date'],
			'post_title'   => (string) $rev['title'],
			'post_content' => (string) ( $rev['content'] ?? '' ),
			'post_excerpt' => (string) ( $rev['excerpt'] ?? '' ),
			'post_parent'  => $id,
			'post_type'    => 'revision',
			'post_status'  => 'inherit',
		);
	}
	if ( ! empty( $args['posts_per_page'] ) && (int) $args['posts_per_page'] > 0 ) {
		$out = array_slice( $out, 0, (int) $args['posts_per_page'], true );
	}
	return ! empty( $args['fields'] ) && 'ids' === $args['fields'] ? array_keys( $out ) : $out;
}
/* Put a revision back, with the meta registered with revisions_enabled (needs content:write). */
function wp_restore_post_revision( $revision_id, $fields = null ) {
	$r = __wprs_host( array( 'op' => 'restore_revision', 'id' => (int) $revision_id ) );
	return isset( $r['post_id'] ) ? (int) $r['post_id'] : null;
}
function register_meta( $object_type, $meta_key, $args = array() ) {
	if ( 'post' === $object_type ) {
		return register_post_meta( $args['object_subtype'] ?? '', $meta_key, $args );
	}
	// Comment meta: typed and in the comments REST API with show_in_rest (object_subtype: a comment
	// type such as 'review'). User and term meta: accepted (get_*_meta works); not in the REST API.
	$GLOBALS['__wprs']['meta'][] = array(
		'object'       => (string) $object_type,
		'post_type'    => 'comment' === $object_type && ! empty( $args['object_subtype'] ) ? (string) $args['object_subtype'] : '*',
		'key'          => $meta_key,
		'type'         => (string) ( $args['type'] ?? 'string' ),
		'default'      => $args['default'] ?? null,
		'show_in_rest' => ! empty( $args['show_in_rest'] ),
		'description'  => (string) ( $args['description'] ?? '' ),
	);
	return in_array( $object_type, array( 'user', 'term', 'comment' ), true );
}
function register_term_meta( $taxonomy, $meta_key, $args = array() ) {
	return register_meta( 'term', $meta_key, $args );
}
/*
 * Meta read during this call: an object's fields come in one core call and are kept until it ends
 * (as WordPress's meta cache). A key the bulk read doesn't include (core-private, or not allowed in
 * bulk) is read on its own, as before. Writes forget the object.
 */
function __wprs_meta_cache( $kind, $id, $key ) {
	$c   =& $GLOBALS['__wprs']['meta_cache'];
	$c   = is_array( $c ) ? $c : array();
	$obj = $kind . ':' . (int) $id;
	if ( ! array_key_exists( $obj, $c ) ) {
		if ( count( $c ) > 2000 ) {
			$c = array();
		}
		$op      = array( 'op' => "get_{$kind}_meta", "{$kind}_id" => (int) $id, 'key' => '' );
		$r       = __wprs_host( $op );
		$c[ $obj ] = ( is_array( $r ) && isset( $r['value'] ) && is_array( $r['value'] ) ) ? array( 'all' => $r['value'], 'one' => array() ) : array( 'all' => null, 'one' => array() );
	}
	if ( is_array( $c[ $obj ]['all'] ) && array_key_exists( $key, $c[ $obj ]['all'] ) ) {
		return array( 'value' => $c[ $obj ]['all'][ $key ] );
	}
	if ( ! array_key_exists( $key, $c[ $obj ]['one'] ) ) {
		$c[ $obj ]['one'][ $key ] = __wprs_host( array( 'op' => "get_{$kind}_meta", "{$kind}_id" => (int) $id, 'key' => (string) $key ) );
	}
	return $c[ $obj ]['one'][ $key ];
}
function __wprs_meta_forget( $kind, $id ) {
	unset( $GLOBALS['__wprs']['meta_cache'][ $kind . ':' . (int) $id ] );
}
/* Meta as WordPress keeps it: a key may hold several values ( add_*_meta, get_*_meta( $id, $key ) ). */
function __wprs_meta_str( $value ) {
	return is_scalar( $value ) || null === $value ? (string) $value : serialize( $value );
}
function __wprs_meta( $op, $id_field, $id, $key, $value = null, $extra = array() ) {
	if ( 0 !== strpos( $op, 'get_' ) ) {
		__wprs_meta_forget( substr( $id_field, 0, -3 ), $id );
	}
	$a = array_merge( array( 'op' => $op, $id_field => (int) $id, 'key' => (string) $key ), $extra );
	if ( null !== $value ) {
		$a['value'] = __wprs_meta_str( $value );
	}
	return __wprs_host( $a );
}
function __wprs_meta_get( $kind, $id, $key, $single ) {
	if ( ! $single ) {
		// Every value of the key (or of every key), oldest first.
		$r = __wprs_meta( "get_{$kind}_meta", "{$kind}_id", $id, $key, null, array( 'all' => true ) );
		$v = $r['value'] ?? array();
		if ( '' === (string) $key ) {
			return array_map( function ( $vals ) { return array_map( 'maybe_unserialize', (array) $vals ); }, (array) $v );
		}
		return array_map( 'maybe_unserialize', (array) $v );
	}
	$r = '' === (string) $key ? __wprs_meta( "get_{$kind}_meta", "{$kind}_id", $id, $key ) : __wprs_meta_cache( $kind, $id, (string) $key );
	$v = $r['value'] ?? null;
	if ( '' === (string) $key ) {
		return array_map( function ( $x ) { return array( maybe_unserialize( $x ) ); }, (array) $v );
	}
	return null === $v ? '' : maybe_unserialize( $v );
}
function __wprs_meta_update( $kind, $id, $key, $value, $prev ) {
	$extra = '' === $prev || null === $prev ? array() : array( 'prev' => __wprs_meta_str( $prev ) );
	return ! empty( __wprs_meta( "update_{$kind}_meta", "{$kind}_id", $id, $key, $value, $extra )['ok'] );
}
function __wprs_meta_add( $kind, $id, $key, $value, $unique ) {
	return ! empty( __wprs_meta( "add_{$kind}_meta", "{$kind}_id", $id, $key, $value, array( 'unique' => (bool) $unique ) )['ok'] );
}
function __wprs_meta_delete( $kind, $id, $key, $value ) {
	$extra = '' === $value || null === $value ? array() : array( 'value' => __wprs_meta_str( $value ) );
	return ! empty( __wprs_meta( "delete_{$kind}_meta", "{$kind}_id", $id, $key, null, $extra )['ok'] );
}
function get_post_meta( $post_id, $key = '', $single = false ) { return __wprs_meta_get( 'post', $post_id, $key, $single ); }
function update_post_meta( $post_id, $key, $value, $prev_value = '' ) { return __wprs_meta_update( 'post', $post_id, $key, $value, $prev_value ); }
function add_post_meta( $post_id, $key, $value, $unique = false ) { return __wprs_meta_add( 'post', $post_id, $key, $value, $unique ); }
function delete_post_meta( $post_id, $key, $value = '' ) { return __wprs_meta_delete( 'post', $post_id, $key, $value ); }
function get_user_meta( $user_id, $key = '', $single = false ) { return __wprs_meta_get( 'user', $user_id, $key, $single ); }
function update_user_meta( $user_id, $key, $value, $prev = '' ) { return __wprs_meta_update( 'user', $user_id, $key, $value, $prev ); }
function add_user_meta( $user_id, $key, $value, $unique = false ) { return __wprs_meta_add( 'user', $user_id, $key, $value, $unique ); }
function delete_user_meta( $user_id, $key, $value = '' ) { return __wprs_meta_delete( 'user', $user_id, $key, $value ); }
function get_term_meta( $term_id, $key = '', $single = false ) { return __wprs_meta_get( 'term', $term_id, $key, $single ); }
function update_term_meta( $term_id, $key, $value, $prev = '' ) { return __wprs_meta_update( 'term', $term_id, $key, $value, $prev ); }
function add_term_meta( $term_id, $key, $value, $unique = false ) { return __wprs_meta_add( 'term', $term_id, $key, $value, $unique ); }
function delete_term_meta( $term_id, $key, $value = '' ) { return __wprs_meta_delete( 'term', $term_id, $key, $value ); }
function get_comment_meta( $comment_id, $key = '', $single = false ) { return __wprs_meta_get( 'comment', $comment_id, $key, $single ); }
function update_comment_meta( $comment_id, $key, $value, $prev = '' ) { return __wprs_meta_update( 'comment', $comment_id, $key, $value, $prev ); }
function add_comment_meta( $comment_id, $key, $value, $unique = false ) { return __wprs_meta_add( 'comment', $comment_id, $key, $value, $unique ); }
function delete_comment_meta( $comment_id, $key, $value = '' ) { return __wprs_meta_delete( 'comment', $comment_id, $key, $value ); }

/* ------------------------------------------------------------------ scripts and styles */

$GLOBALS['__wprs_registered_assets'] = array();
$GLOBALS['__wprs_assets']            = array();
$GLOBALS['__wprs_static_assets']     = array();

function __wprs_asset( $handle, $src, $type, $deps, $ver, $extra ) {
	return array_merge(
		array(
			'handle'        => (string) $handle,
			'src'           => (string) $src,
			'type'          => $type,
			'deps'          => array_values( (array) $deps ),
			'version'       => false === $ver || null === $ver ? '' : (string) $ver,
			'in_footer'     => false,
			'strategy'      => '',
			'module'        => false,
			'media'         => 'all',
			'where'         => array( 'front' ),
			'inline_before' => array(),
			'inline_after'  => array(),
		),
		$extra
	);
}
/* Queued during a hook (that page), or while the plugin loads (every front-end page). */
function __wprs_queue_asset( $a ) {
	if ( ! empty( $GLOBALS['__wprs_dispatching'] ) ) {
		$GLOBALS['__wprs_assets'][] = $a;
	} else {
		$GLOBALS['__wprs_static_assets'][] = $a;
	}
}
/* src: plugins_url( 'js/app.js', __FILE__ ), a path inside the plugin ('js/app.js') or an https address. */
function wp_register_script( $handle, $src, $deps = array(), $ver = false, $args = array() ) {
	$in_footer = is_array( $args ) ? ! empty( $args['in_footer'] ) : (bool) $args;
	$GLOBALS['__wprs_registered_assets'][ 'script:' . $handle ] = __wprs_asset( $handle, __wprs_rel_src( $src ), 'script', $deps, $ver, array( 'in_footer' => $in_footer, 'strategy' => is_array( $args ) ? (string) ( $args['strategy'] ?? '' ) : '' ) );
	return true;
}
function wp_enqueue_script( $handle, $src = '', $deps = array(), $ver = false, $args = array() ) {
	if ( '' !== $src ) {
		wp_register_script( $handle, $src, $deps, $ver, $args );
	}
	$a = $GLOBALS['__wprs_registered_assets'][ 'script:' . $handle ] ?? __wprs_asset( $handle, '', 'script', array(), false, array() );
	__wprs_queue_asset( $a );
}
function wp_register_style( $handle, $src, $deps = array(), $ver = false, $media = 'all' ) {
	$GLOBALS['__wprs_registered_assets'][ 'style:' . $handle ] = __wprs_asset( $handle, __wprs_rel_src( $src ), 'style', $deps, $ver, array( 'media' => (string) $media ) );
	return true;
}
function wp_enqueue_style( $handle, $src = '', $deps = array(), $ver = false, $media = 'all' ) {
	if ( '' !== $src ) {
		wp_register_style( $handle, $src, $deps, $ver, $media );
	}
	$a = $GLOBALS['__wprs_registered_assets'][ 'style:' . $handle ] ?? __wprs_asset( $handle, '', 'style', array(), false, array() );
	__wprs_queue_asset( $a );
}
function wp_add_inline_script( $handle, $data, $position = 'after' ) {
	__wprs_queue_asset( __wprs_asset( $handle, '', 'script', array(), false, 'before' === $position ? array( 'inline_before' => array( (string) $data ) ) : array( 'inline_after' => array( (string) $data ) ) ) );
	return true;
}
function wp_add_inline_style( $handle, $data ) {
	__wprs_queue_asset( __wprs_asset( $handle, '', 'style', array(), false, array( 'inline_after' => array( (string) $data ), 'inline_only' => true ) ) );
	return true;
}
function wp_localize_script( $handle, $object_name, $l10n ) {
	$name = preg_replace( '/[^A-Za-z0-9_$]/', '', (string) $object_name );
	$json = wp_json_encode( $l10n, JSON_HEX_TAG | JSON_HEX_AMP );
	return wp_add_inline_script( $handle, "var $name = $json;", 'before' );
}
function wp_script_is( $handle, $status = 'enqueued' ) {
	foreach ( $GLOBALS['__wprs_assets'] as $a ) {
		if ( 'script' === $a['type'] && $a['handle'] === $handle ) {
			return true;
		}
	}
	return 'registered' === $status && isset( $GLOBALS['__wprs_registered_assets'][ 'script:' . $handle ] );
}
function wp_style_is( $handle, $status = 'enqueued' ) {
	foreach ( $GLOBALS['__wprs_assets'] as $a ) {
		if ( 'style' === $a['type'] && $a['handle'] === $handle ) {
			return true;
		}
	}
	return 'registered' === $status && isset( $GLOBALS['__wprs_registered_assets'][ 'style:' . $handle ] );
}
function wp_dequeue_script( $handle ) {
	$GLOBALS['__wprs_assets'] = array_values( array_filter( $GLOBALS['__wprs_assets'], function ( $a ) use ( $handle ) { return ! ( 'script' === $a['type'] && $a['handle'] === $handle ); } ) );
}
function wp_dequeue_style( $handle ) {
	$GLOBALS['__wprs_assets'] = array_values( array_filter( $GLOBALS['__wprs_assets'], function ( $a ) use ( $handle ) { return ! ( 'style' === $a['type'] && $a['handle'] === $handle ); } ) );
}
/* This site's addresses for the plugin's own files become paths inside the plugin. */
function __wprs_rel_src( $src ) {
	$src = (string) $src;
	$slug = getenv( 'WP_RS_PLUGIN' );
	foreach ( array( '/rp-content/plugins/' . $slug . '/', '/wp-content/plugins/' . $slug . '/' ) as $marker ) {
		$i = strpos( $src, $marker );
		if ( false !== $i ) {
			return substr( $src, $i + strlen( $marker ) );
		}
	}
	return $src;
}

function __wprs_admin_page( $page_title, $menu_title, $capability, $menu_slug, $callback, $extra ) {
	$GLOBALS['__wprs']['admin_pages'][ $menu_slug ] = array_merge(
		array( 'slug' => $menu_slug, 'title' => $page_title, 'menu_title' => $menu_title, 'capability' => $capability, 'cb' => $callback, 'parent' => '', 'top_level' => false, 'icon' => '', 'position' => null, 'fullscreen' => false ),
		$extra
	);
}
/** A menu of its own; add_submenu_page( $menu_slug, … ) adds its sub-items. */
function add_menu_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '', $icon = '', $position = null ) {
	$icon = is_string( $icon ) ? preg_replace( '/^dashicons-/', '', $icon ) : '';
	__wprs_admin_page( $page_title, $menu_title, $capability, $menu_slug, $callback, array( 'top_level' => true, 'icon' => $icon, 'position' => is_numeric( $position ) ? (float) $position : null ) );
	return 'toplevel_page_' . $menu_slug;
}
/** Under a core menu ('options-general.php', 'edit.php?post_type=product'…), a plugin menu's slug, or null (no menu entry). */
function add_submenu_page( $parent, $page_title, $menu_title, $capability, $menu_slug, $callback = '', $position = null ) {
	$existing = $GLOBALS['__wprs']['admin_pages'][ $menu_slug ] ?? null;
	if ( $existing && $existing['top_level'] && $parent === $menu_slug ) {
		// WordPress's way to name a menu's first item: the top-level page stays as it is.
		$GLOBALS['__wprs']['admin_pages'][ $menu_slug ]['submenu_title'] = (string) $menu_title;
		if ( $callback ) {
			$GLOBALS['__wprs']['admin_pages'][ $menu_slug ]['cb'] = $callback;
		}
		return $parent . '_page_' . $menu_slug;
	}
	__wprs_admin_page( $page_title, $menu_title, $capability, $menu_slug, $callback, array( 'parent' => ( null === $parent || '' === $parent ) ? 'none' : (string) $parent ) );
	return $parent . '_page_' . $menu_slug;
}
function add_options_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'options-general.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_management_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'tools.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_theme_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'themes.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_users_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'users.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_dashboard_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'index.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_posts_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'edit.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_pages_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'edit.php?post_type=page', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_media_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'upload.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_comments_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'edit-comments.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
function add_plugins_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'plugins.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}
/**
 * A settings screen the core draws, checks and saves (no form to write): rp_add_settings_page( 'shop-settings',
 * array( 'title' => 'Shop', 'parent' => 'options-general.php', 'sections' => array( array( 'id' => 'general',
 * 'title' => 'General', 'fields' => array( array( 'key' => 'shop_currency', 'label' => 'Currency', 'type' => 'select',
 * 'options' => array( 'USD', 'EUR' ), 'default' => 'USD' ) ) ) ) ) ). Field types as in rp_register_meta_box; keys
 * are options named <plugin>_…; read them with get_option(). The rp_settings_saved action fires after a save.
 */
function rp_add_settings_page( $slug, $args = array() ) {
	__wprs_admin_page( $args['title'] ?? $slug, $args['menu_title'] ?? ( $args['title'] ?? $slug ), $args['capability'] ?? 'manage_options', $slug, '', array( 'parent' => $args['parent'] ?? 'options-general.php', 'top_level' => ! empty( $args['top_level'] ), 'icon' => $args['icon'] ?? '', 'position' => $args['position'] ?? null, 'sections' => array_values( (array) ( $args['sections'] ?? array() ) ), 'description' => (string) ( $args['description'] ?? '' ) ) );
}
/** A whole-window screen without the admin menu (page builders); $parent as add_submenu_page (null: no menu entry). */
function rp_add_fullscreen_page( $page_title, $capability, $menu_slug, $callback, $parent = null, $menu_title = '' ) {
	add_submenu_page( $parent, $page_title, $menu_title ? $menu_title : $page_title, $capability, $menu_slug, $callback );
	$GLOBALS['__wprs']['admin_pages'][ $menu_slug ]['fullscreen'] = true;
}

function register_activation_hook( $file, $callback ) {
	$GLOBALS['__wprs']['activate'][] = $callback;
}
function register_deactivation_hook( $file, $callback ) {
	$GLOBALS['__wprs']['deactivate'][] = $callback;
}

/* ------------------------------------------------------------------ calling the core */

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

function get_option( $name, $default = false ) {
	if ( array_key_exists( $name, $GLOBALS['__wprs']['options'] ) ) {
		return $GLOBALS['__wprs']['options'][ $name ];
	}
	if ( 'blogname' === $name ) {
		return __wprs_ctx( 'site.name', $default );
	}
	if ( 'blogdescription' === $name ) {
		return __wprs_ctx( 'site.description', $default );
	}
	if ( 'home' === $name ) {
		return rtrim( __wprs_ctx( 'site.home', '' ), '/' );
	}
	if ( 'siteurl' === $name ) {
		return rtrim( __wprs_ctx( 'site.url', '' ), '/' );
	}
	$r = __wprs_host( array( 'op' => 'get_option', 'name' => $name ) );
	$v = $r['value'] ?? null;
	if ( null === $v ) {
		// Not stored: the caller's default, else a registered default (register_setting). Not
		// cached, so a later update_option is seen.
		return ( false === $default && has_filter( 'default_option_' . $name ) ) ? apply_filters( 'default_option_' . $name, $default, $name, false ) : $default;
	} elseif ( is_string( $v ) && ( '{' === substr( $v, 0, 1 ) || '[' === substr( $v, 0, 1 ) ) ) {
		$d = json_decode( $v, true );
		$v = ( null === $d ) ? $v : $d;
	}
	$GLOBALS['__wprs']['options'][ $name ] = $v;
	return $v;
}

function update_option( $name, $value, $autoload = null ) {
	$GLOBALS['__wprs']['options'][ $name ] = $value;
	$r = __wprs_host( array( 'op' => 'update_option', 'name' => $name, 'value' => is_scalar( $value ) ? (string) $value : json_encode( $value ) ) );
	return ! empty( $r['ok'] );
}
function add_option( $name, $value = '' ) {
	return false === get_option( $name, false ) ? update_option( $name, $value ) : false;
}
/*
 * Object cache (Redis/Valkey/Memcached when the site has one, else the server's memory), as in
 * WordPress. Values are JSON (arrays, strings, numbers), up to 1 MB; $expire in seconds (0: up to
 * 30 days). Keys are per plugin; a request remembers what it already fetched.
 */
function wp_cache_get( $key, $group = '', $force = false, &$found = null ) {
	$k = $group . "\0" . $key;
	if ( ! $force && array_key_exists( $k, $GLOBALS['__wprs_cache'] ?? array() ) ) {
		$found = true;
		return $GLOBALS['__wprs_cache'][ $k ];
	}
	$r     = __wprs_host( array( 'op' => 'cache_get', 'key' => (string) $key, 'group' => (string) $group ) );
	$found = ! empty( $r['found'] );
	if ( ! $found ) {
		return false;
	}
	$GLOBALS['__wprs_cache'][ $k ] = $r['value'];
	return $r['value'];
}
function wp_cache_set( $key, $data, $group = '', $expire = 0 ) {
	$GLOBALS['__wprs_cache'][ $group . "\0" . $key ] = $data;
	$r = __wprs_host( array( 'op' => 'cache_set', 'key' => (string) $key, 'group' => (string) $group, 'value' => $data, 'ttl' => (int) $expire ) );
	return ! empty( $r['ok'] );
}
function wp_cache_add( $key, $data, $group = '', $expire = 0 ) {
	wp_cache_get( $key, $group, false, $found );
	return $found ? false : wp_cache_set( $key, $data, $group, $expire );
}
function wp_cache_replace( $key, $data, $group = '', $expire = 0 ) {
	wp_cache_get( $key, $group, false, $found );
	return $found ? wp_cache_set( $key, $data, $group, $expire ) : false;
}
function wp_cache_delete( $key, $group = '' ) {
	unset( $GLOBALS['__wprs_cache'][ $group . "\0" . $key ] );
	$r = __wprs_host( array( 'op' => 'cache_delete', 'key' => (string) $key, 'group' => (string) $group ) );
	return ! empty( $r['ok'] );
}
function wp_cache_incr( $key, $offset = 1, $group = '' ) {
	unset( $GLOBALS['__wprs_cache'][ $group . "\0" . $key ] );
	$r = __wprs_host( array( 'op' => 'cache_incr', 'key' => (string) $key, 'group' => (string) $group, 'by' => (int) $offset ) );
	return isset( $r['value'] ) ? (int) $r['value'] : false;
}
/** One more use of $key in a window of $window seconds: ['allowed', 'remaining', 'retry_after']. */
function rp_rate_limit( $key, $max, $window = 60 ) {
	return (array) __wprs_host( array( 'op' => 'rate_limit', 'key' => (string) $key, 'max' => (int) $max, 'window' => (int) $window ) );
}
function wp_cache_decr( $key, $offset = 1, $group = '' ) {
	return wp_cache_incr( $key, -$offset, $group );
}
function wp_cache_flush_group( $group ) {
	$GLOBALS['__wprs_cache'] = array();
	$r = __wprs_host( array( 'op' => 'cache_flush_group', 'group' => (string) $group ) );
	return ! empty( $r['ok'] );
}
function wp_cache_supports( $feature ) {
	return in_array( $feature, array( 'flush_group', 'add_multiple', 'get_multiple' ), true );
}
function wp_cache_get_multiple( $keys, $group = '', $force = false ) {
	$out = array();
	foreach ( $keys as $k ) {
		$out[ $k ] = wp_cache_get( $k, $group, $force );
	}
	return $out;
}
function wp_cache_add_multiple( $data, $group = '', $expire = 0 ) {
	$out = array();
	foreach ( $data as $k => $v ) {
		$out[ $k ] = wp_cache_add( $k, $v, $group, $expire );
	}
	return $out;
}
/* Transients live in the cache too (they may vanish early, as WordPress allows). */
function get_transient( $name ) {
	return wp_cache_get( $name, 'transient' );
}
function set_transient( $name, $value, $expiration = 0 ) {
	return wp_cache_set( $name, $value, 'transient', $expiration );
}
function delete_transient( $name ) {
	return wp_cache_delete( $name, 'transient' );
}

/*
 * The plugin's own tables: rp_db_create_table( 'orders', array( 'status' => 'string', 'total' => 'float' ), array( 'status' ) );
 * Types: int, float, bool, string (<= 191 chars), text, datetime, json; `id` is added. Values are
 * always bound, never SQL. Index the columns you filter or sort by. Every call returns the host's
 * reply: array( 'error' => '…' ) on failure. Writes empty the page cache unless $affects_pages is false.
 */
function rp_db_create_table( $table, $columns, $indexes = array() ) {
	return __wprs_host( array( 'op' => 'db_create_table', 'table' => $table, 'columns' => (object) $columns, 'indexes' => $indexes ) );
}
function rp_db_drop_table( $table ) {
	return __wprs_host( array( 'op' => 'db_drop_table', 'table' => $table ) );
}
function rp_db_insert( $table, $row, $affects_pages = true ) {
	$r = __wprs_host( array( 'op' => 'db_insert', 'table' => $table, 'row' => (object) $row, 'affects_pages' => $affects_pages ) );
	return isset( $r['id'] ) ? (int) $r['id'] : false;
}
function rp_db_update( $table, $where, $set, $affects_pages = true ) {
	$r = __wprs_host( array( 'op' => 'db_update', 'table' => $table, 'where' => (object) $where, 'set' => (object) $set, 'affects_pages' => $affects_pages ) );
	return isset( $r['updated'] ) ? (int) $r['updated'] : false;
}
function rp_db_delete( $table, $where, $affects_pages = true ) {
	$r = __wprs_host( array( 'op' => 'db_delete', 'table' => $table, 'where' => (object) $where, 'affects_pages' => $affects_pages ) );
	return isset( $r['deleted'] ) ? (int) $r['deleted'] : false;
}
function rp_db_count( $table, $where = array() ) {
	$r = __wprs_host( array( 'op' => 'db_count', 'table' => $table, 'where' => (object) $where ) );
	return isset( $r['value'] ) ? (int) $r['value'] : 0;
}
/**
 * Several table operations as one unit (all saved or none): ops like
 * array( 'op' => 'db_update', 'table' => 'stock', 'set' => …, 'where' => …, 'expect' => 1 );
 * '$0.id' in a value is the id operation 0 inserted. Returns the results, or a WP_Error-style
 * array( 'error' => …, 'failed_op' => n ) when it was rolled back.
 */
/** Registrations built from settings: ask the core to describe the plugin again (at most every 10 seconds). */
function rp_refresh_registrations() {
	$r = __wprs_host( array( 'op' => 'refresh_registrations' ) );
	return ! empty( $r['ok'] );
}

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

function rp_db_transaction( $ops ) {
	return __wprs_host( array( 'op' => 'db_transaction', 'ops' => array_values( $ops ) ) );
}
/* $args: order_by, order ('asc'|'desc'), limit (<= 1000, default 100), offset. */
function rp_db_select( $table, $where = array(), $args = array() ) {
	$r = __wprs_host( array_merge( array( 'op' => 'db_select', 'table' => $table, 'where' => (object) $where ), array_intersect_key( $args, array_flip( array( 'order_by', 'order', 'limit', 'offset' ) ) ) ) );
	return isset( $r['rows'] ) ? $r['rows'] : array();
}

function delete_option( $name ) {
	unset( $GLOBALS['__wprs']['options'][ $name ] );
	$r = __wprs_host( array( 'op' => 'delete_option', 'name' => $name ) );
	return ! empty( $r['ok'] );
}

/** A post, the shape WordPress code expects (from WP_Query / get_posts / get_post). */
#[AllowDynamicProperties]
class WP_Post {
	public $ID = 0;
	public $post_author = 0;
	public $post_date = '';
	public $post_date_gmt = '';
	public $post_content = '';
	public $post_title = '';
	public $post_excerpt = '';
	public $post_status = 'publish';
	public $comment_status = 'open';
	public $post_password = '';
	public $post_name = '';
	public $post_modified = '';
	public $post_parent = 0;
	public $guid = '';
	public $menu_order = 0;
	public $post_type = 'post';
	public $comment_count = 0;
	public $filter = 'raw';
	public function __construct( $data = array() ) {
		foreach ( (array) $data as $k => $v ) {
			$this->$k = $v;
		}
	}
	public function to_array() {
		return get_object_vars( $this );
	}
}

/** A post from the core's query reply. */
function __wprs_query_post( $p ) {
	$post = new WP_Post( array(
		'ID'            => (int) ( $p['id'] ?? 0 ),
		'post_author'   => (int) ( $p['author'] ?? 0 ),
		'post_date'     => str_replace( 'T', ' ', (string) ( $p['date'] ?? '' ) ),
		'post_date_gmt' => str_replace( 'T', ' ', (string) ( $p['date'] ?? '' ) ),
		'post_content'  => (string) ( $p['content'] ?? '' ),
		'post_title'    => (string) ( $p['title'] ?? '' ),
		'post_excerpt'  => (string) ( $p['excerpt'] ?? '' ),
		'post_status'   => (string) ( $p['status'] ?? 'publish' ),
		'post_name'     => (string) ( $p['slug'] ?? '' ),
		'post_modified' => str_replace( 'T', ' ', (string) ( $p['modified'] ?? '' ) ),
		'post_parent'   => (int) ( $p['parent'] ?? 0 ),
		'guid'          => (string) ( $p['url'] ?? '' ),
		'menu_order'    => (int) ( $p['menu_order'] ?? 0 ),
		'post_type'     => (string) ( $p['type'] ?? 'post' ),
	) );
	$post->featured_media = (int) ( $p['featured_media'] ?? 0 );
	if ( isset( $p['meta'] ) ) {
		$post->meta = (array) $p['meta'];
	}
	return $post;
}

/** Posts kept from queries by ID, so get_post() inside a loop doesn't ask again. */
$GLOBALS['__wprs_posts'] = array();

/**
 * WP_Query: post_type, post_status, posts_per_page, paged, offset, orderby (date, title,
 * menu_order, meta_value, meta_value_num, post__in, rand…), order, meta_key/meta_value,
 * meta_query (nested, compare =, !=, >, >=, <, <=, LIKE, IN, BETWEEN, EXISTS… type NUMERIC/DATE),
 * tax_query (field term_id/slug/name, operator IN/NOT IN/AND/EXISTS), s, author, post_parent,
 * post__in, post__not_in, cat, category_name, tag, fields => 'ids'. Published posts of public
 * types need no permission; drafts and private types need content:read.
 */
class WP_Query {
	public $query = array();
	public $query_vars = array();
	public $posts = array();
	public $post_count = 0;
	public $found_posts = 0;
	public $max_num_pages = 0;
	public $current_post = -1;
	public $in_the_loop = false;
	public $post = null;
	public function __construct( $query = '' ) {
		if ( ! empty( $query ) ) {
			$this->query( $query );
		}
	}
	public function query( $query ) {
		$this->query      = wp_parse_args( $query );
		$this->query_vars = $this->query;
		return $this->get_posts();
	}
	public function get( $key, $default = '' ) {
		return $this->query_vars[ $key ] ?? $default;
	}
	public function set( $key, $value ) {
		$this->query_vars[ $key ] = $value;
	}
	public function get_posts() {
		$ids = 'ids' === ( $this->query_vars['fields'] ?? '' );
		$r   = __wprs_host( array( 'op' => 'query_posts', 'args' => $this->query_vars, 'fields' => $ids ? 'ids' : '', 'content' => true, 'meta_keys' => (array) ( $this->query_vars['rp_meta_keys'] ?? array() ) ) );
		if ( ! is_array( $r ) || isset( $r['error'] ) ) {
			error_log_rs( (string) ( $r['error'] ?? 'WP_Query: the query failed' ) );
			$r = array();
		}
		$list = (array) ( $r['posts'] ?? array() );
		if ( $ids ) {
			$this->posts = array_map( 'intval', $list );
		} else {
			$this->posts = array_map( '__wprs_query_post', $list );
			foreach ( $this->posts as $p ) {
				$GLOBALS['__wprs_posts'][ $p->ID ] = $p;
			}
		}
		$this->post_count    = count( $this->posts );
		$this->found_posts   = (int) ( $r['found_posts'] ?? 0 );
		$this->max_num_pages = (int) ( $r['max_num_pages'] ?? 0 );
		$this->current_post  = -1;
		$this->post          = $this->posts[0] ?? null;
		return $this->posts;
	}
	public function have_posts() {
		if ( $this->current_post + 1 < $this->post_count ) {
			return true;
		}
		if ( $this->in_the_loop && $this->post_count > 0 ) {
			$this->in_the_loop = false;
			$this->rewind_posts();
		}
		return false;
	}
	public function the_post() {
		$this->in_the_loop = true;
		$this->current_post++;
		$this->post      = $this->posts[ $this->current_post ];
		$GLOBALS['post'] = $this->post;
	}
	public function next_post() {
		$this->current_post++;
		$this->post = $this->posts[ $this->current_post ] ?? null;
		return $this->post;
	}
	public function rewind_posts() {
		$this->current_post = -1;
		$this->post         = $this->posts[0] ?? null;
	}
	public function reset_postdata() {
		wp_reset_postdata();
	}
}

function get_posts( $args = array() ) {
	$args = wp_parse_args( $args, array( 'numberposts' => 5, 'post_type' => 'post', 'orderby' => 'date', 'order' => 'DESC' ) );
	if ( ! isset( $args['posts_per_page'] ) ) {
		$args['posts_per_page'] = $args['numberposts'];
	}
	if ( ! empty( $args['include'] ) ) {
		$args['post__in'] = wp_parse_id_list( $args['include'] );
	}
	if ( ! empty( $args['exclude'] ) ) {
		$args['post__not_in'] = wp_parse_id_list( $args['exclude'] );
	}
	if ( isset( $args['category'] ) && $args['category'] ) {
		$args['cat'] = (int) $args['category'];
	}
	$q = new WP_Query( $args );
	return $q->posts;
}

function wp_parse_id_list( $list ) {
	$list = is_array( $list ) ? $list : preg_split( '/[\s,]+/', (string) $list );
	return array_values( array_unique( array_filter( array_map( 'absint', $list ) ) ) );
}

/** One post by ID (any public type; drafts and private types need content:read), or a WP_Post. */
function get_post( $post = null, $output = 'OBJECT' ) {
	if ( $post instanceof WP_Post ) {
		$p = $post;
	} elseif ( null === $post || 0 === $post ) {
		$p = $GLOBALS['post'] ?? null;
		if ( ! $p && get_queried_object_id() ) {
			$p = get_post( get_queried_object_id() );
		}
	} else {
		$id = (int) $post;
		$p  = $GLOBALS['__wprs_posts'][ $id ] ?? null;
		if ( ! $p && $id > 0 ) {
			$r = __wprs_host( array( 'op' => 'query_posts', 'args' => array( 'p' => $id, 'post_type' => 'any', 'post_status' => 'any', 'posts_per_page' => 1 ), 'content' => true ) );
			if ( empty( $r['posts'] ) ) {
				$r = __wprs_host( array( 'op' => 'query_posts', 'args' => array( 'p' => $id, 'post_type' => 'any', 'posts_per_page' => 1 ), 'content' => true ) );
			}
			$p = empty( $r['posts'][0] ) ? null : __wprs_query_post( $r['posts'][0] );
			if ( $p ) {
				$GLOBALS['__wprs_posts'][ $id ] = $p;
			}
		}
	}
	if ( $p && 'ARRAY_A' === $output ) {
		return $p->to_array();
	}
	return $p;
}
function get_post_field( $field, $post = null, $context = 'display' ) {
	$p = get_post( $post );
	return $p ? ( $p->$field ?? '' ) : '';
}
function get_post_status( $post = null ) {
	$p = get_post( $post );
	return $p ? $p->post_status : false;
}
function get_page_by_path( $page_path, $output = 'OBJECT', $post_type = 'page' ) {
	$posts = get_posts( array( 'name' => basename( trim( (string) $page_path, '/' ) ), 'post_type' => $post_type, 'posts_per_page' => 1 ) );
	return $posts[0] ?? null;
}
// ------------------------------------------------------------------ writing content
// Through the site's REST API with this plugin's permissions (content:write to change posts,
// terms and comments; users to change users). Errors come back as WP_Error like WordPress.

/** A REST call that returns [status, data]. */
/**
 * user_has_cap as WordPress calls it: ( $allcaps, $caps, $args, $user ) → $allcaps. The core sends
 * ( $allowed, $user_id, $cap, $object_id, { caps, allcaps } ) and gets a yes or no back.
 */
function __wprs_user_has_cap( $req, $args ) {
	$allowed = (bool) ( $args[0] ?? false );
	$uid     = (int) ( $args[1] ?? 0 );
	$cap     = (string) ( $args[2] ?? '' );
	$info    = (array) ( $args[4] ?? array() );
	$caps    = array_values( (array) ( $info['caps'] ?? array( $cap ) ) );
	$allcaps = (array) ( $info['allcaps'] ?? array() );
	$wpargs  = isset( $args[3] ) ? array( $cap, $uid, (int) $args[3] ) : array( $cap, $uid );
	$user    = null;
	// What earlier callbacks decided: a callback that hands back $allcaps unchanged keeps it.
	if ( ! in_array( 'do_not_allow', $caps, true ) ) {
		$allcaps = array_merge( $allcaps, array_fill_keys( $caps, $allowed ) );
	}
	foreach ( __wprs_sorted( 'user_has_cap' ) as $h ) {
		if ( 'filter' !== $h['type'] || ( isset( $req['priority'] ) && (int) $h['priority'] !== (int) $req['priority'] ) ) {
			continue;
		}
		if ( null === $user && $h['args'] >= 4 ) {
			// Built from what the core sent; the rest of the user loads only if a callback reads it
			// (a lookup per check made admin pages many times slower).
			$user = new __WPRS_Lazy_User( $uid, array_values( (array) ( $info['roles'] ?? array() ) ), $allcaps );
		}
		$r = call_user_func_array( $h['cb'], array_slice( array( $allcaps, $caps, $wpargs, $user ), 0, max( 1, $h['args'] ) ) );
		if ( is_array( $r ) ) {
			$allcaps = $r;
			$allowed = ! in_array( 'do_not_allow', $caps, true );
			foreach ( $caps as $c ) {
				$allowed = $allowed && ! empty( $allcaps[ $c ] );
			}
		} elseif ( is_bool( $r ) ) {
			// A callback that answers yes or no for the capability asked.
			$allowed = $r;
			$allcaps = array_merge( $allcaps, array_fill_keys( $caps, $r ) );
		}
	}
	return $allowed;
}
function __wprs_rest( $method, $path, $body = null ) {
	$r = __wprs_host( array( 'op' => 'rest', 'method' => $method, 'path' => $path, 'body' => $body ) );
	return array( (int) ( $r['status'] ?? 500 ), $r['data'] ?? null );
}
function __wprs_rest_error( $status, $data, $code = 'rest_error' ) {
	return new WP_Error( is_array( $data ) && isset( $data['code'] ) ? $data['code'] : $code, is_array( $data ) && isset( $data['message'] ) ? $data['message'] : 'The request failed (' . $status . ').', array( 'status' => $status ) );
}
/** The REST collection of a content type (posts, pages, media, or its rest_base). */
function __wprs_rest_base( $type ) {
	$map = array( 'post' => 'posts', 'page' => 'pages', 'attachment' => 'media' );
	if ( isset( $map[ $type ] ) ) {
		return $map[ $type ];
	}
	static $cache = array();
	if ( ! isset( $cache[ $type ] ) ) {
		list( $st, $d ) = __wprs_rest( 'GET', '/wp/v2/types/' . rawurlencode( $type ) );
		$cache[ $type ] = ( 200 === $st && ! empty( $d['rest_base'] ) ) ? $d['rest_base'] : $type;
	}
	return $cache[ $type ];
}
function __wprs_post_body( $postarr ) {
	$keys = array( 'post_title' => 'title', 'post_content' => 'content', 'post_excerpt' => 'excerpt', 'post_status' => 'status', 'post_name' => 'slug', 'post_author' => 'author', 'post_parent' => 'parent', 'menu_order' => 'menu_order', 'post_password' => 'password', 'comment_status' => 'comment_status', 'ping_status' => 'ping_status', 'post_date' => 'date', 'post_date_gmt' => 'date_gmt' );
	$body = array();
	foreach ( $keys as $wp => $rest ) {
		if ( array_key_exists( $wp, $postarr ) ) {
			$body[ $rest ] = $postarr[ $wp ];
		}
	}
	if ( isset( $body['date'] ) ) {
		$body['date'] = str_replace( ' ', 'T', (string) $body['date'] );
	}
	if ( ! empty( $postarr['meta_input'] ) && is_array( $postarr['meta_input'] ) ) {
		$body['meta'] = $postarr['meta_input'];
	}
	if ( ! empty( $postarr['post_category'] ) ) {
		$body['categories'] = array_map( 'intval', (array) $postarr['post_category'] );
	}
	if ( ! empty( $postarr['tags_input'] ) ) {
		$body['tags'] = array_map( 'intval', array_filter( (array) $postarr['tags_input'], 'is_numeric' ) );
	}
	if ( isset( $postarr['_thumbnail_id'] ) ) {
		$body['featured_media'] = (int) $postarr['_thumbnail_id'];
	}
	return $body;
}
/** wp_insert_post(): the new post's ID, or 0 / WP_Error ($wp_error). */
function wp_insert_post( $postarr, $wp_error = false, $fire_after_hooks = true ) {
	$postarr = is_object( $postarr ) ? get_object_vars( $postarr ) : (array) $postarr;
	if ( ! empty( $postarr['ID'] ) ) {
		return wp_update_post( $postarr, $wp_error );
	}
	$type = $postarr['post_type'] ?? 'post';
	$body = __wprs_post_body( $postarr );
	if ( ! isset( $body['status'] ) ) {
		$body['status'] = 'draft';
	}
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_rest_base( $type ), $body );
	if ( $st >= 300 || empty( $d['id'] ) ) {
		return $wp_error ? __wprs_rest_error( $st, $d, 'db_insert_error' ) : 0;
	}
	$id = (int) $d['id'];
	// Meta the REST API doesn't show (keys not registered for it).
	foreach ( (array) ( $postarr['meta_input'] ?? array() ) as $k => $v ) {
		if ( ! isset( $d['meta'][ $k ] ) ) {
			update_post_meta( $id, $k, $v );
		}
	}
	foreach ( (array) ( $postarr['tax_input'] ?? array() ) as $tax => $terms ) {
		wp_set_object_terms( $id, $terms, $tax );
	}
	unset( $GLOBALS['__wprs_posts'][ $id ] );
	return $id;
}
function wp_update_post( $postarr = array(), $wp_error = false, $fire_after_hooks = true ) {
	$postarr = is_object( $postarr ) ? get_object_vars( $postarr ) : (array) $postarr;
	$id      = (int) ( $postarr['ID'] ?? 0 );
	$current = $id ? get_post( $id ) : null;
	if ( ! $current ) {
		return $wp_error ? new WP_Error( 'invalid_post', 'Invalid post ID.' ) : 0;
	}
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_rest_base( $current->post_type ) . '/' . $id, __wprs_post_body( $postarr ) );
	if ( $st >= 300 ) {
		return $wp_error ? __wprs_rest_error( $st, $d, 'db_update_error' ) : 0;
	}
	foreach ( (array) ( $postarr['meta_input'] ?? array() ) as $k => $v ) {
		if ( ! isset( $d['meta'][ $k ] ) ) {
			update_post_meta( $id, $k, $v );
		}
	}
	foreach ( (array) ( $postarr['tax_input'] ?? array() ) as $tax => $terms ) {
		wp_set_object_terms( $id, $terms, $tax );
	}
	unset( $GLOBALS['__wprs_posts'][ $id ] );
	return $id;
}
function wp_delete_post( $postid = 0, $force_delete = false ) {
	$p = get_post( $postid );
	if ( ! $p ) {
		return false;
	}
	list( $st ) = __wprs_rest( 'DELETE', '/wp/v2/' . __wprs_rest_base( $p->post_type ) . '/' . (int) $p->ID . ( $force_delete ? '?force=true' : '' ) );
	unset( $GLOBALS['__wprs_posts'][ $p->ID ] );
	return $st < 300 ? $p : false;
}
function wp_trash_post( $post_id = 0 ) {
	return wp_delete_post( $post_id, false );
}
function wp_count_posts( $type = 'post', $perm = '' ) {
	$counts = array( 'publish' => 0, 'draft' => 0, 'pending' => 0, 'private' => 0, 'future' => 0, 'trash' => 0 );
	foreach ( array_keys( $counts ) as $status ) {
		$q = new WP_Query( array( 'post_type' => $type, 'post_status' => $status, 'posts_per_page' => 1, 'fields' => 'ids' ) );
		$counts[ $status ] = $q->found_posts;
	}
	return (object) $counts;
}
function get_edit_post_link( $post = 0, $context = 'display' ) {
	$p = get_post( $post ?: null );
	return $p ? admin_url( 'post.php?post=' . (int) $p->ID . '&action=edit' ) : '';
}
function set_post_thumbnail( $post, $thumbnail_id ) {
	$p = get_post( $post );
	return $p ? (bool) wp_update_post( array( 'ID' => $p->ID, '_thumbnail_id' => (int) $thumbnail_id ) ) : false;
}

// ------------------------------------------------------------------ terms

/** A term, the shape WordPress code expects. */
#[AllowDynamicProperties]
class WP_Term {
	public $term_id = 0;
	public $name = '';
	public $slug = '';
	public $term_group = 0;
	public $term_taxonomy_id = 0;
	public $taxonomy = '';
	public $description = '';
	public $parent = 0;
	public $count = 0;
	public $filter = 'raw';
	public function __construct( $d = array() ) {
		foreach ( (array) $d as $k => $v ) {
			$this->$k = $v;
		}
	}
}
function __wprs_tax_base( $taxonomy ) {
	$map = array( 'category' => 'categories', 'post_tag' => 'tags' );
	if ( isset( $map[ $taxonomy ] ) ) {
		return $map[ $taxonomy ];
	}
	static $cache = array();
	if ( ! isset( $cache[ $taxonomy ] ) ) {
		list( $st, $d ) = __wprs_rest( 'GET', '/wp/v2/taxonomies/' . rawurlencode( $taxonomy ) );
		$cache[ $taxonomy ] = ( 200 === $st && ! empty( $d['rest_base'] ) ) ? $d['rest_base'] : $taxonomy;
	}
	return $cache[ $taxonomy ];
}
function __wprs_term( $t, $taxonomy ) {
	return new WP_Term( array( 'term_id' => (int) $t['id'], 'term_taxonomy_id' => (int) $t['id'], 'name' => (string) $t['name'], 'slug' => (string) $t['slug'], 'taxonomy' => (string) ( $t['taxonomy'] ?? $taxonomy ), 'description' => (string) ( $t['description'] ?? '' ), 'parent' => (int) ( $t['parent'] ?? 0 ), 'count' => (int) ( $t['count'] ?? 0 ) ) );
}
/** get_terms( array( 'taxonomy' => 'product_cat', 'hide_empty' => false, 'parent' => 0, 'search', 'slug', 'include', 'number', 'orderby', 'order', 'fields' ) ). */
function get_terms( $args = array(), $deprecated = '' ) {
	if ( is_string( $args ) && '' !== $args && ! str_contains( $args, '=' ) ) {
		$args = wp_parse_args( $deprecated, array( 'taxonomy' => $args ) );
	}
	$args = wp_parse_args( $args, array( 'taxonomy' => 'category', 'hide_empty' => true, 'number' => 100 ) );
	$out  = array();
	foreach ( (array) $args['taxonomy'] as $tax ) {
		$q = array( 'per_page' => min( 100, max( 1, (int) ( $args['number'] ?: 100 ) ) ), 'hide_empty' => $args['hide_empty'] ? 'true' : 'false' );
		foreach ( array( 'search', 'parent', 'orderby', 'order', 'post' ) as $k ) {
			if ( isset( $args[ $k ] ) && '' !== $args[ $k ] ) {
				$q[ $k ] = $args[ $k ];
			}
		}
		if ( ! empty( $args['slug'] ) ) {
			$q['slug'] = implode( ',', (array) $args['slug'] );
		}
		if ( ! empty( $args['include'] ) ) {
			$q['include'] = implode( ',', wp_parse_id_list( $args['include'] ) );
		}
		if ( ! empty( $args['object_ids'] ) ) {
			$q['post'] = (int) ( (array) $args['object_ids'] )[0];
		}
		list( $st, $list ) = __wprs_rest( 'GET', '/wp/v2/' . __wprs_tax_base( $tax ) . '?' . http_build_query( $q ) );
		if ( $st >= 300 ) {
			return __wprs_rest_error( $st, $list, 'invalid_taxonomy' );
		}
		foreach ( (array) $list as $t ) {
			$out[] = __wprs_term( $t, $tax );
		}
	}
	$fields = $args['fields'] ?? 'all';
	if ( 'ids' === $fields ) {
		return wp_list_pluck( $out, 'term_id' );
	}
	if ( 'names' === $fields ) {
		return wp_list_pluck( $out, 'name' );
	}
	if ( 'id=>name' === $fields ) {
		return wp_list_pluck( $out, 'name', 'term_id' );
	}
	return $out;
}
function get_term( $term, $taxonomy = '', $output = 'OBJECT' ) {
	if ( $term instanceof WP_Term ) {
		return $term;
	}
	$taxonomy = $taxonomy ? $taxonomy : 'category';
	list( $st, $t ) = __wprs_rest( 'GET', '/wp/v2/' . __wprs_tax_base( $taxonomy ) . '/' . (int) $term );
	return ( 200 === $st && ! empty( $t['id'] ) ) ? __wprs_term( $t, $taxonomy ) : null;
}
function get_term_by( $field, $value, $taxonomy = '', $output = 'OBJECT' ) {
	if ( 'id' === $field || 'term_id' === $field ) {
		return get_term( (int) $value, $taxonomy ) ?: false;
	}
	$args = array( 'taxonomy' => $taxonomy, 'hide_empty' => false, 'number' => 100 );
	if ( 'slug' === $field ) {
		$args['slug'] = $value;
	} else {
		$args['search'] = $value;
	}
	foreach ( (array) get_terms( $args ) as $t ) {
		if ( ( 'slug' === $field && $t->slug === $value ) || ( 'name' === $field && 0 === strcasecmp( $t->name, (string) $value ) ) ) {
			return $t;
		}
	}
	return false;
}
function term_exists( $term, $taxonomy = '', $parent = null ) {
	$t = is_numeric( $term ) ? get_term( (int) $term, $taxonomy ) : ( get_term_by( 'slug', sanitize_title( $term ), $taxonomy ) ?: get_term_by( 'name', $term, $taxonomy ) );
	return $t ? array( 'term_id' => $t->term_id, 'term_taxonomy_id' => $t->term_taxonomy_id ) : null;
}
function wp_insert_term( $term, $taxonomy, $args = array() ) {
	$body = array( 'name' => (string) $term );
	foreach ( array( 'slug', 'description', 'parent' ) as $k ) {
		if ( isset( $args[ $k ] ) ) {
			$body[ $k ] = $args[ $k ];
		}
	}
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_tax_base( $taxonomy ), $body );
	if ( $st >= 300 || empty( $d['id'] ) ) {
		return __wprs_rest_error( $st, $d, 'term_exists' );
	}
	return array( 'term_id' => (int) $d['id'], 'term_taxonomy_id' => (int) $d['id'] );
}
function wp_update_term( $term_id, $taxonomy, $args = array() ) {
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_tax_base( $taxonomy ) . '/' . (int) $term_id, array_intersect_key( (array) $args, array_flip( array( 'name', 'slug', 'description', 'parent' ) ) ) );
	return $st >= 300 ? __wprs_rest_error( $st, $d ) : array( 'term_id' => (int) $term_id, 'term_taxonomy_id' => (int) $term_id );
}
function wp_delete_term( $term, $taxonomy, $args = array() ) {
	list( $st ) = __wprs_rest( 'DELETE', '/wp/v2/' . __wprs_tax_base( $taxonomy ) . '/' . (int) $term . '?force=true' );
	return $st < 300;
}
/** The terms of a post. */
function wp_get_post_terms( $post_id = 0, $taxonomy = 'post_tag', $args = array() ) {
	$terms = get_terms( array_merge( (array) $args, array( 'taxonomy' => $taxonomy, 'hide_empty' => false, 'object_ids' => (int) $post_id, 'post' => (int) $post_id ) ) );
	return $terms;
}
function wp_get_object_terms( $object_ids, $taxonomies, $args = array() ) {
	$out = array();
	foreach ( (array) $object_ids as $id ) {
		foreach ( (array) $taxonomies as $tax ) {
			$out = array_merge( $out, (array) wp_get_post_terms( $id, $tax, $args ) );
		}
	}
	return $out;
}
function get_the_terms( $post, $taxonomy ) {
	$p = get_post( $post );
	if ( ! $p ) {
		return false;
	}
	$terms = wp_get_post_terms( $p->ID, $taxonomy );
	return $terms ? $terms : false;
}
function get_the_category( $post_id = false ) {
	return (array) get_the_terms( $post_id ? $post_id : null, 'category' );
}
function get_the_tags( $post_id = 0 ) {
	return get_the_terms( $post_id ? $post_id : null, 'post_tag' );
}
function get_categories( $args = '' ) {
	return get_terms( array_merge( array( 'taxonomy' => 'category' ), wp_parse_args( $args ) ) );
}
function get_tags( $args = '' ) {
	return get_terms( array_merge( array( 'taxonomy' => 'post_tag' ), wp_parse_args( $args ) ) );
}
function has_term( $term = '', $taxonomy = '', $post = null ) {
	$terms = get_the_terms( $post, $taxonomy );
	if ( ! $terms ) {
		return false;
	}
	if ( '' === $term || array() === $term ) {
		return true;
	}
	foreach ( (array) $term as $t ) {
		foreach ( $terms as $x ) {
			if ( (string) $t === (string) $x->term_id || $t === $x->slug || $t === $x->name ) {
				return true;
			}
		}
	}
	return false;
}
function has_category( $category = '', $post = null ) {
	return has_term( $category, 'category', $post );
}
function has_tag( $tag = '', $post = null ) {
	return has_term( $tag, 'post_tag', $post );
}
function get_term_link( $term, $taxonomy = '' ) {
	list( $st, $t ) = __wprs_rest( 'GET', '/wp/v2/' . __wprs_tax_base( $taxonomy ?: ( is_object( $term ) ? $term->taxonomy : 'category' ) ) . '/' . (int) ( is_object( $term ) ? $term->term_id : $term ) );
	return ( 200 === $st && ! empty( $t['link'] ) ) ? $t['link'] : new WP_Error( 'invalid_term', 'Empty Term.' );
}
/** Set a post's terms (IDs, slugs or names; new names are created). $append keeps the old ones. */
function wp_set_object_terms( $object_id, $terms, $taxonomy, $append = false ) {
	$p = get_post( $object_id );
	if ( ! $p ) {
		return new WP_Error( 'invalid_post', 'Invalid post ID.' );
	}
	$ids = array();
	foreach ( (array) $terms as $t ) {
		if ( is_int( $t ) || ( is_string( $t ) && ctype_digit( $t ) ) ) {
			$ids[] = (int) $t;
			continue;
		}
		$found = get_term_by( 'slug', sanitize_title( $t ), $taxonomy ) ?: get_term_by( 'name', $t, $taxonomy );
		if ( $found ) {
			$ids[] = $found->term_id;
		} else {
			$new = wp_insert_term( $t, $taxonomy );
			if ( ! is_wp_error( $new ) ) {
				$ids[] = $new['term_id'];
			}
		}
	}
	if ( $append ) {
		$ids = array_merge( wp_list_pluck( (array) wp_get_post_terms( $p->ID, $taxonomy ), 'term_id' ), $ids );
	}
	$ids = array_values( array_unique( array_map( 'intval', $ids ) ) );
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_rest_base( $p->post_type ) . '/' . (int) $p->ID, array( __wprs_tax_base( $taxonomy ) => $ids ) );
	return $st >= 300 ? __wprs_rest_error( $st, $d ) : $ids;
}
function wp_set_post_terms( $post_id = 0, $terms = '', $taxonomy = 'post_tag', $append = false ) {
	$terms = is_string( $terms ) ? array_filter( array_map( 'trim', explode( ',', $terms ) ) ) : $terms;
	return wp_set_object_terms( $post_id, $terms, $taxonomy, $append );
}
function wp_set_post_categories( $post_id = 0, $post_categories = array(), $append = false ) {
	return wp_set_object_terms( $post_id, array_map( 'intval', (array) $post_categories ), 'category', $append );
}

// ------------------------------------------------------------------ users and comments

/** A user, the shape WordPress code expects (no password hash, no email unless allowed). */
function __wprs_user( $u ) {
	$user = new WP_User( (int) ( $u['id'] ?? 0 ) );
	$user->display_name  = (string) ( $u['name'] ?? '' );
	$user->user_nicename = (string) ( $u['slug'] ?? '' );
	$user->user_login    = (string) ( $u['username'] ?? ( $u['slug'] ?? '' ) );
	$user->user_email    = (string) ( $u['email'] ?? '' );
	$user->user_url      = (string) ( $u['url'] ?? '' );
	$user->description   = (string) ( $u['description'] ?? '' );
	$user->roles         = (array) ( $u['roles'] ?? array() );
	return $user;
}
/** get_users( array( 'role', 'include', 'search', 'number', 'orderby', 'order', 'fields' ) ) (needs the users permission). */
function get_users( $args = array() ) {
	$args = wp_parse_args( $args, array( 'number' => 100 ) );
	$q    = array( 'per_page' => min( 100, max( 1, (int) $args['number'] ) ), 'context' => 'edit' );
	if ( ! empty( $args['role'] ) ) {
		$q['roles'] = implode( ',', (array) $args['role'] );
	}
	if ( ! empty( $args['role__in'] ) ) {
		$q['roles'] = implode( ',', (array) $args['role__in'] );
	}
	if ( ! empty( $args['include'] ) ) {
		$q['include'] = implode( ',', wp_parse_id_list( $args['include'] ) );
	}
	if ( ! empty( $args['search'] ) ) {
		$q['search'] = trim( (string) $args['search'], '*' );
	}
	foreach ( array( 'orderby', 'order' ) as $k ) {
		if ( ! empty( $args[ $k ] ) ) {
			$q[ $k ] = strtolower( (string) $args[ $k ] );
		}
	}
	list( $st, $list ) = __wprs_rest( 'GET', '/wp/v2/users?' . http_build_query( $q ) );
	if ( $st >= 300 ) {
		return array();
	}
	$users = array_map( '__wprs_user', (array) $list );
	if ( 'ID' === ( $args['fields'] ?? '' ) || 'ids' === ( $args['fields'] ?? '' ) ) {
		return wp_list_pluck( $users, 'ID' );
	}
	return $users;
}
function __wprs_pluggable_get_userdata( $user_id ) {
	list( $st, $u ) = __wprs_rest( 'GET', '/wp/v2/users/' . (int) $user_id . '?context=edit' );
	if ( 200 !== $st ) {
		list( $st, $u ) = __wprs_rest( 'GET', '/wp/v2/users/' . (int) $user_id );
	}
	return ( 200 === $st && ! empty( $u['id'] ) ) ? __wprs_user( $u ) : false;
}
function __wprs_pluggable_get_user_by( $field, $value ) {
	if ( 'id' === $field || 'ID' === $field ) {
		return __wprs_pluggable_get_userdata( (int) $value );
	}
	$search = array( 'search' => (string) $value, 'number' => 20 );
	foreach ( get_users( $search ) as $u ) {
		if ( ( 'email' === $field && 0 === strcasecmp( $u->user_email, (string) $value ) ) || ( 'login' === $field && $u->user_login === $value ) || ( 'slug' === $field && $u->user_nicename === $value ) ) {
			return $u;
		}
	}
	return false;
}
/** get_comments( array( 'post_id', 'status' => 'approve', 'number', 'parent', 'order', 'type' ) ): every type unless 'type' is given, as in WordPress. */
function get_comments( $args = '' ) {
	$args = wp_parse_args( $args, array( 'number' => 50 ) );
	$q    = array( 'per_page' => min( 100, max( 1, (int) $args['number'] ) ) );
	$type = $args['type'] ?? '';
	$q['type'] = ( '' === $type || 'all' === $type ) ? 'any' : ( 'comments' === $type ? 'comment' : implode( ',', (array) $type ) );
	if ( ! empty( $args['post_id'] ) ) {
		$q['post'] = (int) $args['post_id'];
	}
	if ( isset( $args['parent'] ) ) {
		$q['parent'] = (int) $args['parent'];
	}
	if ( ! empty( $args['status'] ) && 'approve' !== $args['status'] ) {
		$q['status'] = 'hold' === $args['status'] ? 'hold' : $args['status'];
	}
	if ( ! empty( $args['order'] ) ) {
		$q['order'] = strtolower( (string) $args['order'] );
	}
	list( $st, $list ) = __wprs_rest( 'GET', '/wp/v2/comments?' . http_build_query( $q ) );
	if ( $st >= 300 ) {
		return array();
	}
	$out = array();
	foreach ( (array) $list as $c ) {
		$out[] = (object) array( 'comment_ID' => (string) $c['id'], 'comment_post_ID' => (string) ( $c['post'] ?? 0 ), 'comment_author' => (string) ( $c['author_name'] ?? '' ), 'comment_content' => wp_strip_all_tags( (string) ( $c['content']['rendered'] ?? '' ) ), 'comment_date' => str_replace( 'T', ' ', (string) ( $c['date'] ?? '' ) ), 'comment_parent' => (string) ( $c['parent'] ?? 0 ), 'user_id' => (string) ( $c['author'] ?? 0 ), 'comment_approved' => 'approved' === ( $c['status'] ?? '' ) ? '1' : '0', 'comment_type' => (string) ( $c['type'] ?? 'comment' ) );
	}
	if ( ! empty( $args['count'] ) ) {
		return count( $out );
	}
	return $out;
}
function get_comment( $comment = null ) {
	list( $st, $c ) = __wprs_rest( 'GET', '/wp/v2/comments/' . (int) ( is_object( $comment ) ? $comment->comment_ID : $comment ) );
	if ( 200 !== $st ) {
		return null;
	}
	return (object) array( 'comment_ID' => (string) $c['id'], 'comment_post_ID' => (string) $c['post'], 'comment_author' => (string) ( $c['author_name'] ?? '' ), 'comment_content' => wp_strip_all_tags( (string) ( $c['content']['rendered'] ?? '' ) ), 'comment_date' => str_replace( 'T', ' ', (string) $c['date'] ), 'comment_parent' => (string) $c['parent'], 'comment_type' => (string) ( $c['type'] ?? 'comment' ) );
}
function wp_insert_comment( $commentdata ) {
	$body = array( 'post' => (int) ( $commentdata['comment_post_ID'] ?? 0 ), 'content' => (string) ( $commentdata['comment_content'] ?? '' ), 'author_name' => (string) ( $commentdata['comment_author'] ?? '' ), 'author_email' => (string) ( $commentdata['comment_author_email'] ?? '' ), 'parent' => (int) ( $commentdata['comment_parent'] ?? 0 ) );
	if ( isset( $commentdata['comment_approved'] ) ) {
		$body['status'] = $commentdata['comment_approved'] ? 'approved' : 'hold';
	}
	if ( ! empty( $commentdata['comment_type'] ) ) {
		$body['type'] = (string) $commentdata['comment_type'];
	}
	if ( ! empty( $commentdata['comment_meta'] ) && is_array( $commentdata['comment_meta'] ) ) {
		$body['meta'] = $commentdata['comment_meta']; // registered keys: saved before the comment hooks fire
	}
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/comments', $body );
	if ( $st >= 300 || empty( $d['id'] ) ) {
		return false;
	}
	// Unregistered comment_meta keys: written after (WordPress takes any key).
	foreach ( (array) ( $commentdata['comment_meta'] ?? array() ) as $k => $v ) {
		update_comment_meta( (int) $d['id'], $k, $v );
	}
	return (int) $d['id'];
}

// ------------------------------------------------------------------ media

function wp_get_attachment_url( $attachment_id = 0 ) {
	list( $st, $m ) = __wprs_rest( 'GET', '/wp/v2/media/' . (int) $attachment_id . '?_fields=source_url' );
	return ( 200 === $st && ! empty( $m['source_url'] ) ) ? $m['source_url'] : false;
}
/** [url, width, height, is_intermediate] for a size (thumbnail, medium, large, full). */
function wp_get_attachment_image_src( $attachment_id, $size = 'thumbnail', $icon = false ) {
	list( $st, $m ) = __wprs_rest( 'GET', '/wp/v2/media/' . (int) $attachment_id . '?_fields=source_url,media_details' );
	if ( 200 !== $st || empty( $m['source_url'] ) ) {
		return false;
	}
	$s = is_string( $size ) ? ( $m['media_details']['sizes'][ $size ] ?? null ) : null;
	if ( $s ) {
		return array( $s['source_url'], (int) $s['width'], (int) $s['height'], true );
	}
	return array( $m['source_url'], (int) ( $m['media_details']['width'] ?? 0 ), (int) ( $m['media_details']['height'] ?? 0 ), false );
}
function wp_get_attachment_image( $attachment_id, $size = 'thumbnail', $icon = false, $attr = '' ) {
	$src = wp_get_attachment_image_src( $attachment_id, $size );
	if ( ! $src ) {
		return '';
	}
	$attr = wp_parse_args( $attr, array( 'alt' => '', 'loading' => 'lazy', 'decoding' => 'async', 'class' => 'attachment-' . ( is_string( $size ) ? $size : 'custom' ) ) );
	$html = '<img src="' . esc_url( $src[0] ) . '" width="' . (int) $src[1] . '" height="' . (int) $src[2] . '"';
	foreach ( $attr as $k => $v ) {
		$html .= ' ' . esc_attr( $k ) . '="' . esc_attr( $v ) . '"';
	}
	return $html . ' />';
}
function get_the_post_thumbnail_url( $post = null, $size = 'post-thumbnail' ) {
	$id = get_post_thumbnail_id( $post );
	if ( ! $id ) {
		return false;
	}
	$src = wp_get_attachment_image_src( $id, 'post-thumbnail' === $size ? 'large' : $size );
	return $src ? $src[0] : false;
}
function get_the_post_thumbnail( $post = null, $size = 'post-thumbnail', $attr = '' ) {
	$id = get_post_thumbnail_id( $post );
	return $id ? wp_get_attachment_image( $id, 'post-thumbnail' === $size ? 'large' : $size, false, $attr ) : '';
}
function the_post_thumbnail( $size = 'post-thumbnail', $attr = '' ) {
	echo get_the_post_thumbnail( null, $size, $attr );
}
function wp_upload_dir( $time = null, $create_dir = true, $refresh_cache = false ) {
	$base = rtrim( (string) __wprs_ctx( 'site.home', '' ), '/' ) . '/rp-content/uploads';
	return array( 'path' => '', 'url' => $base, 'subdir' => '', 'basedir' => '', 'baseurl' => $base, 'error' => 'Plugins upload files with media_sideload (rp_api POST /wp/v2/media); the folder itself is the core\'s.' );
}

function wp_reset_postdata() {
	$GLOBALS['post'] = null;
}
function wp_reset_query() {
	wp_reset_postdata();
}
function setup_postdata( $post ) {
	$GLOBALS['post'] = get_post( $post );
	return true;
}
function get_the_title( $post = 0 ) {
	$p = get_post( $post ?: null );
	return $p ? $p->post_title : '';
}
function the_title( $before = '', $after = '', $display = true ) {
	$t = $before . get_the_title() . $after;
	if ( $display ) {
		echo $t;
	}
	return $t;
}
function the_permalink( $post = 0 ) {
	echo esc_url( get_permalink( $post ) );
}
function get_the_excerpt( $post = null ) {
	$p = get_post( $post );
	return $p ? $p->post_excerpt : '';
}
function the_excerpt() {
	echo wpautop( esc_html( get_the_excerpt() ) );
}
function get_the_content( $more_link_text = null, $strip_teaser = false, $post = null ) {
	$p = get_post( $post );
	return $p ? $p->post_content : '';
}
function the_content( $more_link_text = null, $strip_teaser = false ) {
	echo apply_filters( 'the_content', get_the_content() );
}
function get_the_date( $format = '', $post = null ) {
	$p = get_post( $post );
	return $p ? date( $format ? $format : get_option( 'date_format' ), strtotime( $p->post_date ) ) : '';
}
function the_date( $format = '', $before = '', $after = '', $display = true ) {
	$d = $before . get_the_date( $format ) . $after;
	if ( $display ) {
		echo $d;
	}
	return $d;
}
function get_post_thumbnail_id( $post = null ) {
	$p = get_post( $post );
	return $p ? (int) ( $p->featured_media ?? 0 ) : 0;
}
function has_post_thumbnail( $post = null ) {
	return get_post_thumbnail_id( $post ) > 0;
}

function maybe_unserialize( $data ) {
	if ( is_string( $data ) && preg_match( '/^(a|O|s|i|d|b):|^N;$/', trim( $data ) ) ) {
		// Plain data only: no objects (unserialize must never create them from stored text).
		$v = @unserialize( trim( $data ), array( 'allowed_classes' => false ) );
		if ( false !== $v || 'b:0;' === trim( $data ) ) {
			return $v;
		}
	}
	return $data;
}
function maybe_serialize( $data ) {
	return ( is_array( $data ) || is_object( $data ) ) ? serialize( $data ) : $data;
}

function __wprs_post_object( $p ) {
	return (object) array(
		'ID'           => $p['id'] ?? 0,
		'post_title'   => $p['title']['rendered'] ?? '',
		'post_content' => $p['content']['raw'] ?? ( $p['content']['rendered'] ?? '' ),
		'post_excerpt' => $p['excerpt']['rendered'] ?? '',
		'post_name'    => $p['slug'] ?? '',
		'post_type'    => $p['type'] ?? 'post',
		'post_status'  => $p['status'] ?? 'publish',
		'post_date'    => str_replace( 'T', ' ', $p['date'] ?? '' ),
		'guid'         => $p['link'] ?? '',
	);
}

function get_permalink( $post = 0 ) {
	$p = is_object( $post ) ? $post : get_post( $post );
	return $p ? $p->guid : '';
}

/* ------------------------------------------------------------------ context helpers */

function get_current_user_id() {
	return (int) __wprs_ctx( 'user.id', 0 );
}
/* The signed-in visitor (ID 0 when nobody is): ID, roles, and has_cap() like WP_User. */
/** A user, the shape WordPress code expects (never a password hash). */
#[AllowDynamicProperties]
class WP_User {
	public $ID = 0;
	public $roles = array();
	public $user_login = '';
	public $user_email = '';
	public $user_nicename = '';
	public $user_url = '';
	public $display_name = '';
	public $description = '';
	public $caps = array();
	public function __construct( $id = 0, $name = '', $site_id = '' ) {
		if ( is_object( $id ) ) {
			foreach ( get_object_vars( $id ) as $k => $v ) {
				$this->$k = $v;
			}
			return;
		}
		$this->ID = (int) $id;
	}
	public function exists() {
		return $this->ID > 0;
	}
	public function has_cap( $cap, ...$args ) {
		return $this->ID > 0 && user_can( $this->ID, $cap, ...$args );
	}
	public function get( $key ) {
		return $this->$key ?? '';
	}
	public function has_prop( $key ) {
		return isset( $this->$key );
	}
	public function __get( $key ) {
		return 'data' === $key ? $this : null;
	}
}
/** A WP_User with ID, roles and allcaps set; its other fields load on first read. */
class __WPRS_Lazy_User extends WP_User {
	private $__loaded = false;
	public $allcaps = array();
	public function __construct( $id, $roles, $allcaps ) {
		$this->ID      = (int) $id;
		$this->roles   = $roles;
		$this->allcaps = $allcaps;
		$this->caps    = array_fill_keys( $roles, true );
		unset( $this->user_login, $this->user_email, $this->user_nicename, $this->user_url, $this->display_name, $this->description );
	}
	public function __get( $key ) {
		if ( 'data' === $key ) {
			return $this;
		}
		if ( ! $this->__loaded && in_array( $key, array( 'user_login', 'user_email', 'user_nicename', 'user_url', 'display_name', 'description' ), true ) ) {
			$this->__loaded = true;
			foreach ( array( 'user_login', 'user_email', 'user_nicename', 'user_url', 'display_name', 'description' ) as $k ) {
				$this->$k = '';
			}
			$u = $this->ID > 0 ? get_userdata( $this->ID ) : false;
			if ( $u ) {
				foreach ( get_object_vars( $u ) as $k => $v ) {
					if ( ! in_array( $k, array( 'ID', 'roles', 'allcaps', 'caps' ), true ) ) {
						$this->$k = $v;
					}
				}
			}
			return $this->$key;
		}
		return null;
	}
	public function __isset( $key ) {
		return null !== $this->__get( $key );
	}
}
function __wprs_pluggable_wp_get_current_user() {
	$u        = new WP_User( get_current_user_id() );
	$u->roles = array_values( (array) __wprs_ctx( 'user.roles', array() ) );
	return $u;
}
/* The current user's roles, e.g. array( 'editor' ); empty for visitors. */
/* Roles (needs the "users" permission; site-wide capabilities also "site"). */
class WP_Role {
	public $name;
	public $capabilities;
	public function __construct( $role, $capabilities = array() ) {
		$this->name         = $role;
		$this->capabilities = (array) $capabilities;
	}
	public function add_cap( $cap, $grant = true ) {
		$r = __wprs_host( array( 'op' => 'add_cap', 'role' => $this->name, 'cap' => (string) $cap, 'grant' => (bool) $grant ) );
		if ( ! empty( $r['ok'] ) ) {
			$this->capabilities[ $cap ] = (bool) $grant;
		}
	}
	public function remove_cap( $cap ) {
		$r = __wprs_host( array( 'op' => 'remove_cap', 'role' => $this->name, 'cap' => (string) $cap ) );
		if ( ! empty( $r['ok'] ) ) {
			unset( $this->capabilities[ $cap ] );
		}
	}
	public function has_cap( $cap ) {
		return ! empty( $this->capabilities[ $cap ] );
	}
}
function add_role( $role, $display_name, $capabilities = array() ) {
	$r = __wprs_host( array( 'op' => 'add_role', 'role' => (string) $role, 'name' => (string) $display_name, 'capabilities' => (object) $capabilities ) );
	return ! empty( $r['ok'] ) ? new WP_Role( $role, $capabilities ) : null;
}
function remove_role( $role ) {
	__wprs_host( array( 'op' => 'remove_role', 'role' => (string) $role ) );
}
function get_role( $role ) {
	$r = __wprs_host( array( 'op' => 'get_role', 'role' => (string) $role ) );
	return empty( $r['value'] ) ? null : new WP_Role( $role, $r['value']['capabilities'] ?? array() );
}
function get_editable_roles() {
	$r = __wprs_host( array( 'op' => 'get_roles' ) );
	return (array) ( $r['value'] ?? array() );
}
function rp_set_user_role( $user_id, $role ) {
	$r = __wprs_host( array( 'op' => 'set_user_role', 'user_id' => (int) $user_id, 'role' => (string) $role ) );
	return ! empty( $r['ok'] );
}

function rp_current_user_roles() {
	return array_values( (array) __wprs_ctx( 'user.roles', array() ) );
}
function __wprs_pluggable_is_user_logged_in() {
	return get_current_user_id() > 0;
}
function current_user_can( $capability, ...$args ) {
	// While describing (no user), registrations behind a capability check are still seen; the
	// core checks capabilities again for every screen, and the plugin runs as the real user then.
	if ( ! empty( $GLOBALS['__wprs_describing'] ) ) {
		return true;
	}
	$uid = get_current_user_id();
	if ( $uid <= 0 ) {
		return false;
	}
	// The core's check (roles, custom capabilities, ownership of the post in $args[0]).
	$r = __wprs_host( array( 'op' => 'user_can', 'user_id' => $uid, 'cap' => (string) $capability, 'object_id' => (int) ( $args[0] ?? 0 ) ) );
	return ! empty( $r['value'] );
}
function user_can( $user, $capability, ...$args ) {
	$uid = is_object( $user ) ? (int) $user->ID : (int) $user;
	$r   = __wprs_host( array( 'op' => 'user_can', 'user_id' => $uid, 'cap' => (string) $capability, 'object_id' => (int) ( $args[0] ?? 0 ) ) );
	return ! empty( $r['value'] );
}
function is_admin() {
	return (bool) __wprs_ctx( 'is_admin', false );
}
function home_url( $path = '' ) {
	return rtrim( __wprs_ctx( 'site.home', '' ), '/' ) . '/' . ltrim( $path, '/' );
}
function site_url( $path = '' ) {
	return rtrim( __wprs_ctx( 'site.url', '' ), '/' ) . '/' . ltrim( $path, '/' );
}
function admin_url( $path = '' ) {
	// RustPress admin addresses have no .php: old WordPress screen names are converted.
	$map  = array( 'admin.php' => 'page', 'edit.php' => 'posts', 'post-new.php' => 'posts/new', 'post.php' => 'post', 'upload.php' => 'media', 'edit-comments.php' => 'comments', 'edit-tags.php' => 'terms', 'users.php' => 'users', 'profile.php' => 'profile', 'themes.php' => 'themes', 'plugins.php' => 'plugins', 'options-general.php' => 'settings', 'tools.php' => 'tools', 'index.php' => '' );
	$path = preg_replace_callback( '/^[\w-]+\.php/', function ( $m ) use ( $map ) { return $map[ $m[0] ] ?? $m[0]; }, ltrim( $path, '/' ) );
	return site_url( 'rp-admin/' . $path );
}
function rest_url( $path = '' ) {
	return rtrim( __wprs_ctx( 'api.base', '' ), '/' ) . '/' . ltrim( $path, '/' );
}
function get_bloginfo( $show = '' ) {
	switch ( $show ) {
		case 'description':
			return __wprs_ctx( 'site.description', '' );
		case 'url':
		case 'wpurl':
			return rtrim( __wprs_ctx( 'site.home', '' ), '/' );
		case 'version':
			return __wprs_ctx( 'version', '' );
		case 'language':
			return __wprs_ctx( 'site.language', 'en-US' );
		case 'charset':
			return 'UTF-8';
		default:
			return __wprs_ctx( 'site.name', '' );
	}
}
function bloginfo( $show = '' ) {
	echo esc_html( get_bloginfo( $show ) );
}
function plugin_dir_path( $file ) {
	return rtrim( dirname( $file ), '/' ) . '/';
}
function plugin_basename( $file ) {
	return basename( dirname( $file ) ) . '/' . basename( $file );
}
function plugins_url( $path = '', $plugin = '' ) {
	return site_url( 'rp-content/plugins/' . getenv( 'WP_RS_PLUGIN' ) . '/' . ltrim( $path, '/' ) );
}
function plugin_dir_url( $file ) {
	return plugins_url( '' ) ;
}
function current_time( $type = 'mysql', $gmt = 0 ) {
	return 'timestamp' === $type || 'U' === $type ? time() : gmdate( 'mysql' === $type ? 'Y-m-d H:i:s' : $type );
}
function date_i18n( $format, $timestamp = false ) {
	return gmdate( $format, $timestamp ?: time() );
}
function wp_date( $format, $timestamp = null ) {
	return gmdate( $format, $timestamp ?? time() );
}
/** Write to the site log (Tools › Logs) under this plugin's name. $level: 'error', 'warning' or 'info'. */
function rp_log( $message, $level = 'info' ) {
	__wprs_host( array( 'op' => 'log', 'message' => (string) $message, 'level' => (string) $level ) );
}
function error_log_rs( $message ) {
	rp_log( $message, 'error' );
}

/* ------------------------------------------------------------------ formatting */

function esc_html( $text ) {
	return htmlspecialchars( (string) $text, ENT_QUOTES, 'UTF-8' );
}
function esc_attr( $text ) {
	return esc_html( $text );
}
function esc_textarea( $text ) {
	return esc_html( $text );
}
function esc_url( $url ) {
	$url = trim( (string) $url );
	return preg_match( '#^(javascript|data|vbscript):#i', $url ) ? '' : esc_attr( $url );
}
function esc_url_raw( $url ) {
	return preg_match( '#^(javascript|data|vbscript):#i', trim( (string) $url ) ) ? '' : trim( (string) $url );
}
function esc_js( $text ) {
	return addslashes( (string) $text );
}
/**
 * Translations from language packs (languages/<domain>-<locale>.json; the plugin's slug is its
 * domain, 'default' means it too), loaded once per request and language.
 */
function __wprs_translate( $text, $domain = 'default' ) {
	$locale = get_locale();
	if ( 'en_US' === $locale ) {
		return $text;
	}
	$domain = ( 'default' === $domain || '' === $domain ) ? (string) __wprs_ctx( 'plugin', '' ) : $domain;
	// Kept per request (a pack updated on disk is read again by the next request), for every
	// domain the request uses.
	$req = (string) __wprs_ctx( 'request.id', '' );
	if ( ( $GLOBALS['__wprs']['i18n_req'] ?? null ) !== $req ) {
		$GLOBALS['__wprs']['i18n']     = array();
		$GLOBALS['__wprs']['i18n_req'] = $req;
	}
	$key = $locale . '|' . $domain;
	if ( ! isset( $GLOBALS['__wprs']['i18n'][ $key ] ) ) {
		$r = __wprs_host( array( 'op' => 'translations', 'domain' => $domain ) );
		$GLOBALS['__wprs']['i18n'][ $key ] = is_array( $r['messages'] ?? null ) ? $r['messages'] : array();
	}
	$m = $GLOBALS['__wprs']['i18n'][ $key ];
	return isset( $m[ $text ] ) ? $m[ $text ] : $text;
}
function __( $text, $domain = 'default' ) {
	$t = __wprs_translate( $text, $domain );
	return has_filter( 'gettext' ) ? apply_filters( 'gettext', $t, $text, $domain ) : $t;
}
function _x( $text, $context, $domain = 'default' ) {
	$t = __wprs_translate( $text, $domain );
	return has_filter( 'gettext_with_context' ) ? apply_filters( 'gettext_with_context', $t, $text, $context, $domain ) : $t;
}
function _e( $text, $domain = 'default' ) {
	echo __( $text, $domain );
}
function esc_html__( $text, $domain = 'default' ) {
	return esc_html( __( $text, $domain ) );
}
function esc_html_e( $text, $domain = 'default' ) {
	echo esc_html( __( $text, $domain ) );
}
function esc_attr__( $text, $domain = 'default' ) {
	return esc_attr( __( $text, $domain ) );
}
function _n( $single, $plural, $number, $domain = 'default' ) {
	$t = __wprs_translate( 1 === (int) $number ? $single : $plural, $domain );
	return has_filter( 'ngettext' ) ? apply_filters( 'ngettext', $t, $single, $plural, $number, $domain ) : $t;
}
function number_format_i18n( $number, $decimals = 0 ) {
	return number_format( (float) $number, $decimals );
}
function absint( $n ) {
	return abs( (int) $n );
}
function sanitize_text_field( $str ) {
	return trim( preg_replace( '/[\r\n\t ]+/', ' ', strip_tags( (string) $str ) ) );
}
function sanitize_key( $key ) {
	return preg_replace( '/[^a-z0-9_\-]/', '', strtolower( (string) $key ) );
}
function sanitize_title( $title ) {
	$t = strtolower( trim( preg_replace( '/[^A-Za-z0-9]+/', '-', strip_tags( (string) $title ) ), '-' ) );
	return $t;
}
function sanitize_email( $email ) {
	return filter_var( $email, FILTER_SANITIZE_EMAIL );
}
function is_email( $email ) {
	return false !== filter_var( $email, FILTER_VALIDATE_EMAIL );
}
function wp_strip_all_tags( $text, $remove_breaks = false ) {
	$text = trim( strip_tags( preg_replace( '@<(script|style)[^>]*?>.*?</\\1>@si', '', (string) $text ) ) );
	return $remove_breaks ? preg_replace( '/[\r\n\t ]+/', ' ', $text ) : $text;
}
/** The core's sanitizer, the one post content goes through (no scripts, handlers or bad links). */
function wp_kses_post( $html ) {
	$html = (string) $html;
	if ( '' === $html || ! preg_match( '/[<&]/', $html ) ) {
		return $html;
	}
	$r = __wprs_host( array( 'op' => 'kses', 'html' => $html ) );
	return isset( $r['value'] ) ? (string) $r['value'] : esc_html( $html );
}
function wp_trim_words( $text, $num_words = 55, $more = null ) {
	$more  = null === $more ? '&hellip;' : $more;
	$words = preg_split( '/\s+/', wp_strip_all_tags( $text ), -1, PREG_SPLIT_NO_EMPTY );
	return count( $words ) > $num_words ? implode( ' ', array_slice( $words, 0, $num_words ) ) . $more : implode( ' ', $words );
}
function wpautop( $text ) {
	$paras = preg_split( '/\n\s*\n/', trim( (string) $text ) );
	return implode( "\n", array_map( function ( $p ) {
		return '<p>' . nl2br( trim( $p ) ) . '</p>';
	}, array_filter( $paras, 'strlen' ) ) );
}
function wp_json_encode( $data, $options = 0, $depth = 512 ) {
	return json_encode( $data, $options, $depth );
}
function selected( $a, $b = true, $echo = true ) {
	$r = ( (string) $a === (string) $b ) ? " selected='selected'" : '';
	if ( $echo ) {
		echo $r;
	}
	return $r;
}
function checked( $a, $b = true, $echo = true ) {
	$r = ( (string) $a === (string) $b ) ? " checked='checked'" : '';
	if ( $echo ) {
		echo $r;
	}
	return $r;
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

function wp_remote_request( $url, $args = array() ) {
	$r = __wprs_host( array(
		'op'      => 'http',
		'url'     => (string) $url,
		'method'  => strtoupper( (string) ( $args['method'] ?? 'GET' ) ),
		'headers' => (object) ( $args['headers'] ?? array() ),
		'body'    => isset( $args['body'] ) ? ( is_array( $args['body'] ) ? http_build_query( $args['body'] ) : (string) $args['body'] ) : null,
		'timeout' => (int) ( $args['timeout'] ?? 15 ),
	) );
	if ( ! is_array( $r ) || isset( $r['error'] ) ) {
		return new WP_Error( 'http_request_failed', is_array( $r ) ? $r['error'] : 'The request failed.' );
	}
	return array(
		'headers'  => $r['headers'] ?? array(),
		'body'     => $r['body'] ?? '',
		'response' => array( 'code' => (int) ( $r['status'] ?? 0 ), 'message' => '' ),
	);
}
function wp_remote_get( $url, $args = array() ) {
	return wp_remote_request( $url, array_merge( $args, array( 'method' => 'GET' ) ) );
}
function wp_remote_post( $url, $args = array() ) {
	return wp_remote_request( $url, array_merge( $args, array( 'method' => 'POST' ) ) );
}
function wp_remote_head( $url, $args = array() ) {
	return wp_remote_request( $url, array_merge( $args, array( 'method' => 'HEAD' ) ) );
}
function wp_safe_remote_get( $url, $args = array() ) {
	return wp_remote_get( $url, $args );
}
function wp_safe_remote_post( $url, $args = array() ) {
	return wp_remote_post( $url, $args );
}
function wp_safe_remote_request( $url, $args = array() ) {
	return wp_remote_request( $url, $args );
}
function wp_remote_retrieve_body( $response ) {
	return is_array( $response ) ? ( $response['body'] ?? '' ) : '';
}
function wp_remote_retrieve_response_code( $response ) {
	return is_array( $response ) ? (int) ( $response['response']['code'] ?? 0 ) : '';
}
function wp_remote_retrieve_headers( $response ) {
	return is_array( $response ) ? ( $response['headers'] ?? array() ) : array();
}
function wp_remote_retrieve_header( $response, $header ) {
	return is_array( $response ) ? ( $response['headers'][ strtolower( $header ) ] ?? '' ) : '';
}
/* The RustPress way: rp_http( 'POST', 'https://api.stripe.com/v1/…', array( 'headers' => …, 'body' => … ) ) → array( status, headers, body, json ). */
function rp_http( $method, $url, $args = array() ) {
	return __wprs_host( array( 'op' => 'http', 'method' => strtoupper( $method ), 'url' => (string) $url, 'headers' => (object) ( $args['headers'] ?? array() ), 'body' => $args['body'] ?? null, 'timeout' => (int) ( $args['timeout'] ?? 15 ) ) );
}

function is_wp_error( $thing ) {
	return $thing instanceof WP_Error;
}
/** The reply for a call that ended early (exit, wp_send_json): what it printed. */
function __wprs_output_reply( $out ) {
	$kind = $GLOBALS['__wprs_request']['kind'] ?? '';
	if ( 'page' === $kind || 'rest' === $kind ) {
		$json  = json_decode( $out, true );
		$reply = 'rest' === $kind
			? array( 'result' => array( 'status' => 200, 'data' => null === $json ? $out : $json ) )
			: array( 'result' => array( 'status' => 200, 'body' => $out, 'headers' => null === $json ? array() : array( 'Content-Type' => 'application/json; charset=UTF-8' ) ) );
	} else {
		$reply = array( 'result' => null, 'output' => $out );
	}
	if ( ! empty( $GLOBALS['__wprs_assets'] ) ) {
		$reply['assets'] = $GLOBALS['__wprs_assets'];
	}
	return $reply;
}

/** Ends a wp_send_json() / AJAX answer (the SDK catches it; nothing after it runs). */
class __WPRS_Exit extends Exception {}

function wp_die( $message = '', $title = '', $args = array() ) {
	if ( wp_doing_ajax() ) {
		echo is_scalar( $message ) ? (string) $message : '-1';
		throw new __WPRS_Exit();
	}
	throw new RuntimeException( is_string( $message ) ? $message : 'wp_die' );
}
function wp_doing_ajax() {
	return false !== strpos( (string) __wprs_ctx( 'request.path', '' ), 'admin-ajax' ) || ! empty( $GLOBALS['__wprs_doing_ajax'] );
}

// ------------------------------------------------------------------ nonces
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

// ------------------------------------------------------------------ Settings API
// register_setting(), add_settings_section(), add_settings_field(), settings_fields(),
// do_settings_sections(), add_settings_error(), settings_errors(), like WordPress. Forms that
// post to options.php are sent back to the plugin's own screen, where the group's registered
// settings are saved (through their sanitize_callback) before the screen is drawn again.

$GLOBALS['__wprs_settings'] = array( 'registered' => array(), 'sections' => array(), 'fields' => array(), 'errors' => array() );

function register_setting( $option_group, $option_name, $args = array() ) {
	if ( is_callable( $args ) ) {
		$args = array( 'sanitize_callback' => $args );
	}
	$args = wp_parse_args( $args, array( 'type' => 'string', 'default' => false, 'sanitize_callback' => null ) );
	$GLOBALS['__wprs_settings']['registered'][ $option_group ][ $option_name ] = $args;
	if ( false !== $args['default'] ) {
		add_filter( 'default_option_' . $option_name, function () use ( $args ) { return $args['default']; } );
	}
}
function unregister_setting( $option_group, $option_name ) {
	unset( $GLOBALS['__wprs_settings']['registered'][ $option_group ][ $option_name ] );
}
function get_registered_settings() {
	$out = array();
	foreach ( $GLOBALS['__wprs_settings']['registered'] as $group => $list ) {
		foreach ( $list as $name => $args ) {
			$out[ $name ] = $args + array( 'group' => $group );
		}
	}
	return $out;
}
function add_settings_section( $id, $title, $callback, $page, $args = array() ) {
	$GLOBALS['__wprs_settings']['sections'][ $page ][ $id ] = array( 'id' => $id, 'title' => $title, 'callback' => $callback, 'args' => $args );
}
function add_settings_field( $id, $title, $callback, $page, $section = 'default', $args = array() ) {
	$GLOBALS['__wprs_settings']['fields'][ $page ][ $section ][ $id ] = array( 'id' => $id, 'title' => $title, 'callback' => $callback, 'args' => $args );
}
/** The hidden fields a settings form needs (the core adds its nonce to the form). */
function settings_fields( $option_group ) {
	echo '<input type="hidden" name="option_page" value="' . esc_attr( $option_group ) . '" />';
	echo '<input type="hidden" name="action" value="update" />';
}
function do_settings_sections( $page ) {
	$sections = $GLOBALS['__wprs_settings']['sections'][ $page ] ?? array();
	foreach ( $sections as $section ) {
		if ( ! empty( $section['args']['before_section'] ) ) {
			echo $section['args']['before_section'];
		}
		if ( $section['title'] ) {
			echo '<h2>' . esc_html( $section['title'] ) . '</h2>';
		}
		if ( $section['callback'] ) {
			call_user_func( $section['callback'], $section );
		}
		if ( ! empty( $GLOBALS['__wprs_settings']['fields'][ $page ][ $section['id'] ] ) ) {
			echo '<table class="form-table" role="presentation">';
			do_settings_fields( $page, $section['id'] );
			echo '</table>';
		}
		if ( ! empty( $section['args']['after_section'] ) ) {
			echo $section['args']['after_section'];
		}
	}
}
function do_settings_fields( $page, $section ) {
	foreach ( $GLOBALS['__wprs_settings']['fields'][ $page ][ $section ] ?? array() as $field ) {
		$class = empty( $field['args']['class'] ) ? '' : ' class="' . esc_attr( $field['args']['class'] ) . '"';
		echo '<tr' . $class . '>';
		if ( ! empty( $field['args']['label_for'] ) ) {
			echo '<th scope="row"><label for="' . esc_attr( $field['args']['label_for'] ) . '">' . esc_html( $field['title'] ) . '</label></th>';
		} else {
			echo '<th scope="row">' . esc_html( $field['title'] ) . '</th>';
		}
		echo '<td>';
		call_user_func( $field['callback'], $field['args'] );
		echo '</td></tr>';
	}
}
function add_settings_error( $setting, $code, $message, $type = 'error' ) {
	$GLOBALS['__wprs_settings']['errors'][] = array( 'setting' => $setting, 'code' => $code, 'message' => $message, 'type' => $type );
}
function get_settings_errors( $setting = '', $sanitize = false ) {
	return array_values( array_filter( $GLOBALS['__wprs_settings']['errors'], function ( $e ) use ( $setting ) { return '' === $setting || $e['setting'] === $setting; } ) );
}
function settings_errors( $setting = '', $sanitize = false, $hide_on_update = false ) {
	foreach ( get_settings_errors( $setting ) as $e ) {
		$type = in_array( $e['type'], array( 'error', 'success', 'warning', 'info', 'updated' ), true ) ? ( 'updated' === $e['type'] ? 'success' : $e['type'] ) : 'error';
		echo '<div id="setting-error-' . esc_attr( $e['code'] ) . '" class="notice notice-' . esc_attr( $type ) . ' settings-error is-dismissible"><p><strong>' . wp_kses_post( $e['message'] ) . '</strong></p></div>';
	}
}
/** Save a posted settings group: only its registered options, each through its sanitize_callback. */
function __wprs_save_settings( $group ) {
	$registered = $GLOBALS['__wprs_settings']['registered'][ $group ] ?? null;
	if ( ! $registered ) {
		add_settings_error( 'general', 'unknown_group', 'These settings are not registered.', 'error' );
		return;
	}
	if ( ! current_user_can( apply_filters( 'option_page_capability_' . $group, 'manage_options' ) ) ) {
		add_settings_error( 'general', 'forbidden', 'Sorry, you are not allowed to manage these options.', 'error' );
		return;
	}
	foreach ( $registered as $name => $args ) {
		$value = $_POST[ $name ] ?? null;
		if ( ! empty( $args['sanitize_callback'] ) && is_callable( $args['sanitize_callback'] ) ) {
			$value = call_user_func( $args['sanitize_callback'], $value );
		}
		$value = apply_filters( 'sanitize_option_' . $name, $value, $name, null );
		update_option( $name, $value );
	}
	if ( ! get_settings_errors() ) {
		add_settings_error( 'general', 'settings_updated', 'Settings saved.', 'success' );
	}
}

// ------------------------------------------------------------------ $wpdb
// WordPress's database object for ported plugins. Every statement goes to the core, which parses
// it, allows the plugin's own tables (made with dbDelta / CREATE TABLE) and reading the content
// tables (with content:read), binds every value and runs it on SQLite, MySQL or PostgreSQL. New
// code should use rp_db_* and WP_Query instead.

if ( ! defined( 'OBJECT' ) ) {
	define( 'OBJECT', 'OBJECT' );
	define( 'OBJECT_K', 'OBJECT_K' );
	define( 'ARRAY_A', 'ARRAY_A' );
	define( 'ARRAY_N', 'ARRAY_N' );
}

#[AllowDynamicProperties]
class wpdb {
	public $prefix = 'rp_';
	public $base_prefix = 'rp_';
	public $insert_id = 0;
	public $num_rows = 0;
	public $rows_affected = 0;
	public $last_error = '';
	public $last_query = '';
	public $last_result = array();
	public $show_errors = false;
	public $suppress_errors = false;
	public $charset = 'utf8mb4';
	public $collate = 'utf8mb4_unicode_ci';
	public $blogid = 1;
	public $siteid = 1;
	public function __construct() {
		$this->prefix      = (string) __wprs_ctx( 'site.db_prefix', 'rp_' );
		$this->base_prefix = $this->prefix;
		foreach ( array( 'posts', 'postmeta', 'terms', 'term_taxonomy', 'term_relationships', 'termmeta', 'comments', 'commentmeta', 'users', 'usermeta', 'options', 'links' ) as $t ) {
			$this->$t = $this->prefix . $t;
		}
	}
	public function get_blog_prefix( $blog_id = null ) {
		return $this->prefix;
	}
	public function get_charset_collate() {
		return '';
	}
	public function esc_like( $text ) {
		return addcslashes( (string) $text, '_%\\' );
	}
	public function _real_escape( $s ) {
		return addslashes( (string) $s );
	}
	public function _escape( $data ) {
		return is_array( $data ) ? array_map( array( $this, '_escape' ), $data ) : $this->_real_escape( $data );
	}
	public function escape( $data ) {
		return $this->_escape( $data );
	}
	/** prepare( 'SELECT * FROM t WHERE a = %s AND b = %d', $a, $b ): %s %d %f %i, %% for a literal %. */
	public function prepare( $query, ...$args ) {
		if ( 1 === count( $args ) && is_array( $args[0] ) ) {
			$args = $args[0];
		}
		$i = 0;
		$self = $this;
		$out = preg_replace_callback( '/%(%|(?:\d+\$)?[sdfFi])/', function ( $m ) use ( &$i, $args, $self ) {
			if ( '%' === $m[1] ) {
				return '%';
			}
			$spec = substr( $m[1], -1 );
			if ( strpos( $m[1], '$' ) !== false ) {
				$v = $args[ (int) $m[1] - 1 ] ?? null;
			} else {
				$v = $args[ $i++ ] ?? null;
			}
			switch ( $spec ) {
				case 'd':
					return (string) (int) $v;
				case 'f':
				case 'F':
					return (string) (float) $v;
				case 'i':
					return '`' . str_replace( '`', '``', (string) $v ) . '`';
				default:
					return "'" . $self->_real_escape( (string) $v ) . "'";
			}
		}, (string) $query );
		return $out;
	}
	private function run( $sql ) {
		$this->last_query = (string) $sql;
		$this->last_error = '';
		$r = __wprs_host( array( 'op' => 'wpdb', 'sql' => (string) $sql ) );
		if ( ! is_array( $r ) || isset( $r['error'] ) ) {
			$this->last_error = (string) ( $r['error'] ?? 'The database request failed.' );
			if ( ! $this->suppress_errors ) {
				error_log_rs( 'wpdb: ' . $this->last_error . ' [' . substr( (string) $sql, 0, 300 ) . ']' );
			}
			return null;
		}
		$this->rows_affected = (int) ( $r['rows_affected'] ?? 0 );
		if ( ! empty( $r['insert_id'] ) ) {
			$this->insert_id = (int) $r['insert_id'];
		}
		$cols = (array) ( $r['columns'] ?? array() );
		$this->last_result = array();
		foreach ( (array) ( $r['rows'] ?? array() ) as $row ) {
			$o = new stdClass();
			foreach ( $cols as $n => $c ) {
				$o->$c = $row[ $n ];
			}
			$this->last_result[] = $o;
		}
		$this->num_rows = count( $this->last_result );
		return $r;
	}
	public function query( $query ) {
		$r = $this->run( $query );
		if ( null === $r ) {
			return false;
		}
		return preg_match( '/^\s*(select|show|describe)/i', (string) $query ) ? $this->num_rows : $this->rows_affected;
	}
	public function get_results( $query = null, $output = OBJECT ) {
		if ( $query && null === $this->run( $query ) ) {
			return null;
		}
		$out = array();
		foreach ( $this->last_result as $o ) {
			if ( ARRAY_A === $output ) {
				$out[] = get_object_vars( $o );
			} elseif ( ARRAY_N === $output ) {
				$out[] = array_values( get_object_vars( $o ) );
			} elseif ( OBJECT_K === $output ) {
				$v = get_object_vars( $o );
				$k = reset( $v );
				if ( ! isset( $out[ $k ] ) ) {
					$out[ $k ] = $o;
				}
			} else {
				$out[] = $o;
			}
		}
		return $out;
	}
	public function get_row( $query = null, $output = OBJECT, $y = 0 ) {
		$rows = $this->get_results( $query, ARRAY_A === $output ? ARRAY_A : ( ARRAY_N === $output ? ARRAY_N : OBJECT ) );
		return $rows[ $y ] ?? null;
	}
	public function get_var( $query = null, $x = 0, $y = 0 ) {
		$rows = $this->get_results( $query, ARRAY_N );
		return $rows[ $y ][ $x ] ?? null;
	}
	public function get_col( $query = null, $x = 0 ) {
		$rows = $this->get_results( $query, ARRAY_N );
		return array_map( function ( $r ) use ( $x ) { return $r[ $x ] ?? null; }, (array) $rows );
	}
	private function formatted( $data, $format ) {
		$vals = array();
		$i    = 0;
		foreach ( $data as $k => $v ) {
			$f = is_array( $format ) ? ( $format[ $i ] ?? '%s' ) : ( $format ? $format : '%s' );
			$i++;
			$vals[ $k ] = null === $v ? 'NULL' : $this->prepare( $f, $v );
		}
		return $vals;
	}
	private function where_sql( $where, $format ) {
		$parts = array();
		foreach ( $this->formatted( $where, $format ) as $k => $v ) {
			$parts[] = '`' . str_replace( '`', '', $k ) . '`' . ( 'NULL' === $v ? ' IS NULL' : ' = ' . $v );
		}
		return implode( ' AND ', $parts );
	}
	public function insert( $table, $data, $format = null ) {
		$vals = $this->formatted( (array) $data, $format );
		$cols = implode( ', ', array_map( function ( $c ) { return '`' . str_replace( '`', '', $c ) . '`'; }, array_keys( $vals ) ) );
		return $this->query( "INSERT INTO `$table` ($cols) VALUES (" . implode( ', ', $vals ) . ')' );
	}
	public function update( $table, $data, $where, $format = null, $where_format = null ) {
		$set = array();
		foreach ( $this->formatted( (array) $data, $format ) as $k => $v ) {
			$set[] = '`' . str_replace( '`', '', $k ) . '` = ' . $v;
		}
		return $this->query( "UPDATE `$table` SET " . implode( ', ', $set ) . ' WHERE ' . $this->where_sql( (array) $where, $where_format ) );
	}
	public function delete( $table, $where, $where_format = null ) {
		return $this->query( "DELETE FROM `$table` WHERE " . $this->where_sql( (array) $where, $where_format ) );
	}
	/** REPLACE: update the row with this id, or insert it. */
	public function replace( $table, $data, $format = null ) {
		$data = (array) $data;
		if ( ! empty( $data['id'] ) && $this->get_var( $this->prepare( "SELECT id FROM `$table` WHERE id = %d", $data['id'] ) ) ) {
			$id = $data['id'];
			unset( $data['id'] );
			$r = $this->update( $table, $data, array( 'id' => $id ) );
			$this->insert_id = (int) $id;
			return $r;
		}
		return $this->insert( $table, $data, $format );
	}
	public function tables( $scope = 'all', $prefix = true ) {
		return array( 'posts' => $this->posts, 'postmeta' => $this->postmeta, 'terms' => $this->terms, 'term_taxonomy' => $this->term_taxonomy, 'term_relationships' => $this->term_relationships, 'termmeta' => $this->termmeta, 'comments' => $this->comments, 'commentmeta' => $this->commentmeta );
	}
	public function show_errors( $show = true ) {
		$prev = $this->show_errors;
		$this->show_errors = $show;
		return $prev;
	}
	public function hide_errors() {
		return $this->show_errors( false );
	}
	public function suppress_errors( $suppress = true ) {
		$prev = $this->suppress_errors;
		$this->suppress_errors = (bool) $suppress;
		return $prev;
	}
	public function print_error( $str = '' ) {
		if ( $this->show_errors ) {
			echo '<div class="error"><p>' . esc_html( $str ? $str : $this->last_error ) . '</p></div>';
		}
	}
	public function flush() {
		$this->last_result = array();
		$this->last_error  = '';
	}
	public function db_version() {
		return '8.0';
	}
	public function has_cap( $db_cap ) {
		return false; // no database-specific features: the same SQL runs on every database
	}
}
$GLOBALS['wpdb'] = new wpdb();

/** dbDelta(): create the tables, or add the columns they don't have yet (plugin tables). */
function dbDelta( $queries = '', $execute = true ) {
	global $wpdb;
	$list = is_array( $queries ) ? $queries : array_filter( array_map( 'trim', explode( ';', (string) $queries ) ) );
	$done = array();
	foreach ( $list as $q ) {
		if ( '' === trim( $q ) ) {
			continue;
		}
		$ok = $wpdb->query( $q );
		$done[] = ( false === $ok ? 'Failed: ' . $wpdb->last_error : 'Done' ) . ' ' . substr( preg_replace( '/\s+/', ' ', $q ), 0, 80 );
	}
	return $done;
}
function maybe_create_table( $table_name, $create_ddl ) {
	global $wpdb;
	return false !== $wpdb->query( $create_ddl );
}

// ------------------------------------------------------------------ dashboard widgets and widgets

/** A box on the admin dashboard (in wp_dashboard_setup, like WordPress, or anywhere). */
function wp_add_dashboard_widget( $widget_id, $widget_name, $callback, $control_callback = null, $callback_args = null, $context = 'normal', $priority = 'core' ) {
	// $context: 'normal' (left column) or 'side'; $priority: 'high', 'core', 'default' or 'low'
	// (higher first). Each user can still hide or move it (Screen Options on the dashboard).
	$GLOBALS['__wprs']['dashboard_widgets'][ $widget_id ] = array( 'id' => $widget_id, 'title' => $widget_name, 'context' => (string) $context, 'priority' => (string) $priority, 'capability' => 'read', 'cb' => $callback, 'args' => $callback_args );
}

/**
 * WordPress's widget class. A registered widget becomes a block (widget/<id_base>) that sidebars
 * and pages can use; widget() draws it. RustPress extension: $fields (block attributes, e.g.
 * array( 'title' => array( 'type' => 'string', 'default' => 'Latest' ) )) gives it a settings form.
 */
class WP_Widget {
	public $id_base;
	public $name;
	public $widget_options  = array();
	public $control_options = array();
	public $fields          = array();
	public $number          = 1;
	public $id;
	public function __construct( $id_base = '', $name = '', $widget_options = array(), $control_options = array() ) {
		$this->id_base         = $id_base ? strtolower( preg_replace( '/[^a-z0-9_-]+/i', '-', (string) $id_base ) ) : strtolower( preg_replace( '/[^a-z0-9_-]+/i', '-', get_class( $this ) ) );
		$this->name            = (string) $name;
		$this->widget_options  = (array) $widget_options;
		$this->control_options = (array) $control_options;
		$this->id              = $this->id_base . '-' . $this->number;
	}
	public function widget( $args, $instance ) {}
	public function form( $instance ) {
		return 'noform';
	}
	public function update( $new_instance, $old_instance ) {
		return $new_instance;
	}
	public function get_field_id( $field_name ) {
		return 'widget-' . $this->id_base . '-' . $this->number . '-' . $field_name;
	}
	public function get_field_name( $field_name ) {
		return 'widget-' . $this->id_base . '[' . $this->number . '][' . $field_name . ']';
	}
}
function register_widget( $widget ) {
	$w = is_string( $widget ) ? new $widget() : $widget;
	if ( ! $w instanceof WP_Widget || '' === $w->id_base ) {
		return;
	}
	$attributes = $w->fields ? $w->fields : array( 'title' => array( 'type' => 'string', 'default' => '' ) );
	register_block_type( 'widget/' . $w->id_base, array(
		'title'           => $w->name,
		'description'     => (string) ( $w->widget_options['description'] ?? '' ),
		'category'        => 'widgets',
		'icon'            => 'list',
		'attributes'      => $attributes,
		'render_callback' => function ( $attrs ) use ( $w ) {
			$class = (string) ( $w->widget_options['classname'] ?? 'widget_' . $w->id_base );
			ob_start();
			$w->widget( array( 'before_widget' => '<section class="widget ' . esc_attr( $class ) . '">', 'after_widget' => '</section>', 'before_title' => '<h2 class="widget-title">', 'after_title' => '</h2>', 'widget_id' => $w->id, 'id' => 'sidebar-1', 'name' => 'Sidebar' ), (array) $attrs );
			return ob_get_clean();
		},
	) );
}
function unregister_widget( $widget ) {
	$w = is_string( $widget ) && class_exists( $widget ) ? new $widget() : $widget;
	if ( $w instanceof WP_Widget ) {
		unregister_block_type( 'widget/' . $w->id_base );
	}
}
function the_widget( $widget, $instance = array(), $args = array() ) {
	$w = is_string( $widget ) ? new $widget() : $widget;
	if ( $w instanceof WP_Widget ) {
		$w->widget( wp_parse_args( $args, array( 'before_widget' => '<div class="widget">', 'after_widget' => '</div>', 'before_title' => '<h2 class="widget-title">', 'after_title' => '</h2>' ) ), (array) $instance );
	}
}
function register_sidebar( $args = array() ) {
	// Sidebars belong to themes (style.css "Sidebars:"); a plugin's request is ignored.
	return is_array( $args ) ? ( $args['id'] ?? 'sidebar-1' ) : 'sidebar-1';
}
function is_active_widget( $callback = false, $widget_id = false, $id_base = false, $skip_inactive = true ) {
	return false;
}

// ------------------------------------------------------------------ rewrite rules and query vars

/** add_rewrite_rule( '^events/([0-9]{4})/?$', 'index.php?post_type=event&event_year=$matches[1]', 'top' ). */
function add_rewrite_rule( $regex, $query, $after = 'bottom' ) {
	if ( is_array( $query ) ) {
		$query = 'index.php?' . http_build_query( $query );
	}
	$GLOBALS['__wprs']['rewrite_rules'][] = array( 'regex' => (string) $regex, 'query' => (string) $query, 'after' => 'top' === $after ? 'top' : 'bottom' );
}
/**
 * rp_add_link_rewrite( '/rpshop_attribute/brand/', '/brand/' ): links the core builds that start with
 * the first path start with the second, the new addresses answer and the old ones redirect (301).
 * Declared once; no filter call per link (use it instead of post_type_link / term_link filters).
 */
function rp_add_link_rewrite( $from, $to ) {
	$GLOBALS['__wprs']['link_rewrites'][] = array( 'from' => (string) $from, 'to' => (string) $to );
}
/** add_rewrite_tag( '%event_year%', '([0-9]{4})' ): a query variable (and the tag for permalink structures). */
function add_rewrite_tag( $tag, $regex, $query = '' ) {
	$GLOBALS['__wprs']['query_vars'][] = trim( (string) $tag, '%' );
}
/** /<any address>/<name>/<value>/ endpoints (my-account/orders/…): a rule for the given address prefix. */
foreach ( array( 'EP_NONE' => 0, 'EP_PERMALINK' => 1, 'EP_ATTACHMENT' => 2, 'EP_DATE' => 4, 'EP_YEAR' => 8, 'EP_MONTH' => 16, 'EP_DAY' => 32, 'EP_ROOT' => 64, 'EP_COMMENTS' => 128, 'EP_SEARCH' => 256, 'EP_CATEGORIES' => 512, 'EP_TAGS' => 1024, 'EP_AUTHORS' => 2048, 'EP_PAGES' => 4096, 'EP_ALL_ARCHIVES' => 3644, 'EP_ALL' => 8191 ) as $__wprs_ep => $__wprs_mask ) {
	if ( ! defined( $__wprs_ep ) ) {
		define( $__wprs_ep, $__wprs_mask );
	}
}
/** /my-account/orders/ and /my-account/orders/5/ on the places named ( EP_ROOT | EP_PAGES… ); get_query_var( 'orders' ) is '' or '5'. */
function add_rewrite_endpoint( $name, $places = EP_PAGES, $query_var = true ) {
	$var = true === $query_var ? $name : ( $query_var ? (string) $query_var : $name );
	$GLOBALS['__wprs']['endpoints'][] = array( 'name' => (string) $name, 'query_var' => (string) $var, 'places' => (int) $places );
}
function flush_rewrite_rules( $hard = true ) {
	// Rules apply as soon as the plugin is active; there is nothing to flush.
}
/** A query variable of this request (the plugin's from rewrite rules or the address, or paged). */
function get_query_var( $var, $default = '' ) {
	$vars = (array) rp_query( 'vars', array() );
	// Set but empty ( /my-account/orders/ ) is '', as in WordPress; only unset gives the default.
	if ( array_key_exists( $var, $vars ) ) {
		return $vars[ $var ];
	}
	if ( 'paged' === $var || 'page' === $var ) {
		$p = (int) rp_query( 'paged', 0 );
		return $p > 1 ? $p : $default;
	}
	if ( 's' === $var ) {
		return (string) rp_query( 'search', $default );
	}
	return $default;
}
function set_query_var( $var, $value ) {
	$GLOBALS['__wprs']['__query_vars_set'][ $var ] = $value;
}

// ------------------------------------------------------------------ redirects

/** Send the visitor elsewhere (any http(s) address, e.g. a payment page). `exit;` after it is fine. */
function __wprs_pluggable_wp_redirect( $location, $status = 302, $x_redirect_by = 'RustPress' ) {
	$r = __wprs_host( array( 'op' => 'redirect', 'request' => __wprs_ctx( 'request.id', '' ), 'url' => (string) $location, 'status' => (int) $status ) );
	return ! empty( $r['ok'] );
}
/** Only to this site (falls back to the admin dashboard, like WordPress). */
function __wprs_pluggable_wp_safe_redirect( $location, $status = 302, $x_redirect_by = 'RustPress' ) {
	$r = __wprs_host( array( 'op' => 'redirect', 'request' => __wprs_ctx( 'request.id', '' ), 'url' => (string) $location, 'status' => (int) $status, 'safe' => true ) );
	if ( empty( $r['ok'] ) ) {
		return wp_redirect( admin_url(), $status );
	}
	return true;
}
function __wprs_pluggable_wp_validate_redirect( $location, $fallback = '' ) {
	$host = function ( $u ) { return strtolower( (string) parse_url( (string) $u, PHP_URL_HOST ) ); };
	$location = (string) $location;
	if ( '' !== $location && ( '/' === $location[0] && '//' !== substr( $location, 0, 2 ) || $host( $location ) === $host( home_url() ) ) ) {
		return $location;
	}
	return $fallback;
}

// ------------------------------------------------------------------ everyday helpers

function add_query_arg( ...$args ) {
	if ( is_array( $args[0] ?? null ) ) {
		$params = $args[0];
		$url    = $args[1] ?? ( $_SERVER['REQUEST_URI'] ?? '' );
	} else {
		$params = array( (string) ( $args[0] ?? '' ) => $args[1] ?? '' );
		$url    = $args[2] ?? ( $_SERVER['REQUEST_URI'] ?? '' );
	}
	$url      = (string) $url;
	$fragment = '';
	if ( false !== ( $h = strpos( $url, '#' ) ) ) {
		$fragment = substr( $url, $h );
		$url      = substr( $url, 0, $h );
	}
	$base  = $url;
	$query = array();
	if ( false !== ( $q = strpos( $url, '?' ) ) ) {
		$base = substr( $url, 0, $q );
		parse_str( substr( $url, $q + 1 ), $query );
	}
	foreach ( $params as $k => $v ) {
		if ( false === $v || null === $v ) {
			unset( $query[ $k ] );
		} else {
			$query[ $k ] = $v;
		}
	}
	$qs = http_build_query( $query );
	return $base . ( '' === $qs ? '' : '?' . $qs ) . $fragment;
}
function remove_query_arg( $key, $query = false ) {
	$keys = (array) $key;
	return add_query_arg( array_fill_keys( $keys, false ), false === $query ? ( $_SERVER['REQUEST_URI'] ?? '' ) : $query );
}
function wp_parse_args( $args, $defaults = array() ) {
	if ( is_object( $args ) ) {
		$args = get_object_vars( $args );
	} elseif ( ! is_array( $args ) ) {
		parse_str( (string) $args, $args );
	}
	return is_array( $defaults ) && $defaults ? array_merge( $defaults, $args ) : $args;
}
function wp_list_pluck( $list, $field, $index_key = null ) {
	$out = array();
	foreach ( (array) $list as $k => $item ) {
		$v = is_object( $item ) ? ( $item->$field ?? null ) : ( $item[ $field ] ?? null );
		if ( null === $index_key ) {
			$out[ $k ] = $v;
		} else {
			$out[ is_object( $item ) ? $item->$index_key : $item[ $index_key ] ] = $v;
		}
	}
	return $out;
}
function wp_list_filter( $list, $args = array(), $operator = 'AND' ) {
	return array_filter( (array) $list, function ( $item ) use ( $args, $operator ) {
		$matched = 0;
		foreach ( $args as $k => $v ) {
			$iv = is_object( $item ) ? ( $item->$k ?? null ) : ( $item[ $k ] ?? null );
			if ( $iv == $v ) {
				$matched++;
			}
		}
		$op = strtoupper( $operator );
		return 'AND' === $op ? $matched === count( $args ) : ( 'OR' === $op ? $matched > 0 : 0 === $matched );
	} );
}
function wp_array_slice_assoc( $array, $keys ) {
	return array_intersect_key( (array) $array, array_flip( (array) $keys ) );
}
function trailingslashit( $value ) {
	return untrailingslashit( $value ) . '/';
}
function untrailingslashit( $value ) {
	return rtrim( (string) $value, '/\\' );
}
function wp_parse_url( $url, $component = -1 ) {
	return parse_url( (string) $url, $component );
}
function stripslashes_deep( $value ) {
	return map_deep( $value, function ( $v ) { return is_string( $v ) ? stripslashes( $v ) : $v; } );
}
function map_deep( $value, $callback ) {
	if ( is_array( $value ) ) {
		foreach ( $value as $k => $v ) {
			$value[ $k ] = map_deep( $v, $callback );
		}
		return $value;
	}
	return call_user_func( $callback, $value );
}
// RustPress never adds slashes to request data, so these are no-ops kept for ported code.
function wp_unslash( $value ) {
	return $value;
}
function wp_slash( $value ) {
	return $value;
}
function sanitize_textarea_field( $str ) {
	return trim( wp_strip_all_tags( (string) $str ) );
}
function sanitize_file_name( $name ) {
	$name = preg_replace( '/[^A-Za-z0-9._-]+/', '-', (string) $name );
	$name = trim( preg_replace( '/-+/', '-', $name ), '.-' );
	return '' === $name ? 'file' : $name;
}
function sanitize_hex_color( $color ) {
	return preg_match( '/^#([A-Fa-f0-9]{3}){1,2}$/', (string) $color ) ? (string) $color : null;
}
function wp_kses( $content, $allowed_html = array(), $allowed_protocols = array() ) {
	// The core's sanitizer for post content (scripts, handlers and bad URLs never survive); a
	// narrower $allowed_html list isn't applied on top.
	return wp_kses_post( $content );
}
function wp_kses_data( $content ) {
	return wp_kses_post( $content );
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
function human_time_diff( $from, $to = 0 ) {
	$to   = $to ? (int) $to : time();
	$diff = abs( $to - (int) $from );
	foreach ( array( 31536000 => 'year', 2592000 => 'month', 604800 => 'week', 86400 => 'day', 3600 => 'hour', 60 => 'min' ) as $secs => $name ) {
		if ( $diff >= $secs ) {
			$n = (int) round( $diff / $secs );
			return $n . ' ' . $name . ( 1 === $n ? '' : 's' );
		}
	}
	return max( 1, $diff ) . ' second' . ( 1 === max( 1, $diff ) ? '' : 's' );
}
function size_format( $bytes, $decimals = 0 ) {
	$units = array( 'TB' => 1099511627776, 'GB' => 1073741824, 'MB' => 1048576, 'KB' => 1024, 'B' => 1 );
	foreach ( $units as $u => $mag ) {
		if ( (float) $bytes >= $mag ) {
			return number_format( $bytes / $mag, $decimals ) . ' ' . $u;
		}
	}
	return '0 B';
}
function is_ssl() {
	return ! empty( $_SERVER['HTTPS'] );
}
function wp_is_mobile() {
	return (bool) preg_match( '/Mobile|Android|Silk\/|Kindle|BlackBerry|Opera Mini|Opera Mobi/', (string) ( $_SERVER['HTTP_USER_AGENT'] ?? '' ) );
}
function submit_button( $text = null, $type = 'primary', $name = 'submit', $wrap = true, $other_attributes = null ) {
	echo get_submit_button( $text, $type, $name, $wrap, $other_attributes );
}
function get_submit_button( $text = null, $type = 'primary large', $name = 'submit', $wrap = true, $other_attributes = '' ) {
	$classes = 'button' . implode( '', array_map( function ( $t ) { return in_array( $t, array( 'primary', 'secondary', 'delete', 'small', 'large' ), true ) ? ' button-' . $t : ''; }, explode( ' ', (string) $type ) ) );
	$attrs   = '';
	if ( is_array( $other_attributes ) ) {
		foreach ( $other_attributes as $k => $v ) {
			$attrs .= ' ' . esc_attr( $k ) . '="' . esc_attr( $v ) . '"';
		}
	}
	$button = '<button type="submit" name="' . esc_attr( $name ) . '" id="' . esc_attr( $name ) . '" class="' . esc_attr( $classes ) . '"' . $attrs . '>' . esc_html( null === $text ? 'Save Changes' : $text ) . '</button>';
	return $wrap ? '<p class="submit">' . $button . '</p>' : $button;
}

// ------------------------------------------------------------------ translation
// Strings come back as written (the site's language is English); `gettext` filters still run, so
// a translation plugin can translate them.

function load_plugin_textdomain( $domain, $deprecated = false, $plugin_rel_path = false ) {
	return true;
}
function load_theme_textdomain( $domain, $path = false ) {
	return true;
}
function get_locale() {
	$l = (string) __wprs_ctx( 'site.locale', '' );
	return '' === $l ? 'en_US' : $l;
}
function determine_locale() {
	return get_locale();
}
function get_user_locale( $user = 0 ) {
	return get_locale();
}
function is_rtl() {
	return (bool) __wprs_ctx( 'site.rtl', false );
}
function translate( $text, $domain = 'default' ) {
	return __( $text, $domain );
}
function _nx( $single, $plural, $number, $context, $domain = 'default' ) {
	return _n( $single, $plural, $number, $domain );
}
function _n_noop( $singular, $plural, $domain = null ) {
	return array( 'singular' => $singular, 'plural' => $plural, 'domain' => $domain );
}
function translate_nooped_plural( $nooped, $count, $domain = 'default' ) {
	return _n( $nooped['singular'], $nooped['plural'], $count, $domain );
}
function esc_attr_e( $text, $domain = 'default' ) {
	echo esc_attr( __( $text, $domain ) );
}
function esc_html_x( $text, $context, $domain = 'default' ) {
	return esc_html( _x( $text, $context, $domain ) );
}
function esc_attr_x( $text, $context, $domain = 'default' ) {
	return esc_attr( _x( $text, $context, $domain ) );
}
function _ex( $text, $context, $domain = 'default' ) {
	echo _x( $text, $context, $domain );
}

// ------------------------------------------------------------------ JSON answers (AJAX, routes)

function wp_send_json( $response, $status_code = null, $flags = 0 ) {
	echo wp_json_encode( $response, $flags );
	throw new __WPRS_Exit();
}
function wp_send_json_success( $data = null, $status_code = null, $flags = 0 ) {
	wp_send_json( null === $data ? array( 'success' => true ) : array( 'success' => true, 'data' => $data ), $status_code, $flags );
}
function wp_send_json_error( $data = null, $status_code = null, $flags = 0 ) {
	if ( is_wp_error( $data ) ) {
		$data = array( array( 'code' => $data->get_error_code(), 'message' => $data->get_error_message() ) );
	}
	wp_send_json( null === $data ? array( 'success' => false ) : array( 'success' => false, 'data' => $data ), $status_code, $flags );
}
function __return_true() {
	return true;
}
function __return_false() {
	return false;
}
function __return_empty_string() {
	return '';
}
function rest_ensure_response( $response ) {
	return $response instanceof WP_REST_Response ? $response : new WP_REST_Response( $response );
}

class WP_Error {
	public $errors = array();
	public $error_data = array();
	public function __construct( $code = '', $message = '', $data = '' ) {
		if ( $code ) {
			$this->errors[ $code ][] = $message;
			$this->error_data[ $code ] = $data;
		}
	}
	public function get_error_code() {
		$c = array_keys( $this->errors );
		return $c[0] ?? '';
	}
	public function get_error_message() {
		$c = $this->get_error_code();
		return $this->errors[ $c ][0] ?? '';
	}
	public function get_error_data() {
		return $this->error_data[ $this->get_error_code() ] ?? null;
	}
}

class WP_REST_Request {
	private $data;
	private $url_params;
	public function __construct( $data, $url_params = array() ) {
		$this->data       = $data;
		$this->url_params = $url_params;
	}
	public function get_method() {
		return $this->data['method'] ?? 'GET';
	}
	public function get_route() {
		return $this->data['route'] ?? '';
	}
	public function get_params() {
		$body = is_array( $this->data['body'] ?? null ) ? $this->data['body'] : array();
		return array_merge( (array) ( $this->data['params'] ?? array() ), $body, $this->url_params );
	}
	public function get_param( $key ) {
		$p = $this->get_params();
		return $p[ $key ] ?? null;
	}
	public function get_url_params() {
		return $this->url_params;
	}
	public function get_query_params() {
		return (array) ( $this->data['params'] ?? array() );
	}
	public function get_json_params() {
		return is_array( $this->data['body'] ?? null ) ? $this->data['body'] : array();
	}
	public function get_body() {
		return is_string( $this->data['body'] ?? null ) ? $this->data['body'] : json_encode( $this->data['body'] ?? null );
	}
	public function get_header( $key ) {
		$h = array_change_key_case( (array) ( $this->data['headers'] ?? array() ) );
		return $h[ strtolower( $key ) ] ?? null;
	}
	public function offsetGet( $key ) {
		return $this->get_param( $key );
	}
}

class WP_REST_Response {
	public $data;
	public $status;
	public $headers;
	public function __construct( $data = null, $status = 200, $headers = array() ) {
		$this->data    = $data;
		$this->status  = $status;
		$this->headers = $headers;
	}
	public function set_status( $code ) {
		$this->status = $code;
	}
	public function header( $key, $value ) {
		$this->headers[ $key ] = $value;
	}
	public function get_data() {
		return $this->data;
	}
}

/* ------------------------------------------------------------------ dispatch */

function __wprs_route_regex( $route ) {
	$r = preg_replace( '/\{([a-zA-Z_]\w*)\}/', '(?P<$1>[^/]+)', $route );
	return '#^' . $r . '$#';
}

function __wprs_describe() {
	$s       = $GLOBALS['__wprs'];
	$filters = array();
	$actions = array();
	foreach ( $s['filters'] as $hook => $list ) {
		foreach ( $list as $h ) {
			$entry = array( 'hook' => $hook, 'priority' => $h['priority'], 'accepted_args' => $h['args'] );
			if ( 'action' === $h['type'] ) {
				$actions[ $hook . '|' . $h['priority'] ] = $entry;
			} else {
				$filters[ $hook . '|' . $h['priority'] ] = $entry;
			}
		}
	}
	$routes = array();
	foreach ( $s['routes'] as $r ) {
		$routes[] = array( 'namespace' => $r['namespace'], 'route' => $r['route'], 'methods' => $r['methods'], 'csrf' => $r['csrf'] ?? true );
	}
	$pages = array();
	foreach ( $s['admin_pages'] as $p ) {
		$pages[] = array( 'slug' => $p['slug'], 'title' => $p['title'], 'menu_title' => $p['menu_title'], 'capability' => $p['capability'], 'parent' => $p['parent'] ?? '', 'top_level' => ! empty( $p['top_level'] ), 'icon' => $p['icon'] ?? '', 'position' => $p['position'] ?? null, 'fullscreen' => ! empty( $p['fullscreen'] ), 'sections' => $p['sections'] ?? array(), 'description' => $p['description'] ?? '' );
	}
	return array(
		'filters'     => array_values( $filters ),
		'actions'     => array_values( $actions ),
		'shortcodes'  => array_keys( $s['shortcodes'] ),
		'blocks'      => array_values( array_diff( array_keys( $s['blocks'] ), array_keys( $s['block_types'] ) ) ),
		'block_types' => array_values( $s['block_types'] ),
		'routes'      => $routes,
		'post_types'  => $s['post_types'],
		'post_statuses' => $s['post_statuses'] ?? array(),
		'page_templates' => $s['page_templates'] ?? array(),
		'taxonomies'  => $s['taxonomies'],
		'admin_pages' => $pages,
		'pages'       => array_map( function ( $path ) use ( $s ) { return array( 'path' => $path, 'methods' => $s['public_pages'][ $path ]['methods'], 'csrf' => $s['public_pages'][ $path ]['csrf'] ?? true ); }, array_keys( $s['public_pages'] ) ),
		'csrf_except_ajax' => array_values( array_unique( $s['csrf_except_ajax'] ?? array() ) ),
		'rewrite_rules'    => $s['rewrite_rules'] ?? array(),
		'endpoints'        => $s['endpoints'] ?? array(),
		'link_rewrites'    => $s['link_rewrites'] ?? array(),
		'filter_batch'     => true,
		'dashboard_widgets' => array_values( array_map( function ( $w ) { unset( $w['cb'], $w['args'] ); return $w; }, $s['dashboard_widgets'] ?? array() ) ),
		// add_filter( 'query_vars', … ) adds to the list, like WordPress.
		'query_vars'       => array_values( array_unique( array_merge( $s['query_vars'] ?? array(), (array) apply_filters( 'query_vars', array() ) ) ) ),
		'ai_tools'    => array_map( function ( $name ) use ( $s ) { $t = $s['ai_tools'][ $name ]; unset( $t['cb'] ); $t['name'] = $name; return $t; }, array_keys( $s['ai_tools'] ) ),
		'meta_boxes'  => array_values( array_map( function ( $b ) { $b['render'] = ! empty( $b['cb'] ); unset( $b['cb'], $b['cb_args'] ); return $b; }, $s['meta_boxes'] ) ),
		'meta'        => $s['meta'],
		'assets'      => $GLOBALS['__wprs_static_assets'],
	);
}

/**
 * What WordPress has run before anything else happens: plugins_loaded, after_setup_theme and
 * init (where plugins register content types, shortcodes, blocks and handlers), then the hooks
 * this call needs ($more: admin_menu, rest_api_init…). Each runs once per call; a failing
 * callback is logged and skipped.
 */
function __wprs_bootstrap( $more = array() ) {
	static $done = array();
	foreach ( array_merge( array( 'muplugins_loaded', 'plugins_loaded', 'after_setup_theme', 'init' ), $more ) as $hook ) {
		if ( isset( $done[ $hook ] ) ) {
			continue;
		}
		$done[ $hook ] = '';
		ob_start();
		foreach ( __wprs_sorted( $hook ) as $h ) {
			if ( 'action' !== $h['type'] ) {
				continue;
			}
			try {
				call_user_func_array( $h['cb'], array_slice( array( '' ), 0, max( 0, $h['args'] ) ) );
			} catch ( __WPRS_Exit $e ) {
				break;
			} catch ( Throwable $e ) {
				error_log_rs( "$hook: " . get_class( $e ) . ': ' . $e->getMessage() );
			}
		}
		$done[ $hook ] = ob_get_clean();
	}
	return $done;
}

/*
 * Hooks WordPress fires as actions that print (manage_<type>_posts_custom_column,
 * restrict_manage_posts) and the core asks as filters returning HTML: what add_action handlers
 * echo is added to the value.
 */
function __wprs_echo_actions( $hook, $req, $value, $rest ) {
	$printed = '';
	foreach ( __wprs_sorted( $hook ) as $h ) {
		if ( 'action' !== $h['type'] || ( isset( $req['priority'] ) && (int) $h['priority'] !== (int) $req['priority'] ) ) {
			continue;
		}
		ob_start();
		try {
			call_user_func_array( $h['cb'], array_slice( $rest, 0, max( 0, $h['args'] ) ) );
		} catch ( Throwable $e ) {
			error_log_rs( "$hook: " . get_class( $e ) . ': ' . $e->getMessage() );
		}
		$printed .= ob_get_clean();
	}
	if ( '' === $printed ) {
		return $value;
	}
	return ( is_string( $value ) || null === $value ) ? (string) $value . $printed : $value;
}

function __wprs_handle( $req ) {
	$kind = $req['kind'] ?? 'describe';
	$hook = $req['hook'] ?? '';
	$args = $req['args'] ?? array();
	if ( 'describe' !== $kind ) {
		$more = array();
		if ( 'admin_page' === $kind ) {
			$more = array( 'admin_menu' );
		} elseif ( 'rest' === $kind ) {
			$more = array( 'rest_api_init' );
		} elseif ( 'block' === $kind ) {
			$more = array( 'widgets_init' ); // register_widget() makes blocks
		} elseif ( 'dashboard_widget' === $kind ) {
			$more = array( 'wp_dashboard_setup' );
		}
		$ran = __wprs_bootstrap( $more );
		// The core asking for one of those hooks: it has just run.
		if ( 'action' === $kind && isset( $ran[ $hook ] ) ) {
			return array( 'result' => null, 'output' => $ran[ $hook ] );
		}
	}
	$s    = $GLOBALS['__wprs'];
	switch ( $kind ) {
		case 'describe':
			// WordPress plugins register in hooks: content types in init, menus in admin_menu,
			// REST routes in rest_api_init, widgets in widgets_init. All of them run first.
			$GLOBALS['__wprs_describing'] = true;
			__wprs_bootstrap( array( 'admin_menu', 'widgets_init', 'rest_api_init', 'wp_dashboard_setup' ) );
			$GLOBALS['__wprs_describing'] = false;
			return array( 'result' => __wprs_describe() );

		case 'filter':
			$value = $args[0] ?? null;
			if ( 'user_has_cap' === $hook ) {
				return array( 'result' => __wprs_user_has_cap( $req, $args ) );
			}
			foreach ( __wprs_sorted( $hook ) as $h ) {
				// The core calls once per priority and names it; without it, every priority.
				if ( 'filter' !== $h['type'] || ( isset( $req['priority'] ) && (int) $h['priority'] !== (int) $req['priority'] ) ) {
					continue;
				}
				$call  = array_slice( array_merge( array( $value ), array_slice( $args, 1 ) ), 0, max( 1, $h['args'] ) );
				$value = call_user_func_array( $h['cb'], $call );
			}
			return array( 'result' => __wprs_echo_actions( $hook, $req, $value, array_slice( $args, 1 ) ) );

		case 'filter_batch':
			// The same filter over many values in one call (the links of a list).
			$out = array();
			foreach ( (array) ( $args[0] ?? array() ) as $a ) {
				$a     = (array) $a;
				$value = $a[0] ?? null;
				foreach ( __wprs_sorted( $hook ) as $h ) {
					if ( 'filter' !== $h['type'] || ( isset( $req['priority'] ) && (int) $h['priority'] !== (int) $req['priority'] ) ) {
						continue;
					}
					$value = call_user_func_array( $h['cb'], array_slice( array_merge( array( $value ), array_slice( $a, 1 ) ), 0, max( 1, $h['args'] ) ) );
				}
				$out[] = __wprs_echo_actions( $hook, $req, $value, array_slice( $a, 1 ) );
			}
			return array( 'result' => $out );

		case 'action':
			// admin-ajax.php: the request's fields are $_POST / $_REQUEST, like WordPress.
			if ( 0 === strpos( $hook, 'wp_ajax_' ) && is_array( $args[0] ?? null ) ) {
				$_POST    = $args[0];
				$_REQUEST = array_merge( $_GET, $_POST );
			}
			ob_start();
			try {
				foreach ( __wprs_sorted( $hook ) as $h ) {
					if ( 'action' === $h['type'] && ( ! isset( $req['priority'] ) || (int) $h['priority'] === (int) $req['priority'] ) ) {
						call_user_func_array( $h['cb'], array_slice( $args, 0, max( 0, $h['args'] ) ) );
					}
				}
			} catch ( __WPRS_Exit $e ) {
				// wp_send_json(), wp_die() in AJAX: what was printed is the answer.
			}
			return array( 'result' => null, 'output' => ob_get_clean() );

		case 'shortcode':
			if ( empty( $s['shortcodes'][ $hook ] ) ) {
				return array( 'error' => "unknown shortcode $hook" );
			}
			ob_start();
			$out     = call_user_func( $s['shortcodes'][ $hook ], (array) ( $args[0] ?? array() ), $args[1] ?? null, $hook );
			$printed = ob_get_clean();
			return array( 'result' => $printed . (string) $out );

		case 'block':
			if ( empty( $s['blocks'][ $hook ] ) ) {
				return array( 'error' => "unknown block $hook" );
			}
			ob_start();
			$out = call_user_func( $s['blocks'][ $hook ], (array) ( $args[0] ?? array() ), (string) ( $args[1] ?? '' ) );
			return array( 'result' => ob_get_clean() . (string) $out );

		case 'ai_tool':
			if ( empty( $s['ai_tools'][ $hook ]['cb'] ) ) {
				return array( 'error' => "unknown AI tool $hook" );
			}
			ob_start();
			$out = call_user_func( $s['ai_tools'][ $hook ]['cb'], (array) ( $args[0] ?? array() ), (array) ( $args[1] ?? array() ) );
			$printed = ob_get_clean();
			return array( 'result' => null === $out ? $printed : $out );

		case 'page':
			if ( empty( $s['public_pages'][ $hook ]['cb'] ) ) {
				return array( 'error' => "unknown page $hook" );
			}
			ob_start();
			$out = call_user_func( $s['public_pages'][ $hook ]['cb'], (array) ( $args[0] ?? array() ) );
			$printed = ob_get_clean();
			return array( 'result' => is_array( $out ) ? $out : $printed . (string) $out );

		case 'meta_box':
			if ( empty( $s['meta_boxes'][ $hook ]['cb'] ) ) {
				return array( 'error' => "unknown meta box $hook" );
			}
			$p    = (array) ( $args[0] ?? array() );
			$post = (object) array(
				'ID'          => (int) ( $p['id'] ?? 0 ),
				'post_title'  => $p['title']['raw'] ?? ( $p['title']['rendered'] ?? '' ),
				'post_type'   => $p['type'] ?? 'post',
				'post_status' => $p['status'] ?? 'draft',
				'post_name'   => $p['slug'] ?? '',
			);
			ob_start();
			call_user_func( $s['meta_boxes'][ $hook ]['cb'], $post, array( 'id' => $hook, 'args' => $s['meta_boxes'][ $hook ]['cb_args'] ) );
			return array( 'output' => ob_get_clean() );

		case 'dashboard_widget':
			$w = $s['dashboard_widgets'][ $hook ] ?? null;
			if ( ! $w || ! is_callable( $w['cb'] ) ) {
				// Not added for this user (wp_dashboard_setup checked a capability): not shown.
				return array( 'result' => null, 'output' => '' );
			}
			ob_start();
			call_user_func( $w['cb'], '', array( 'id' => $w['id'], 'title' => $w['title'], 'args' => $w['args'] ) );
			return array( 'result' => null, 'output' => ob_get_clean() );

		case 'admin_page':
			if ( empty( $s['admin_pages'][ $hook ]['cb'] ) ) {
				return array( 'error' => "unknown admin page $hook" );
			}
			if ( ! empty( $args[0]['post'] ) ) {
				$_POST = (array) $args[0]['post'];
			}
			$_GET     = (array) ( $args[0]['get'] ?? array() );
			$_REQUEST = array_merge( $_GET, $_POST );
			$_SERVER['REQUEST_METHOD'] = $args[0]['method'] ?? 'GET';
			ob_start();
			try {
				// What WordPress has run by the time a screen renders: admin_init (where plugins
				// register settings, sections and fields).
				__wprs_bootstrap( array( 'admin_init' ) );
				// A Settings API form (settings_fields) posted back here: save the group.
				if ( 'POST' === $_SERVER['REQUEST_METHOD'] && ! empty( $_POST['option_page'] ) && 'update' === ( $_POST['action'] ?? '' ) ) {
					__wprs_save_settings( (string) $_POST['option_page'] );
				}
				call_user_func( $s['admin_pages'][ $hook ]['cb'] );
			} catch ( __WPRS_Exit $e ) {
				// exit after a redirect or printing: what was printed is the page.
			}
			return array( 'output' => ob_get_clean() );

		case 'rest':
			$r = (array) ( $args[0] ?? array() );
			foreach ( $s['routes'] as $route ) {
				$full = '/' . $route['namespace'] . $route['route'];
				if ( ! in_array( strtoupper( $r['method'] ?? 'GET' ), $route['methods'], true ) && ! in_array( 'ANY', $route['methods'], true ) ) {
					continue;
				}
				if ( ! preg_match( __wprs_route_regex( $full ), $r['route'] ?? '', $m ) ) {
					continue;
				}
				$url_params = array_filter( $m, 'is_string', ARRAY_FILTER_USE_KEY );
				$request    = new WP_REST_Request( $r, $url_params );
				if ( $route['permission_callback'] && true !== call_user_func( $route['permission_callback'], $request ) ) {
					return array( 'result' => array( 'status' => 403, 'data' => array( 'code' => 'rest_forbidden', 'message' => 'Sorry, you are not allowed to do that.', 'data' => array( 'status' => 403 ) ) ) );
				}
				$res = call_user_func( $route['callback'], $request );
				if ( $res instanceof WP_Error ) {
					$d = $res->get_error_data();
					return array( 'result' => array( 'status' => $d['status'] ?? 400, 'data' => array( 'code' => $res->get_error_code(), 'message' => $res->get_error_message(), 'data' => $d ) ) );
				}
				$res = rest_ensure_response( $res );
				return array( 'result' => array( 'status' => $res->status, 'data' => $res->data, 'headers' => $res->headers ) );
			}
			return array( 'result' => array( 'status' => 404, 'data' => array( 'code' => 'rest_no_route', 'message' => 'No route was found matching the URL and request method.' ) ) );

		case 'activate':
		case 'deactivate':
			foreach ( $s[ $kind ] as $cb ) {
				call_user_func( $cb );
			}
			return array( 'result' => true );
	}
	return array( 'error' => "unknown request kind $kind" );
}

// WordPress's pluggable functions: a plugin may define its own (an SMTP wp_mail, its own
// wp_logout), as WordPress loads pluggable.php after plugins. The ones the plugin's files declare
// are made after its code has run (or when it requires wp-includes/pluggable.php), only where it
// didn't define them; the others now, so its main file can call them while it loads.
// The SDK's own version of each is __wprs_pluggable_<name>().
const __WPRS_PLUGGABLE = array( 'wp_mail', 'wp_set_auth_cookie', 'wp_logout', 'wp_clear_auth_cookie', 'wp_create_nonce', 'wp_verify_nonce', 'check_admin_referer', 'check_ajax_referer', 'wp_redirect', 'wp_safe_redirect', 'wp_validate_redirect', 'wp_generate_password', 'wp_rand', 'get_userdata', 'get_user_by', 'wp_get_current_user', 'is_user_logged_in' );

function __wprs_pluggables( $names = __WPRS_PLUGGABLE ) {
	foreach ( $names as $name ) {
		if ( ! function_exists( $name ) ) {
			eval( 'function ' . $name . '( ...$a ) { return __wprs_pluggable_' . $name . '( ...$a ); }' );
		}
	}
}

// The core reads the plugin's files once when it starts the process: WP_RS_OWN_PLUGGABLES lists
// the pluggables they declare as functions (not methods, comments or strings).
__wprs_pluggables( array_diff( __WPRS_PLUGGABLE, array_filter( explode( ',', (string) getenv( 'WP_RS_OWN_PLUGGABLES' ) ) ) ) );

register_shutdown_function( function () {
	// A worker's own process answers nothing: its copies do.
	if ( ! empty( $GLOBALS['__wprs_worker_parent'] ) ) {
		return;
	}
	$fatal = error_get_last();
	while ( ob_get_level() > 0 ) {
		ob_end_clean();
	}
	if ( $fatal && in_array( $fatal['type'], array( E_ERROR, E_PARSE, E_COMPILE_ERROR, E_CORE_ERROR ), true ) ) {
		$reply = array( 'error' => 'PHP fatal error: ' . $fatal['message'] . ' in ' . basename( $fatal['file'] ) . ':' . $fatal['line'] );
	} else {
		__wprs_pluggables();
		$GLOBALS['__wprs_dispatching'] = true;
		// WordPress code often ends with `exit;` (after wp_redirect, wp_send_json or printing a
		// page). PHP then skips the rest of this function, but still flushes output buffers: this
		// one turns what was printed into the reply.
		$GLOBALS['__wprs_replied'] = false;
		$GLOBALS['__wprs_early']   = '';
		ob_start( function ( $buffer, $phase ) {
			if ( ! empty( $GLOBALS['__wprs_replied'] ) ) {
				return $buffer;
			}
			if ( ! ( $phase & PHP_OUTPUT_HANDLER_FINAL ) ) {
				$GLOBALS['__wprs_early'] .= $buffer; // flushed early: keep it for the reply
				return '';
			}
			return "\n" . json_encode( __wprs_output_reply( $GLOBALS['__wprs_early'] . $buffer ), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR ) . "\n";
		}, 0 );
		try {
			$reply = __wprs_handle( $GLOBALS['__wprs_request'] );
			if ( ! empty( $GLOBALS['__wprs_assets'] ) && is_array( $reply ) && 'describe' !== ( $GLOBALS['__wprs_request']['kind'] ?? '' ) ) {
				$reply['assets'] = $GLOBALS['__wprs_assets'];
			}
		} catch ( __WPRS_Exit $e ) {
			// wp_send_json() outside an AJAX action: what was printed is the answer.
			$parts = array();
			while ( ob_get_level() > 1 ) {
				array_unshift( $parts, ob_get_clean() );
			}
			$GLOBALS['__wprs_replied'] = true;
			$out = $GLOBALS['__wprs_early'] . ob_get_clean() . implode( '', $parts );
			$reply = __wprs_output_reply( $out );
		} catch ( Throwable $e ) {
			$GLOBALS['__wprs_replied'] = true;
			while ( ob_get_level() > 0 ) {
				ob_end_clean();
			}
			$reply = array( 'error' => get_class( $e ) . ': ' . $e->getMessage() );
		}
	}
	$GLOBALS['__wprs_replied'] = true;
	if ( PHP_SAPI === 'cli-server' && ! headers_sent() ) {
		header( 'Content-Type: application/json' );
	}
	echo "\n" . json_encode( $reply, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR ) . "\n";
} );

/*
 * Kept running by the core (WP_RS_MODE=worker): this SDK is loaded once; for each call (one JSON
 * line on stdin) a fresh copy is forked, which loads the plugin and answers exactly as a new PHP
 * would, so nothing carries over between calls. "\x1eRPEND" marks the end of each answer.
 */
if ( 'worker' === getenv( 'WP_RS_MODE' ) && PHP_SAPI === 'cli' ) {
	$GLOBALS['__wprs_worker_parent'] = true;
	if ( ! function_exists( 'pcntl_fork' ) || ! function_exists( 'pcntl_waitpid' ) ) {
		fwrite( STDOUT, "\x1eRPNOFORK\n" );
		exit( 0 );
	}
	// The plugin's file is loaded by each copy itself: copies share the open script's read
	// position, so PHP's own run of it would find it already read after the first call.
	$__wprs_entry = realpath( (string) ( $_SERVER['SCRIPT_FILENAME'] ?? '' ) );
	fwrite( STDOUT, "\x1eRPREADY\n" );
	fflush( STDOUT );
	while ( true ) {
		$__wprs_line = fgets( STDIN );
		if ( false === $__wprs_line ) {
			exit( 0 );
		}
		if ( '' === trim( $__wprs_line ) ) {
			continue;
		}
		$__wprs_pid = pcntl_fork();
		if ( 0 === $__wprs_pid ) {
			$GLOBALS['__wprs_worker_parent'] = false;
			__wprs_begin( $__wprs_line );
			unset( $__wprs_line, $__wprs_pid );
			if ( $__wprs_entry ) {
				require $__wprs_entry;
			}
			exit; // the shutdown handler answers
		}
		if ( -1 === $__wprs_pid ) {
			fwrite( STDOUT, "\n" . json_encode( array( 'error' => 'PHP could not start a copy for this call.' ) ) . "\n" );
		} else {
			pcntl_waitpid( $__wprs_pid, $__wprs_status );
		}
		fwrite( STDOUT, "\x1eRPEND\n" );
		fflush( STDOUT );
	}
}
