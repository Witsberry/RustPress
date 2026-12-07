<?php
/*
 * Scripts and styles: wp_enqueue_script(), wp_localize_script()…
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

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
