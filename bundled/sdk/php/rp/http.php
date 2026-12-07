<?php
/*
 * Outgoing HTTP requests: wp_remote_get(), wp_remote_post()…
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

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
/**
 * Another website, through the core (the "network" permission): {status, headers, body, json}.
 * $args: headers, body (text, or an array sent as JSON), timeout (seconds, at most 15), and for
 * binary data body_base64 (bytes to send, base64), body_upload (a file from the uploads folder,
 * e.g. '2026/12/photo.jpg', streamed from disk; the "uploads" permission; up to 120 s) and
 * response_base64 (true: the answer comes back as body_base64, intact).
 */
function rp_http( $method, $url, $args = array() ) {
	$op = array( 'op' => 'http', 'method' => strtoupper( $method ), 'url' => (string) $url, 'headers' => (object) ( $args['headers'] ?? array() ), 'body' => $args['body'] ?? null );
	// Left out: the core's limit (15 s, 120 s with body_upload).
	foreach ( array( 'timeout', 'body_base64', 'body_upload', 'response_base64' ) as $k ) {
		if ( isset( $args[ $k ] ) ) {
			$op[ $k ] = $args[ $k ];
		}
	}
	return __wprs_host( $op );
}
