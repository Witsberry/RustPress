<?php
/*
 * Ending a request: wp_die(), wp_send_json(), and turning printed output into the reply.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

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
