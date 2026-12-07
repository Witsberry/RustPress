<?php
/*
 * Attachments and the uploads folder.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

function wp_get_attachment_url( $attachment_id = 0 ) {
	list( $st, $m ) = __wprs_rest( 'GET', '/wp/v2/media/' . (int) $attachment_id . '?_fields=source_url' );
	return ( 200 === $st && ! empty( $m['source_url'] ) ) ? $m['source_url'] : false;
}

/** [url, width, height, is_intermediate] for a size (thumbnail, medium, large, full). */
function wp_get_attachment_image_src( $attachment_id, $size = 'thumbnail', $icon = false ) {
	list( $st, $m ) = __wprs_rest( 'GET', '/wp/v2/media/' . (int) $attachment_id . '?_fields=source_url,media_details' );
	if ( 200 !== $st || empty( $m['source_url'] ) ) {
		return false;
	}
	$s = is_string( $size ) ? ( $m['media_details']['sizes'][ $size ] ?? null ) : null;
	if ( $s ) {
		return array( $s['source_url'], (int) $s['width'], (int) $s['height'], true );
	}
	return array( $m['source_url'], (int) ( $m['media_details']['width'] ?? 0 ), (int) ( $m['media_details']['height'] ?? 0 ), false );
}

function wp_get_attachment_image( $attachment_id, $size = 'thumbnail', $icon = false, $attr = '' ) {
	$src = wp_get_attachment_image_src( $attachment_id, $size );
	if ( ! $src ) {
		return '';
	}
	$attr = wp_parse_args( $attr, array( 'alt' => '', 'loading' => 'lazy', 'decoding' => 'async', 'class' => 'attachment-' . ( is_string( $size ) ? $size : 'custom' ) ) );
	$html = '<img src="' . esc_url( $src[0] ) . '" width="' . (int) $src[1] . '" height="' . (int) $src[2] . '"';
	foreach ( $attr as $k => $v ) {
		$html .= ' ' . esc_attr( $k ) . '="' . esc_attr( $v ) . '"';
	}
	return $html . ' />';
}

function wp_upload_dir( $time = null, $create_dir = true, $refresh_cache = false ) {
	$base = rtrim( (string) __wprs_ctx( 'site.home', '' ), '/' ) . '/rp-content/uploads';
	return array( 'path' => '', 'url' => $base, 'subdir' => '', 'basedir' => '', 'baseurl' => $base, 'error' => 'Plugins upload files with media_sideload (rp_api POST /wp/v2/media); the folder itself is the core\'s.' );
}

/*
 * Uploaded files, for storage plugins (S3, R2, a CDN) with the "uploads" permission: read only,
 * by the relative path add_attachment lists ('2026/12/photo.jpg'). Send large files with
 * rp_http( 'PUT', $url, array( 'body_upload' => $file ) ) instead of reading them.
 */

/** The file's bytes (up to 10 MB); throws RuntimeException when it can't be read. */
function rp_upload_get( $file ) {
	$r = __wprs_host( array( 'op' => 'upload_get', 'file' => (string) $file ) );
	if ( ! is_array( $r ) || ! empty( $r['error'] ) ) {
		throw new RuntimeException( is_array( $r ) ? (string) $r['error'] : 'Reading the upload failed.' );
	}
	return base64_decode( (string) $r['data_base64'] );
}

/** array( 'size', 'mime', 'modified' ), or null when there is no such file (or no permission). */
function rp_upload_info( $file ) {
	$r = __wprs_host( array( 'op' => 'upload_info', 'file' => (string) $file ) );
	return is_array( $r ) && empty( $r['error'] ) ? $r : null;
}

/**
 * A media library image (JPEG/PNG) saved as WebP ("content:write"): links in posts and post meta
 * follow, the old files are deleted unless 'keep_original'. 'quality' 1-100 (default: the owner's
 * Settings › Media). Returns array( 'converted', 'file', 'url', 'saved', 'posts_updated' ) or
 * array( 'converted' => false, 'reason' ); throws RuntimeException on an error.
 */
function rp_convert_image( $id, $args = array() ) {
	$op = array( 'op' => 'image_convert', 'id' => (int) $id, 'format' => 'webp' );
	if ( isset( $args['quality'] ) ) {
		$op['quality'] = (float) $args['quality'];
	}
	if ( isset( $args['keep_original'] ) ) {
		$op['keep_original'] = (bool) $args['keep_original'];
	}
	$r = __wprs_host( $op );
	if ( ! is_array( $r ) || ! empty( $r['error'] ) ) {
		throw new RuntimeException( is_array( $r ) ? (string) $r['error'] : 'Converting the image failed.' );
	}
	return $r;
}
