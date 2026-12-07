<?php
/*
 * Template tags for the post being shown: the_title(), the_content(), the_post_thumbnail()…
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

function get_the_post_thumbnail_url( $post = null, $size = 'post-thumbnail' ) {
	$id = get_post_thumbnail_id( $post );
	if ( ! $id ) {
		return false;
	}
	$src = wp_get_attachment_image_src( $id, 'post-thumbnail' === $size ? 'large' : $size );
	return $src ? $src[0] : false;
}

function get_the_post_thumbnail( $post = null, $size = 'post-thumbnail', $attr = '' ) {
	$id = get_post_thumbnail_id( $post );
	return $id ? wp_get_attachment_image( $id, 'post-thumbnail' === $size ? 'large' : $size, false, $attr ) : '';
}

function the_post_thumbnail( $size = 'post-thumbnail', $attr = '' ) {
	echo get_the_post_thumbnail( null, $size, $attr );
}

function wp_reset_postdata() {
	$GLOBALS['post'] = null;
}

function wp_reset_query() {
	wp_reset_postdata();
}

function setup_postdata( $post ) {
	$GLOBALS['post'] = get_post( $post );
	return true;
}

function get_the_title( $post = 0 ) {
	$p = get_post( $post ?: null );
	return $p ? $p->post_title : '';
}

function the_title( $before = '', $after = '', $display = true ) {
	$t = $before . get_the_title() . $after;
	if ( $display ) {
		echo $t;
	}
	return $t;
}

function the_permalink( $post = 0 ) {
	echo esc_url( get_permalink( $post ) );
}

function get_the_excerpt( $post = null ) {
	$p = get_post( $post );
	return $p ? $p->post_excerpt : '';
}

function the_excerpt() {
	echo wpautop( esc_html( get_the_excerpt() ) );
}

function get_the_content( $more_link_text = null, $strip_teaser = false, $post = null ) {
	$p = get_post( $post );
	return $p ? $p->post_content : '';
}

function the_content( $more_link_text = null, $strip_teaser = false ) {
	echo apply_filters( 'the_content', get_the_content() );
}

function get_the_date( $format = '', $post = null ) {
	$p = get_post( $post );
	return $p ? date( $format ? $format : get_option( 'date_format' ), strtotime( $p->post_date ) ) : '';
}

function the_date( $format = '', $before = '', $after = '', $display = true ) {
	$d = $before . get_the_date( $format ) . $after;
	if ( $display ) {
		echo $d;
	}
	return $d;
}

function get_post_thumbnail_id( $post = null ) {
	$p = get_post( $post );
	return $p ? (int) ( $p->featured_media ?? 0 ) : 0;
}

function has_post_thumbnail( $post = null ) {
	return get_post_thumbnail_id( $post ) > 0;
}
