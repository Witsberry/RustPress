<?php
/*
 * The plugin's own files (private and public), kept by the core.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/**
 * Private files (rp-content/plugin-files/<slug>/, never served directly): invoices, downloads,
 * exports. Hand one to a visitor from a page or route after your own checks:
 * return array( 'file' => 'invoices/42.pdf', 'download_name' => 'Invoice 42.pdf' ) ('inline' => true shows it).
 * Bytes you made: array( 'body_base64' => base64_encode( $png ), 'headers' => array( 'Content-Type' => 'image/png' ) ).
 */
function rp_file_put( $path, $data ) {
	$r = __wprs_host( array( 'op' => 'file_put', 'path' => (string) $path, 'data_base64' => base64_encode( (string) $data ) ) );
	if ( is_array( $r ) && ! empty( $r['error'] ) ) {
		throw new RuntimeException( $r['error'] );
	}
	return (int) ( $r['size'] ?? 0 );
}

/** A public file (generated CSS, fonts, images; no scripts, pages or SVG): returns its address, which changes with the content. */
function rp_public_file_put( $path, $data ) {
	$r = __wprs_host( array( 'op' => 'public_file_put', 'path' => (string) $path, 'data_base64' => base64_encode( (string) $data ) ) );
	if ( is_array( $r ) && ! empty( $r['error'] ) ) {
		throw new RuntimeException( $r['error'] );
	}
	return (string) ( $r['url'] ?? '' );
}

/** The address of a public file, or null when it doesn't exist. */
function rp_public_file_url( $path ) {
	$r = __wprs_host( array( 'op' => 'public_file_url', 'path' => (string) $path ) );
	return ! empty( $r['exists'] ) ? (string) $r['url'] : null;
}

function rp_public_file_delete( $path ) {
	$r = __wprs_host( array( 'op' => 'public_file_delete', 'path' => (string) $path ) );
	return ! empty( $r['deleted'] );
}

function rp_file_get( $path ) {
	$r = __wprs_host( array( 'op' => 'file_get', 'path' => (string) $path, 'base64' => true ) );
	if ( ! is_array( $r ) || ! empty( $r['error'] ) ) {
		return false;
	}
	return base64_decode( (string) ( $r['data_base64'] ?? '' ) );
}

function rp_file_delete( $path ) {
	$r = __wprs_host( array( 'op' => 'file_delete', 'path' => (string) $path ) );
	return ! empty( $r['deleted'] );
}

function rp_file_exists( $path ) {
	$r = __wprs_host( array( 'op' => 'file_exists', 'path' => (string) $path ) );
	return ! empty( $r['value'] );
}

/** [ [ 'path' => …, 'size' => …, 'modified' => … ], … ] */
function rp_file_list( $prefix = '' ) {
	$r = __wprs_host( array( 'op' => 'file_list', 'prefix' => (string) $prefix ) );
	return is_array( $r ) ? ( $r['files'] ?? array() ) : array();
}
