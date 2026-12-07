<?php
/*
 * Constants WordPress code expects: the ones WordPress defines while it boots (folders, addresses,
 * time and size units, cookies, debugging), query result types and rewrite endpoints.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/*
 * Every constant WordPress defines while it boots (wp-includes/default-constants.php, load.php,
 * wp-settings.php), so plugins that read them load as on WordPress. Paths and addresses come
 * from the core (RP_CONTENT_DIR, RP_SITE_URL…); a constant the plugin or its config already
 * defined is kept. sdk_constants_cover_wordpress (src/plugins) fails when one is missing.
 */
function __wprs_define( $name, $value ) {
	if ( ! defined( $name ) ) {
		define( $name, $value );
	}
}
( function () {
	$env  = function ( $name, $fallback = '' ) {
		$v = getenv( $name );
		return ( false === $v || '' === $v ) ? $fallback : $v;
	};
	$dir  = function ( $p ) {
		return rtrim( (string) $p, '/\\' );
	};
	$plugin_dir = $dir( $env( 'RP_PLUGIN_DIR', $env( 'WP_RS_PLUGIN_DIR', getcwd() ) ) );
	$content    = $dir( $env( 'RP_CONTENT_DIR', dirname( $plugin_dir, 2 ) ) );
	$site       = rtrim( $env( 'RP_SITE_URL' ), '/' );
	$home       = rtrim( $env( 'RP_HOME_URL', $site ), '/' );
	$content_url = rtrim( $env( 'RP_CONTENT_URL', $site . '/rp-content' ), '/' );
	$content_rel = basename( $content );

	// Time and size.
	__wprs_define( 'MINUTE_IN_SECONDS', 60 );
	__wprs_define( 'HOUR_IN_SECONDS', 60 * MINUTE_IN_SECONDS );
	__wprs_define( 'DAY_IN_SECONDS', 24 * HOUR_IN_SECONDS );
	__wprs_define( 'WEEK_IN_SECONDS', 7 * DAY_IN_SECONDS );
	__wprs_define( 'MONTH_IN_SECONDS', 30 * DAY_IN_SECONDS );
	__wprs_define( 'YEAR_IN_SECONDS', 365 * DAY_IN_SECONDS );
	__wprs_define( 'KB_IN_BYTES', 1024 );
	__wprs_define( 'MB_IN_BYTES', 1024 * KB_IN_BYTES );
	__wprs_define( 'GB_IN_BYTES', 1024 * MB_IN_BYTES );
	__wprs_define( 'TB_IN_BYTES', 1024 * GB_IN_BYTES );
	__wprs_define( 'PB_IN_BYTES', 1024 * TB_IN_BYTES );
	__wprs_define( 'EB_IN_BYTES', 1024 * PB_IN_BYTES );
	__wprs_define( 'ZB_IN_BYTES', 1024 * EB_IN_BYTES );
	__wprs_define( 'YB_IN_BYTES', 1024 * ZB_IN_BYTES );
	__wprs_define( 'WP_START_TIMESTAMP', microtime( true ) );

	// Folders and addresses.
	__wprs_define( 'WP_CONTENT_DIR', $content );
	__wprs_define( 'WP_CONTENT_URL', $content_url );
	__wprs_define( 'WP_PLUGIN_DIR', WP_CONTENT_DIR . '/plugins' );
	__wprs_define( 'WP_PLUGIN_URL', WP_CONTENT_URL . '/plugins' );
	__wprs_define( 'PLUGINDIR', $content_rel . '/plugins' );
	__wprs_define( 'WPMU_PLUGIN_DIR', WP_CONTENT_DIR . '/mu-plugins' );
	__wprs_define( 'WPMU_PLUGIN_URL', WP_CONTENT_URL . '/mu-plugins' );
	__wprs_define( 'MUPLUGINDIR', $content_rel . '/mu-plugins' );
	__wprs_define( 'WP_LANG_DIR', WP_CONTENT_DIR . '/languages' );
	__wprs_define( 'LANGDIR', $content_rel . '/languages' );
	$stylesheet = $dir( $env( 'RP_STYLESHEET_DIR', WP_CONTENT_DIR . '/themes/twentyrust' ) );
	__wprs_define( 'STYLESHEETPATH', $stylesheet );
	__wprs_define( 'TEMPLATEPATH', $dir( $env( 'RP_TEMPLATE_DIR', $stylesheet ) ) );
	__wprs_define( 'WP_DEFAULT_THEME', 'twentyrust' );

	// Debugging, memory, behaviour: WordPress's defaults.
	__wprs_define( 'WP_DEBUG', false );
	__wprs_define( 'WP_DEBUG_DISPLAY', true );
	__wprs_define( 'WP_DEBUG_LOG', false );
	__wprs_define( 'SCRIPT_DEBUG', false );
	__wprs_define( 'WP_CACHE', false );
	__wprs_define( 'WP_DEVELOPMENT_MODE', '' );
	__wprs_define( 'WP_MEMORY_LIMIT', (string) ini_get( 'memory_limit' ) );
	__wprs_define( 'WP_MAX_MEMORY_LIMIT', (string) ini_get( 'memory_limit' ) );
	__wprs_define( 'MULTISITE', false );
	__wprs_define( 'SHORTINIT', false );
	__wprs_define( 'MEDIA_TRASH', false );
	__wprs_define( 'EMPTY_TRASH_DAYS', 30 );
	__wprs_define( 'AUTOSAVE_INTERVAL', MINUTE_IN_SECONDS );
	__wprs_define( 'WP_POST_REVISIONS', true );
	__wprs_define( 'WP_CRON_LOCK_TIMEOUT', MINUTE_IN_SECONDS );
	__wprs_define( 'WP_SANDBOX_SCRAPING', false );
	__wprs_define( 'WP_FEATURE_BETTER_PASSWORDS', true );
	__wprs_define( 'FORCE_SSL_ADMIN', 0 === strpos( $site, 'https://' ) );

	// Cookie names and paths, as WordPress names them.
	__wprs_define( 'COOKIEHASH', md5( $site ) );
	__wprs_define( 'USER_COOKIE', 'wordpressuser_' . COOKIEHASH );
	__wprs_define( 'PASS_COOKIE', 'wordpresspass_' . COOKIEHASH );
	__wprs_define( 'AUTH_COOKIE', 'wordpress_' . COOKIEHASH );
	__wprs_define( 'SECURE_AUTH_COOKIE', 'wordpress_sec_' . COOKIEHASH );
	__wprs_define( 'LOGGED_IN_COOKIE', 'wordpress_logged_in_' . COOKIEHASH );
	__wprs_define( 'TEST_COOKIE', 'wordpress_test_cookie' );
	__wprs_define( 'RECOVERY_MODE_COOKIE', 'wordpress_rec_' . COOKIEHASH );
	$path = function ( $url ) {
		return preg_replace( '|https?://[^/]+|i', '', $url . '/' );
	};
	__wprs_define( 'COOKIEPATH', $path( $home ) );
	__wprs_define( 'SITECOOKIEPATH', $path( $site ) );
	__wprs_define( 'ADMIN_COOKIE_PATH', SITECOOKIEPATH . 'rp-admin' );
	__wprs_define( 'PLUGINS_COOKIE_PATH', rtrim( $path( WP_PLUGIN_URL ), '/' ) );
	__wprs_define( 'COOKIE_DOMAIN', false );
} )();

if ( ! defined( 'OBJECT' ) ) {
	define( 'OBJECT', 'OBJECT' );
	define( 'OBJECT_K', 'OBJECT_K' );
	define( 'ARRAY_A', 'ARRAY_A' );
	define( 'ARRAY_N', 'ARRAY_N' );
}

// Rewrite endpoint masks (add_rewrite_endpoint).
foreach ( array( 'EP_NONE' => 0, 'EP_PERMALINK' => 1, 'EP_ATTACHMENT' => 2, 'EP_DATE' => 4, 'EP_YEAR' => 8, 'EP_MONTH' => 16, 'EP_DAY' => 32, 'EP_ROOT' => 64, 'EP_COMMENTS' => 128, 'EP_SEARCH' => 256, 'EP_CATEGORIES' => 512, 'EP_TAGS' => 1024, 'EP_AUTHORS' => 2048, 'EP_PAGES' => 4096, 'EP_ALL_ARCHIVES' => 3644, 'EP_ALL' => 8191 ) as $__wprs_ep => $__wprs_mask ) {
	if ( ! defined( $__wprs_ep ) ) {
		define( $__wprs_ep, $__wprs_mask );
	}
}
