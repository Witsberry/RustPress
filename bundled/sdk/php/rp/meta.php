<?php
/*
 * Post, user, term and comment meta: register_meta() and get_/update_/add_/delete_*_meta().
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/* Post meta with a type (string, integer, number, boolean, array, object); show_in_rest puts it in the REST API. */
function register_post_meta( $post_type, $meta_key, $args = array() ) {
	$GLOBALS['__wprs']['meta'][] = array(
		'post_type'    => $post_type ? $post_type : '*',
		'key'          => $meta_key,
		'type'         => (string) ( $args['type'] ?? 'string' ),
		'default'      => $args['default'] ?? null,
		'show_in_rest' => ! empty( $args['show_in_rest'] ),
		'description'  => (string) ( $args['description'] ?? '' ),
		'revisions'    => ! empty( $args['revisions_enabled'] ),
	);
	return true;
}

function register_meta( $object_type, $meta_key, $args = array() ) {
	if ( 'post' === $object_type ) {
		return register_post_meta( $args['object_subtype'] ?? '', $meta_key, $args );
	}
	// Comment meta: typed and in the comments REST API with show_in_rest (object_subtype: a comment
	// type such as 'review'). User and term meta: accepted (get_*_meta works); not in the REST API.
	$GLOBALS['__wprs']['meta'][] = array(
		'object'       => (string) $object_type,
		'post_type'    => 'comment' === $object_type && ! empty( $args['object_subtype'] ) ? (string) $args['object_subtype'] : '*',
		'key'          => $meta_key,
		'type'         => (string) ( $args['type'] ?? 'string' ),
		'default'      => $args['default'] ?? null,
		'show_in_rest' => ! empty( $args['show_in_rest'] ),
		'description'  => (string) ( $args['description'] ?? '' ),
	);
	return in_array( $object_type, array( 'user', 'term', 'comment' ), true );
}

function register_term_meta( $taxonomy, $meta_key, $args = array() ) {
	return register_meta( 'term', $meta_key, $args );
}

/*
 * Meta read during this call: an object's fields come in one core call and are kept until it ends
 * (as WordPress's meta cache). A key the bulk read doesn't include (core-private, or not allowed in
 * bulk) is read on its own, as before. Writes forget the object.
 */
function __wprs_meta_cache( $kind, $id, $key ) {
	$c   =& $GLOBALS['__wprs']['meta_cache'];
	$c   = is_array( $c ) ? $c : array();
	$obj = $kind . ':' . (int) $id;
	if ( ! array_key_exists( $obj, $c ) ) {
		if ( count( $c ) > 2000 ) {
			$c = array();
		}
		$op      = array( 'op' => "get_{$kind}_meta", "{$kind}_id" => (int) $id, 'key' => '' );
		$r       = __wprs_host( $op );
		$c[ $obj ] = ( is_array( $r ) && isset( $r['value'] ) && is_array( $r['value'] ) ) ? array( 'all' => $r['value'], 'one' => array() ) : array( 'all' => null, 'one' => array() );
	}
	if ( is_array( $c[ $obj ]['all'] ) && array_key_exists( $key, $c[ $obj ]['all'] ) ) {
		return array( 'value' => $c[ $obj ]['all'][ $key ] );
	}
	if ( ! array_key_exists( $key, $c[ $obj ]['one'] ) ) {
		$c[ $obj ]['one'][ $key ] = __wprs_host( array( 'op' => "get_{$kind}_meta", "{$kind}_id" => (int) $id, 'key' => (string) $key ) );
	}
	return $c[ $obj ]['one'][ $key ];
}

function __wprs_meta_forget( $kind, $id ) {
	unset( $GLOBALS['__wprs']['meta_cache'][ $kind . ':' . (int) $id ] );
}

/* Meta as WordPress keeps it: a key may hold several values ( add_*_meta, get_*_meta( $id, $key ) ). */
function __wprs_meta_str( $value ) {
	return is_scalar( $value ) || null === $value ? (string) $value : serialize( $value );
}

function __wprs_meta( $op, $id_field, $id, $key, $value = null, $extra = array() ) {
	if ( 0 !== strpos( $op, 'get_' ) ) {
		__wprs_meta_forget( substr( $id_field, 0, -3 ), $id );
	}
	$a = array_merge( array( 'op' => $op, $id_field => (int) $id, 'key' => (string) $key ), $extra );
	if ( null !== $value ) {
		$a['value'] = __wprs_meta_str( $value );
	}
	return __wprs_host( $a );
}

function __wprs_meta_get( $kind, $id, $key, $single ) {
	if ( ! $single ) {
		// Every value of the key (or of every key), oldest first.
		$r = __wprs_meta( "get_{$kind}_meta", "{$kind}_id", $id, $key, null, array( 'all' => true ) );
		$v = $r['value'] ?? array();
		if ( '' === (string) $key ) {
			return array_map( function ( $vals ) { return array_map( 'maybe_unserialize', (array) $vals ); }, (array) $v );
		}
		return array_map( 'maybe_unserialize', (array) $v );
	}
	$r = '' === (string) $key ? __wprs_meta( "get_{$kind}_meta", "{$kind}_id", $id, $key ) : __wprs_meta_cache( $kind, $id, (string) $key );
	$v = $r['value'] ?? null;
	if ( '' === (string) $key ) {
		return array_map( function ( $x ) { return array( maybe_unserialize( $x ) ); }, (array) $v );
	}
	return null === $v ? '' : maybe_unserialize( $v );
}

function __wprs_meta_update( $kind, $id, $key, $value, $prev ) {
	$extra = '' === $prev || null === $prev ? array() : array( 'prev' => __wprs_meta_str( $prev ) );
	return ! empty( __wprs_meta( "update_{$kind}_meta", "{$kind}_id", $id, $key, $value, $extra )['ok'] );
}

function __wprs_meta_add( $kind, $id, $key, $value, $unique ) {
	return ! empty( __wprs_meta( "add_{$kind}_meta", "{$kind}_id", $id, $key, $value, array( 'unique' => (bool) $unique ) )['ok'] );
}

function __wprs_meta_delete( $kind, $id, $key, $value ) {
	$extra = '' === $value || null === $value ? array() : array( 'value' => __wprs_meta_str( $value ) );
	return ! empty( __wprs_meta( "delete_{$kind}_meta", "{$kind}_id", $id, $key, null, $extra )['ok'] );
}

function get_post_meta( $post_id, $key = '', $single = false ) { return __wprs_meta_get( 'post', $post_id, $key, $single ); }

function update_post_meta( $post_id, $key, $value, $prev_value = '' ) { return __wprs_meta_update( 'post', $post_id, $key, $value, $prev_value ); }

function add_post_meta( $post_id, $key, $value, $unique = false ) { return __wprs_meta_add( 'post', $post_id, $key, $value, $unique ); }

function delete_post_meta( $post_id, $key, $value = '' ) { return __wprs_meta_delete( 'post', $post_id, $key, $value ); }

function get_user_meta( $user_id, $key = '', $single = false ) { return __wprs_meta_get( 'user', $user_id, $key, $single ); }

function update_user_meta( $user_id, $key, $value, $prev = '' ) { return __wprs_meta_update( 'user', $user_id, $key, $value, $prev ); }

function add_user_meta( $user_id, $key, $value, $unique = false ) { return __wprs_meta_add( 'user', $user_id, $key, $value, $unique ); }

function delete_user_meta( $user_id, $key, $value = '' ) { return __wprs_meta_delete( 'user', $user_id, $key, $value ); }

function get_term_meta( $term_id, $key = '', $single = false ) { return __wprs_meta_get( 'term', $term_id, $key, $single ); }

function update_term_meta( $term_id, $key, $value, $prev = '' ) { return __wprs_meta_update( 'term', $term_id, $key, $value, $prev ); }

function add_term_meta( $term_id, $key, $value, $unique = false ) { return __wprs_meta_add( 'term', $term_id, $key, $value, $unique ); }

function delete_term_meta( $term_id, $key, $value = '' ) { return __wprs_meta_delete( 'term', $term_id, $key, $value ); }

function get_comment_meta( $comment_id, $key = '', $single = false ) { return __wprs_meta_get( 'comment', $comment_id, $key, $single ); }

function update_comment_meta( $comment_id, $key, $value, $prev = '' ) { return __wprs_meta_update( 'comment', $comment_id, $key, $value, $prev ); }

function add_comment_meta( $comment_id, $key, $value, $unique = false ) { return __wprs_meta_add( 'comment', $comment_id, $key, $value, $unique ); }

function delete_comment_meta( $comment_id, $key, $value = '' ) { return __wprs_meta_delete( 'comment', $comment_id, $key, $value ); }
