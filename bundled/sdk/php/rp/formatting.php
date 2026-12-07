<?php
/*
 * Escaping, sanitizing, kses, and array and string helpers.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

function maybe_unserialize( $data ) {
	if ( is_string( $data ) && preg_match( '/^(a|O|s|i|d|b):|^N;$/', trim( $data ) ) ) {
		// Plain data only: no objects (unserialize must never create them from stored text).
		$v = @unserialize( trim( $data ), array( 'allowed_classes' => false ) );
		if ( false !== $v || 'b:0;' === trim( $data ) ) {
			return $v;
		}
	}
	return $data;
}

function maybe_serialize( $data ) {
	return ( is_array( $data ) || is_object( $data ) ) ? serialize( $data ) : $data;
}

function esc_html( $text ) {
	return htmlspecialchars( (string) $text, ENT_QUOTES, 'UTF-8' );
}

function esc_attr( $text ) {
	return esc_html( $text );
}

function esc_textarea( $text ) {
	return esc_html( $text );
}

function esc_url( $url ) {
	$url = trim( (string) $url );
	return preg_match( '#^(javascript|data|vbscript):#i', $url ) ? '' : esc_attr( $url );
}

function esc_url_raw( $url ) {
	return preg_match( '#^(javascript|data|vbscript):#i', trim( (string) $url ) ) ? '' : trim( (string) $url );
}

function esc_js( $text ) {
	return addslashes( (string) $text );
}

function absint( $n ) {
	return abs( (int) $n );
}

function sanitize_text_field( $str ) {
	return trim( preg_replace( '/[\r\n\t ]+/', ' ', strip_tags( (string) $str ) ) );
}

function sanitize_key( $key ) {
	return preg_replace( '/[^a-z0-9_\-]/', '', strtolower( (string) $key ) );
}

function sanitize_title( $title ) {
	$t = strtolower( trim( preg_replace( '/[^A-Za-z0-9]+/', '-', strip_tags( (string) $title ) ), '-' ) );
	return $t;
}

function sanitize_email( $email ) {
	return filter_var( $email, FILTER_SANITIZE_EMAIL );
}

function is_email( $email ) {
	return false !== filter_var( $email, FILTER_VALIDATE_EMAIL );
}

function wp_strip_all_tags( $text, $remove_breaks = false ) {
	$text = trim( strip_tags( preg_replace( '@<(script|style)[^>]*?>.*?</\\1>@si', '', (string) $text ) ) );
	return $remove_breaks ? preg_replace( '/[\r\n\t ]+/', ' ', $text ) : $text;
}

/** The core's sanitizer, the one post content goes through (no scripts, handlers or bad links). */
function wp_kses_post( $html ) {
	$html = (string) $html;
	if ( '' === $html || ! preg_match( '/[<&]/', $html ) ) {
		return $html;
	}
	$r = __wprs_host( array( 'op' => 'kses', 'html' => $html ) );
	return isset( $r['value'] ) ? (string) $r['value'] : esc_html( $html );
}

function wp_trim_words( $text, $num_words = 55, $more = null ) {
	$more  = null === $more ? '&hellip;' : $more;
	$words = preg_split( '/\s+/', wp_strip_all_tags( $text ), -1, PREG_SPLIT_NO_EMPTY );
	return count( $words ) > $num_words ? implode( ' ', array_slice( $words, 0, $num_words ) ) . $more : implode( ' ', $words );
}

function wpautop( $text ) {
	$paras = preg_split( '/\n\s*\n/', trim( (string) $text ) );
	return implode( "\n", array_map( function ( $p ) {
		return '<p>' . nl2br( trim( $p ) ) . '</p>';
	}, array_filter( $paras, 'strlen' ) ) );
}

function wp_json_encode( $data, $options = 0, $depth = 512 ) {
	return json_encode( $data, $options, $depth );
}

function wp_parse_args( $args, $defaults = array() ) {
	if ( is_object( $args ) ) {
		$args = get_object_vars( $args );
	} elseif ( ! is_array( $args ) ) {
		parse_str( (string) $args, $args );
	}
	return is_array( $defaults ) && $defaults ? array_merge( $defaults, $args ) : $args;
}

function wp_list_pluck( $list, $field, $index_key = null ) {
	$out = array();
	foreach ( (array) $list as $k => $item ) {
		$v = is_object( $item ) ? ( $item->$field ?? null ) : ( $item[ $field ] ?? null );
		if ( null === $index_key ) {
			$out[ $k ] = $v;
		} else {
			$out[ is_object( $item ) ? $item->$index_key : $item[ $index_key ] ] = $v;
		}
	}
	return $out;
}

function wp_list_filter( $list, $args = array(), $operator = 'AND' ) {
	return array_filter( (array) $list, function ( $item ) use ( $args, $operator ) {
		$matched = 0;
		foreach ( $args as $k => $v ) {
			$iv = is_object( $item ) ? ( $item->$k ?? null ) : ( $item[ $k ] ?? null );
			if ( $iv == $v ) {
				$matched++;
			}
		}
		$op = strtoupper( $operator );
		return 'AND' === $op ? $matched === count( $args ) : ( 'OR' === $op ? $matched > 0 : 0 === $matched );
	} );
}

function wp_array_slice_assoc( $array, $keys ) {
	return array_intersect_key( (array) $array, array_flip( (array) $keys ) );
}

function stripslashes_deep( $value ) {
	return map_deep( $value, function ( $v ) { return is_string( $v ) ? stripslashes( $v ) : $v; } );
}

function map_deep( $value, $callback ) {
	if ( is_array( $value ) ) {
		foreach ( $value as $k => $v ) {
			$value[ $k ] = map_deep( $v, $callback );
		}
		return $value;
	}
	return call_user_func( $callback, $value );
}

// RustPress never adds slashes to request data, so these are no-ops kept for ported code.
function wp_unslash( $value ) {
	return $value;
}

function wp_slash( $value ) {
	return $value;
}

function sanitize_textarea_field( $str ) {
	return trim( wp_strip_all_tags( (string) $str ) );
}

function sanitize_file_name( $name ) {
	$name = preg_replace( '/[^A-Za-z0-9._-]+/', '-', (string) $name );
	$name = trim( preg_replace( '/-+/', '-', $name ), '.-' );
	return '' === $name ? 'file' : $name;
}

function sanitize_hex_color( $color ) {
	return preg_match( '/^#([A-Fa-f0-9]{3}){1,2}$/', (string) $color ) ? (string) $color : null;
}

function wp_kses( $content, $allowed_html = array(), $allowed_protocols = array() ) {
	// The core's sanitizer for post content (scripts, handlers and bad URLs never survive); a
	// narrower $allowed_html list isn't applied on top.
	return wp_kses_post( $content );
}

function wp_kses_data( $content ) {
	return wp_kses_post( $content );
}
