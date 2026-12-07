<?php
/*
 * Pluggable functions: the SDK's versions, defined under WordPress's names unless the plugin defines its own.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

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
