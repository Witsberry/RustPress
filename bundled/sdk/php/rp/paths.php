<?php
/*
 * Folders and paths: content_url(), theme folders, wp_normalize_path(), wp_mkdir_p(), the
 * environment type.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

function content_url( $path = '' ) {
	return WP_CONTENT_URL . ( '' === (string) $path ? '' : '/' . ltrim( $path, '/' ) );
}
function get_theme_root( $stylesheet_or_template = '' ) {
	return WP_CONTENT_DIR . '/themes';
}
function get_theme_root_uri( $stylesheet_or_template = '', $theme_root = '' ) {
	return content_url( 'themes' );
}
function get_template() {
	return basename( TEMPLATEPATH );
}
function get_stylesheet() {
	return basename( STYLESHEETPATH );
}
function get_template_directory() {
	return TEMPLATEPATH;
}
function get_stylesheet_directory() {
	return STYLESHEETPATH;
}
function get_template_directory_uri() {
	return content_url( 'themes/' . get_template() );
}
function get_stylesheet_directory_uri() {
	return content_url( 'themes/' . get_stylesheet() );
}
function get_stylesheet_uri() {
	return get_stylesheet_directory_uri() . '/style.css';
}
function wp_normalize_path( $path ) {
	$wrapper = '';
	if ( preg_match( '|^[a-z][a-z0-9+.-]*://|i', (string) $path ) ) {
		list( $wrapper, $path ) = explode( '://', $path, 2 );
		$wrapper .= '://';
	}
	$path = preg_replace( '|(?<=.)/+|', '/', str_replace( '\\', '/', (string) $path ) );
	if ( ':' === substr( $path, 1, 1 ) ) {
		$path = ucfirst( $path );
	}
	return $wrapper . $path;
}
function path_is_absolute( $path ) {
	return '' !== (string) $path && ( '/' === $path[0] || '\\' === $path[0] || (bool) preg_match( '#^[a-zA-Z]:[\\\\/]#', $path ) || false !== strpos( $path, '://' ) );
}
function path_join( $base, $path ) {
	return path_is_absolute( $path ) ? $path : rtrim( $base, '/' ) . '/' . $path;
}
/** Makes the folder and its parents. Outside the folders a plugin may write to it returns false (the plugin sandbox). */
function wp_mkdir_p( $target ) {
	$target = rtrim( str_replace( '//', '/', (string) $target ), '/' );
	if ( '' === $target ) {
		$target = '/';
	}
	if ( @file_exists( $target ) ) {
		return @is_dir( $target );
	}
	return @mkdir( $target, 0755, true ) || @is_dir( $target );
}
function get_temp_dir() {
	return trailingslashit( sys_get_temp_dir() );
}
function wp_is_writable( $path ) {
	return @is_writable( $path );
}
function wp_get_environment_type() {
	$t = defined( 'WP_ENVIRONMENT_TYPE' ) ? WP_ENVIRONMENT_TYPE : ( getenv( 'WP_ENVIRONMENT_TYPE' ) ?: 'production' );
	return in_array( $t, array( 'local', 'development', 'staging', 'production' ), true ) ? $t : 'production';
}
function is_multisite() {
	return false;
}
function wp_doing_cron() {
	return defined( 'DOING_CRON' ) && DOING_CRON;
}
