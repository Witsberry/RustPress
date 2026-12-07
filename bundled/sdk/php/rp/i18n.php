<?php
/*
 * Translations, locale, dates and number formats.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

function current_time( $type = 'mysql', $gmt = 0 ) {
	return 'timestamp' === $type || 'U' === $type ? time() : gmdate( 'mysql' === $type ? 'Y-m-d H:i:s' : $type );
}

function date_i18n( $format, $timestamp = false ) {
	return gmdate( $format, $timestamp ?: time() );
}

function wp_date( $format, $timestamp = null ) {
	return gmdate( $format, $timestamp ?? time() );
}

/**
 * Translations from language packs (languages/<domain>-<locale>.json; the plugin's slug is its
 * domain, 'default' means it too), loaded once per request and language.
 */
function __wprs_translate( $text, $domain = 'default' ) {
	$locale = get_locale();
	if ( 'en_US' === $locale ) {
		return $text;
	}
	$domain = ( 'default' === $domain || '' === $domain ) ? (string) __wprs_ctx( 'plugin', '' ) : $domain;
	// Kept per request (a pack updated on disk is read again by the next request), for every
	// domain the request uses.
	$req = (string) __wprs_ctx( 'request.id', '' );
	if ( ( $GLOBALS['__wprs']['i18n_req'] ?? null ) !== $req ) {
		$GLOBALS['__wprs']['i18n']     = array();
		$GLOBALS['__wprs']['i18n_req'] = $req;
	}
	$key = $locale . '|' . $domain;
	if ( ! isset( $GLOBALS['__wprs']['i18n'][ $key ] ) ) {
		$r = __wprs_host( array( 'op' => 'translations', 'domain' => $domain ) );
		$GLOBALS['__wprs']['i18n'][ $key ] = is_array( $r['messages'] ?? null ) ? $r['messages'] : array();
	}
	$m = $GLOBALS['__wprs']['i18n'][ $key ];
	return isset( $m[ $text ] ) ? $m[ $text ] : $text;
}

function __( $text, $domain = 'default' ) {
	$t = __wprs_translate( $text, $domain );
	return has_filter( 'gettext' ) ? apply_filters( 'gettext', $t, $text, $domain ) : $t;
}

function _x( $text, $context, $domain = 'default' ) {
	$t = __wprs_translate( $text, $domain );
	return has_filter( 'gettext_with_context' ) ? apply_filters( 'gettext_with_context', $t, $text, $context, $domain ) : $t;
}

function _e( $text, $domain = 'default' ) {
	echo __( $text, $domain );
}

function esc_html__( $text, $domain = 'default' ) {
	return esc_html( __( $text, $domain ) );
}

function esc_html_e( $text, $domain = 'default' ) {
	echo esc_html( __( $text, $domain ) );
}

function esc_attr__( $text, $domain = 'default' ) {
	return esc_attr( __( $text, $domain ) );
}

function _n( $single, $plural, $number, $domain = 'default' ) {
	$t = __wprs_translate( 1 === (int) $number ? $single : $plural, $domain );
	return has_filter( 'ngettext' ) ? apply_filters( 'ngettext', $t, $single, $plural, $number, $domain ) : $t;
}

function number_format_i18n( $number, $decimals = 0 ) {
	return number_format( (float) $number, $decimals );
}

function human_time_diff( $from, $to = 0 ) {
	$to   = $to ? (int) $to : time();
	$diff = abs( $to - (int) $from );
	foreach ( array( 31536000 => 'year', 2592000 => 'month', 604800 => 'week', 86400 => 'day', 3600 => 'hour', 60 => 'min' ) as $secs => $name ) {
		if ( $diff >= $secs ) {
			$n = (int) round( $diff / $secs );
			return $n . ' ' . $name . ( 1 === $n ? '' : 's' );
		}
	}
	return max( 1, $diff ) . ' second' . ( 1 === max( 1, $diff ) ? '' : 's' );
}

function size_format( $bytes, $decimals = 0 ) {
	$units = array( 'TB' => 1099511627776, 'GB' => 1073741824, 'MB' => 1048576, 'KB' => 1024, 'B' => 1 );
	foreach ( $units as $u => $mag ) {
		if ( (float) $bytes >= $mag ) {
			return number_format( $bytes / $mag, $decimals ) . ' ' . $u;
		}
	}
	return '0 B';
}

// Strings come back as written (the site's language is English); `gettext` filters still run, so
// a translation plugin can translate them.

function load_plugin_textdomain( $domain, $deprecated = false, $plugin_rel_path = false ) {
	return true;
}

function load_theme_textdomain( $domain, $path = false ) {
	return true;
}

function get_locale() {
	$l = (string) __wprs_ctx( 'site.locale', '' );
	return '' === $l ? 'en_US' : $l;
}

function determine_locale() {
	return get_locale();
}

function get_user_locale( $user = 0 ) {
	return get_locale();
}

function is_rtl() {
	return (bool) __wprs_ctx( 'site.rtl', false );
}

function translate( $text, $domain = 'default' ) {
	return __( $text, $domain );
}

function _nx( $single, $plural, $number, $context, $domain = 'default' ) {
	return _n( $single, $plural, $number, $domain );
}

function _n_noop( $singular, $plural, $domain = null ) {
	return array( 'singular' => $singular, 'plural' => $plural, 'domain' => $domain );
}

function translate_nooped_plural( $nooped, $count, $domain = 'default' ) {
	return _n( $nooped['singular'], $nooped['plural'], $count, $domain );
}

function esc_attr_e( $text, $domain = 'default' ) {
	echo esc_attr( __( $text, $domain ) );
}

function esc_html_x( $text, $context, $domain = 'default' ) {
	return esc_html( _x( $text, $context, $domain ) );
}

function esc_attr_x( $text, $context, $domain = 'default' ) {
	return esc_attr( _x( $text, $context, $domain ) );
}

function _ex( $text, $context, $domain = 'default' ) {
	echo _x( $text, $context, $domain );
}
