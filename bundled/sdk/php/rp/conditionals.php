<?php
/*
 * The page being rendered: is_singular(), is_page(), get_the_ID()…
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/** The current front-end page: url, is.*, title, post, archive, search, paged (empty in admin/REST). */
function rp_query( $key = null, $default = null ) {
	return __wprs_ctx( null === $key ? 'query' : 'query.' . $key, $default );
}

function is_singular() { return (bool) rp_query( 'is.singular', false ); }

function is_single() { return (bool) rp_query( 'is.single', false ); }

function is_page() { return (bool) rp_query( 'is.page', false ); }

function is_home() { return (bool) rp_query( 'is.home', false ); }

function is_front_page() { return (bool) rp_query( 'is.front_page', false ); }

function is_archive() { return (bool) rp_query( 'is.archive', false ); }

function is_search() { return (bool) rp_query( 'is.search', false ); }

function is_404() { return (bool) rp_query( 'is.404', false ); }

function is_paged() { return (int) rp_query( 'paged', 1 ) > 1; }

/** The block editor's canvas, Theme Options or a signed-in preview: not a visit (don't count it). */
function is_preview() { return (bool) rp_query( 'is.preview', false ); }

function get_queried_object_id() { return (int) rp_query( 'post.id', 0 ); }

function get_the_ID() { return ! empty( $GLOBALS['post'] ) && is_object( $GLOBALS['post'] ) ? (int) $GLOBALS['post']->ID : get_queried_object_id(); }

function get_post_type() { return rp_query( 'post.type', false ); }

function wp_get_document_title() { return (string) rp_query( 'title', '' ); }

/** The canonical URL of the current page. */
function wp_get_canonical_url() { return (string) ( rp_query( 'post.url' ) ?: rp_query( 'url', '' ) ); }

function is_admin() {
	return (bool) __wprs_ctx( 'is_admin', false );
}

function is_ssl() {
	return ! empty( $_SERVER['HTTPS'] );
}

function wp_is_mobile() {
	return (bool) preg_match( '/Mobile|Android|Silk\/|Kindle|BlackBerry|Opera Mini|Opera Mobi/', (string) ( $_SERVER['HTTP_USER_AGENT'] ?? '' ) );
}
