<?php
/*
 * Comments: get_comments(), wp_insert_comment().
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/** get_comments( array( 'post_id', 'status' => 'approve', 'number', 'parent', 'order', 'type' ) ): every type unless 'type' is given, as in WordPress. */
function get_comments( $args = '' ) {
	$args = wp_parse_args( $args, array( 'number' => 50 ) );
	$q    = array( 'per_page' => min( 100, max( 1, (int) $args['number'] ) ) );
	$type = $args['type'] ?? '';
	$q['type'] = ( '' === $type || 'all' === $type ) ? 'any' : ( 'comments' === $type ? 'comment' : implode( ',', (array) $type ) );
	if ( ! empty( $args['post_id'] ) ) {
		$q['post'] = (int) $args['post_id'];
	}
	if ( isset( $args['parent'] ) ) {
		$q['parent'] = (int) $args['parent'];
	}
	if ( ! empty( $args['status'] ) && 'approve' !== $args['status'] ) {
		$q['status'] = 'hold' === $args['status'] ? 'hold' : $args['status'];
	}
	if ( ! empty( $args['order'] ) ) {
		$q['order'] = strtolower( (string) $args['order'] );
	}
	list( $st, $list ) = __wprs_rest( 'GET', '/wp/v2/comments?' . http_build_query( $q ) );
	if ( $st >= 300 ) {
		return array();
	}
	$out = array();
	foreach ( (array) $list as $c ) {
		$out[] = (object) array( 'comment_ID' => (string) $c['id'], 'comment_post_ID' => (string) ( $c['post'] ?? 0 ), 'comment_author' => (string) ( $c['author_name'] ?? '' ), 'comment_content' => wp_strip_all_tags( (string) ( $c['content']['rendered'] ?? '' ) ), 'comment_date' => str_replace( 'T', ' ', (string) ( $c['date'] ?? '' ) ), 'comment_parent' => (string) ( $c['parent'] ?? 0 ), 'user_id' => (string) ( $c['author'] ?? 0 ), 'comment_approved' => 'approved' === ( $c['status'] ?? '' ) ? '1' : '0', 'comment_type' => (string) ( $c['type'] ?? 'comment' ) );
	}
	if ( ! empty( $args['count'] ) ) {
		return count( $out );
	}
	return $out;
}

function get_comment( $comment = null ) {
	list( $st, $c ) = __wprs_rest( 'GET', '/wp/v2/comments/' . (int) ( is_object( $comment ) ? $comment->comment_ID : $comment ) );
	if ( 200 !== $st ) {
		return null;
	}
	return (object) array( 'comment_ID' => (string) $c['id'], 'comment_post_ID' => (string) $c['post'], 'comment_author' => (string) ( $c['author_name'] ?? '' ), 'comment_content' => wp_strip_all_tags( (string) ( $c['content']['rendered'] ?? '' ) ), 'comment_date' => str_replace( 'T', ' ', (string) $c['date'] ), 'comment_parent' => (string) $c['parent'], 'comment_type' => (string) ( $c['type'] ?? 'comment' ) );
}

function wp_insert_comment( $commentdata ) {
	$body = array( 'post' => (int) ( $commentdata['comment_post_ID'] ?? 0 ), 'content' => (string) ( $commentdata['comment_content'] ?? '' ), 'author_name' => (string) ( $commentdata['comment_author'] ?? '' ), 'author_email' => (string) ( $commentdata['comment_author_email'] ?? '' ), 'parent' => (int) ( $commentdata['comment_parent'] ?? 0 ) );
	if ( isset( $commentdata['comment_approved'] ) ) {
		$body['status'] = $commentdata['comment_approved'] ? 'approved' : 'hold';
	}
	if ( ! empty( $commentdata['comment_type'] ) ) {
		$body['type'] = (string) $commentdata['comment_type'];
	}
	if ( ! empty( $commentdata['comment_meta'] ) && is_array( $commentdata['comment_meta'] ) ) {
		$body['meta'] = $commentdata['comment_meta']; // registered keys: saved before the comment hooks fire
	}
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/comments', $body );
	if ( $st >= 300 || empty( $d['id'] ) ) {
		return false;
	}
	// Unregistered comment_meta keys: written after (WordPress takes any key).
	foreach ( (array) ( $commentdata['comment_meta'] ?? array() ) as $k => $v ) {
		update_comment_meta( (int) $d['id'], $k, $v );
	}
	return (int) $d['id'];
}
