<?php
/*
 * WP_Error and the REST request and response classes.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

function is_wp_error( $thing ) {
	return $thing instanceof WP_Error;
}

function rest_ensure_response( $response ) {
	return $response instanceof WP_REST_Response ? $response : new WP_REST_Response( $response );
}

class WP_Error {
	public $errors = array();
	public $error_data = array();
	public function __construct( $code = '', $message = '', $data = '' ) {
		if ( $code ) {
			$this->errors[ $code ][] = $message;
			$this->error_data[ $code ] = $data;
		}
	}
	public function get_error_code() {
		$c = array_keys( $this->errors );
		return $c[0] ?? '';
	}
	public function get_error_message() {
		$c = $this->get_error_code();
		return $this->errors[ $c ][0] ?? '';
	}
	public function get_error_data() {
		return $this->error_data[ $this->get_error_code() ] ?? null;
	}
}

class WP_REST_Request {
	private $data;
	private $url_params;
	public function __construct( $data, $url_params = array() ) {
		$this->data       = $data;
		$this->url_params = $url_params;
	}
	public function get_method() {
		return $this->data['method'] ?? 'GET';
	}
	public function get_route() {
		return $this->data['route'] ?? '';
	}
	public function get_params() {
		$body = is_array( $this->data['body'] ?? null ) ? $this->data['body'] : array();
		return array_merge( (array) ( $this->data['params'] ?? array() ), $body, $this->url_params );
	}
	public function get_param( $key ) {
		$p = $this->get_params();
		return $p[ $key ] ?? null;
	}
	public function get_url_params() {
		return $this->url_params;
	}
	public function get_query_params() {
		return (array) ( $this->data['params'] ?? array() );
	}
	public function get_json_params() {
		return is_array( $this->data['body'] ?? null ) ? $this->data['body'] : array();
	}
	public function get_body() {
		return is_string( $this->data['body'] ?? null ) ? $this->data['body'] : json_encode( $this->data['body'] ?? null );
	}
	public function get_header( $key ) {
		$h = array_change_key_case( (array) ( $this->data['headers'] ?? array() ) );
		return $h[ strtolower( $key ) ] ?? null;
	}
	public function offsetGet( $key ) {
		return $this->get_param( $key );
	}
}

class WP_REST_Response {
	public $data;
	public $status;
	public $headers;
	public function __construct( $data = null, $status = 200, $headers = array() ) {
		$this->data    = $data;
		$this->status  = $status;
		$this->headers = $headers;
	}
	public function set_status( $code ) {
		$this->status = $code;
	}
	public function header( $key, $value ) {
		$this->headers[ $key ] = $value;
	}
	public function get_data() {
		return $this->data;
	}
}
