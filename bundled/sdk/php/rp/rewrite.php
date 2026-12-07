<?php
/*
 * Rewrite rules, endpoints and query vars.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/** add_rewrite_rule( '^events/([0-9]{4})/?$', 'index.php?post_type=event&event_year=$matches[1]', 'top' ). */
function add_rewrite_rule( $regex, $query, $after = 'bottom' ) {
	if ( is_array( $query ) ) {
		$query = 'index.php?' . http_build_query( $query );
	}
	$GLOBALS['__wprs']['rewrite_rules'][] = array( 'regex' => (string) $regex, 'query' => (string) $query, 'after' => 'top' === $after ? 'top' : 'bottom' );
}

/**
 * rp_add_link_rewrite( '/rpshop_attribute/brand/', '/brand/' ): links the core builds that start with
 * the first path start with the second, the new addresses answer and the old ones redirect (301).
 * Declared once; no filter call per link (use it instead of post_type_link / term_link filters).
 */
function rp_add_link_rewrite( $from, $to ) {
	$GLOBALS['__wprs']['link_rewrites'][] = array( 'from' => (string) $from, 'to' => (string) $to );
}

/** add_rewrite_tag( '%event_year%', '([0-9]{4})' ): a query variable (and the tag for permalink structures). */
function add_rewrite_tag( $tag, $regex, $query = '' ) {
	$GLOBALS['__wprs']['query_vars'][] = trim( (string) $tag, '%' );
}

/** /my-account/orders/ and /my-account/orders/5/ on the places named ( EP_ROOT | EP_PAGES… ); get_query_var( 'orders' ) is '' or '5'. */
function add_rewrite_endpoint( $name, $places = EP_PAGES, $query_var = true ) {
	$var = true === $query_var ? $name : ( $query_var ? (string) $query_var : $name );
	$GLOBALS['__wprs']['endpoints'][] = array( 'name' => (string) $name, 'query_var' => (string) $var, 'places' => (int) $places );
}

function flush_rewrite_rules( $hard = true ) {
	// Rules apply as soon as the plugin is active; there is nothing to flush.
}

/** A query variable of this request (the plugin's from rewrite rules or the address, or paged). */
function get_query_var( $var, $default = '' ) {
	$vars = (array) rp_query( 'vars', array() );
	// Set but empty ( /my-account/orders/ ) is '', as in WordPress; only unset gives the default.
	if ( array_key_exists( $var, $vars ) ) {
		return $vars[ $var ];
	}
	if ( 'paged' === $var || 'page' === $var ) {
		$p = (int) rp_query( 'paged', 0 );
		return $p > 1 ? $p : $default;
	}
	if ( 's' === $var ) {
		return (string) rp_query( 'search', $default );
	}
	return $default;
}

function set_query_var( $var, $value ) {
	$GLOBALS['__wprs']['__query_vars_set'][ $var ] = $value;
}
