<?php
/*
 * Actions and filters: add_filter(), do_action(), apply_filters(), and the core's own hooks.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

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

function __return_true() {
	return true;
}

function __return_false() {
	return false;
}

function __return_empty_string() {
	return '';
}
