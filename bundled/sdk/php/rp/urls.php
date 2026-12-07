<?php
/*
 * Site addresses and query strings: home_url(), admin_url(), add_query_arg(), redirects.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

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

function trailingslashit( $value ) {
	return untrailingslashit( $value ) . '/';
}

function untrailingslashit( $value ) {
	return rtrim( (string) $value, '/\\' );
}

function wp_parse_url( $url, $component = -1 ) {
	return parse_url( (string) $url, $component );
}
