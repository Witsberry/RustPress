<?php
/*
 * The plugin itself: its folder and address, activation hooks, is_plugin_active().
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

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

/** The installed version of another plugin (null when it isn't installed). */
function wp_rs_plugin_version( $slug ) {
	$r = __wprs_host( array( 'op' => 'plugin_active', 'slug' => (string) $slug ) );
	return ( is_array( $r ) && ! empty( $r['installed'] ) ) ? (string) $r['version'] : null;
}

function register_activation_hook( $file, $callback ) {
	$GLOBALS['__wprs']['activate'][] = $callback;
}

function register_deactivation_hook( $file, $callback ) {
	$GLOBALS['__wprs']['deactivate'][] = $callback;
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

function plugin_dir_path( $file ) {
	return rtrim( dirname( $file ), '/' ) . '/';
}

function plugin_basename( $file ) {
	return basename( dirname( $file ) ) . '/' . basename( $file );
}

function plugins_url( $path = '', $plugin = '' ) {
	$base = getenv( 'RP_CONTENT_URL' ) ? WP_PLUGIN_URL : rtrim( site_url( 'rp-content/plugins' ), '/' );
	return $base . '/' . getenv( 'WP_RS_PLUGIN' ) . '/' . ltrim( $path, '/' );
}

function plugin_dir_url( $file ) {
	return plugins_url( '' ) ;
}
