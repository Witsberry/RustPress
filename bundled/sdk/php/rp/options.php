<?php
/*
 * Options, the object cache, transients and rate limits.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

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

function delete_option( $name ) {
	unset( $GLOBALS['__wprs']['options'][ $name ] );
	$r = __wprs_host( array( 'op' => 'delete_option', 'name' => $name ) );
	return ! empty( $r['ok'] );
}
