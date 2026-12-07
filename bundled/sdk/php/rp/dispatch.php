<?php
/*
 * Answering the core: describe, the request kinds, the reply, and the kept-running worker.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/**
 * A plugin stopped on a function, constant or class it expects WordPress to have: say which and
 * what to do, after PHP's own message (the SDK provides most of WordPress, not all of it).
 */
function __wprs_explain( $message ) {
	if ( ! preg_match( '/Call to undefined function ([\w\\\\]+)\(|Undefined constant "([\w\\\\]+)"|Class "([\w\\\\]+)" not found/', (string) $message, $m ) ) {
		return $message;
	}
	$name = ltrim( (string) ( $m[1] ?: ( $m[2] ?? '' ) ?: ( $m[3] ?? '' ) ), '\\' );
	$what = '' !== $m[1] ? 'function ' . $name . '()' : ( ! empty( $m[2] ) ? 'constant ' . $name : 'class ' . $name );
	return $message . ' — the plugin needs the ' . $what . ', which RustPress\'s PHP SDK doesn\'t provide. If it is part of WordPress, report it at https://github.com/Witsberry/RustPress/issues with this message; if it comes from another plugin, install and activate that one first.';
}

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
				error_log_rs( "$hook: " . __wprs_explain( get_class( $e ) . ': ' . $e->getMessage() ) );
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
			error_log_rs( "$hook: " . __wprs_explain( get_class( $e ) . ': ' . $e->getMessage() ) );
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
		$reply = array( 'error' => __wprs_explain( 'PHP fatal error: ' . $fatal['message'] . ' in ' . basename( $fatal['file'] ) . ':' . $fatal['line'] ) );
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
			$reply = array( 'error' => __wprs_explain( get_class( $e ) . ': ' . $e->getMessage() ) );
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
