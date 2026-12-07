<?php
/*
 * Taxonomy terms: WP_Term, get_terms(), wp_set_object_terms()…
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/** A term, the shape WordPress code expects. */
#[AllowDynamicProperties]
class WP_Term {
	public $term_id = 0;
	public $name = '';
	public $slug = '';
	public $term_group = 0;
	public $term_taxonomy_id = 0;
	public $taxonomy = '';
	public $description = '';
	public $parent = 0;
	public $count = 0;
	public $filter = 'raw';
	public function __construct( $d = array() ) {
		foreach ( (array) $d as $k => $v ) {
			$this->$k = $v;
		}
	}
}

function __wprs_tax_base( $taxonomy ) {
	$map = array( 'category' => 'categories', 'post_tag' => 'tags' );
	if ( isset( $map[ $taxonomy ] ) ) {
		return $map[ $taxonomy ];
	}
	static $cache = array();
	if ( ! isset( $cache[ $taxonomy ] ) ) {
		list( $st, $d ) = __wprs_rest( 'GET', '/wp/v2/taxonomies/' . rawurlencode( $taxonomy ) );
		$cache[ $taxonomy ] = ( 200 === $st && ! empty( $d['rest_base'] ) ) ? $d['rest_base'] : $taxonomy;
	}
	return $cache[ $taxonomy ];
}

function __wprs_term( $t, $taxonomy ) {
	return new WP_Term( array( 'term_id' => (int) $t['id'], 'term_taxonomy_id' => (int) $t['id'], 'name' => (string) $t['name'], 'slug' => (string) $t['slug'], 'taxonomy' => (string) ( $t['taxonomy'] ?? $taxonomy ), 'description' => (string) ( $t['description'] ?? '' ), 'parent' => (int) ( $t['parent'] ?? 0 ), 'count' => (int) ( $t['count'] ?? 0 ) ) );
}

/** get_terms( array( 'taxonomy' => 'product_cat', 'hide_empty' => false, 'parent' => 0, 'search', 'slug', 'include', 'number', 'orderby', 'order', 'fields' ) ). */
function get_terms( $args = array(), $deprecated = '' ) {
	if ( is_string( $args ) && '' !== $args && ! str_contains( $args, '=' ) ) {
		$args = wp_parse_args( $deprecated, array( 'taxonomy' => $args ) );
	}
	$args = wp_parse_args( $args, array( 'taxonomy' => 'category', 'hide_empty' => true, 'number' => 100 ) );
	$out  = array();
	foreach ( (array) $args['taxonomy'] as $tax ) {
		$q = array( 'per_page' => min( 100, max( 1, (int) ( $args['number'] ?: 100 ) ) ), 'hide_empty' => $args['hide_empty'] ? 'true' : 'false' );
		foreach ( array( 'search', 'parent', 'orderby', 'order', 'post' ) as $k ) {
			if ( isset( $args[ $k ] ) && '' !== $args[ $k ] ) {
				$q[ $k ] = $args[ $k ];
			}
		}
		if ( ! empty( $args['slug'] ) ) {
			$q['slug'] = implode( ',', (array) $args['slug'] );
		}
		if ( ! empty( $args['include'] ) ) {
			$q['include'] = implode( ',', wp_parse_id_list( $args['include'] ) );
		}
		if ( ! empty( $args['object_ids'] ) ) {
			$q['post'] = (int) ( (array) $args['object_ids'] )[0];
		}
		list( $st, $list ) = __wprs_rest( 'GET', '/wp/v2/' . __wprs_tax_base( $tax ) . '?' . http_build_query( $q ) );
		if ( $st >= 300 ) {
			return __wprs_rest_error( $st, $list, 'invalid_taxonomy' );
		}
		foreach ( (array) $list as $t ) {
			$out[] = __wprs_term( $t, $tax );
		}
	}
	$fields = $args['fields'] ?? 'all';
	if ( 'ids' === $fields ) {
		return wp_list_pluck( $out, 'term_id' );
	}
	if ( 'names' === $fields ) {
		return wp_list_pluck( $out, 'name' );
	}
	if ( 'id=>name' === $fields ) {
		return wp_list_pluck( $out, 'name', 'term_id' );
	}
	return $out;
}

function get_term( $term, $taxonomy = '', $output = 'OBJECT' ) {
	if ( $term instanceof WP_Term ) {
		return $term;
	}
	$taxonomy = $taxonomy ? $taxonomy : 'category';
	list( $st, $t ) = __wprs_rest( 'GET', '/wp/v2/' . __wprs_tax_base( $taxonomy ) . '/' . (int) $term );
	return ( 200 === $st && ! empty( $t['id'] ) ) ? __wprs_term( $t, $taxonomy ) : null;
}

function get_term_by( $field, $value, $taxonomy = '', $output = 'OBJECT' ) {
	if ( 'id' === $field || 'term_id' === $field ) {
		return get_term( (int) $value, $taxonomy ) ?: false;
	}
	$args = array( 'taxonomy' => $taxonomy, 'hide_empty' => false, 'number' => 100 );
	if ( 'slug' === $field ) {
		$args['slug'] = $value;
	} else {
		$args['search'] = $value;
	}
	foreach ( (array) get_terms( $args ) as $t ) {
		if ( ( 'slug' === $field && $t->slug === $value ) || ( 'name' === $field && 0 === strcasecmp( $t->name, (string) $value ) ) ) {
			return $t;
		}
	}
	return false;
}

function term_exists( $term, $taxonomy = '', $parent = null ) {
	$t = is_numeric( $term ) ? get_term( (int) $term, $taxonomy ) : ( get_term_by( 'slug', sanitize_title( $term ), $taxonomy ) ?: get_term_by( 'name', $term, $taxonomy ) );
	return $t ? array( 'term_id' => $t->term_id, 'term_taxonomy_id' => $t->term_taxonomy_id ) : null;
}

function wp_insert_term( $term, $taxonomy, $args = array() ) {
	$body = array( 'name' => (string) $term );
	foreach ( array( 'slug', 'description', 'parent' ) as $k ) {
		if ( isset( $args[ $k ] ) ) {
			$body[ $k ] = $args[ $k ];
		}
	}
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_tax_base( $taxonomy ), $body );
	if ( $st >= 300 || empty( $d['id'] ) ) {
		return __wprs_rest_error( $st, $d, 'term_exists' );
	}
	return array( 'term_id' => (int) $d['id'], 'term_taxonomy_id' => (int) $d['id'] );
}

function wp_update_term( $term_id, $taxonomy, $args = array() ) {
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_tax_base( $taxonomy ) . '/' . (int) $term_id, array_intersect_key( (array) $args, array_flip( array( 'name', 'slug', 'description', 'parent' ) ) ) );
	return $st >= 300 ? __wprs_rest_error( $st, $d ) : array( 'term_id' => (int) $term_id, 'term_taxonomy_id' => (int) $term_id );
}

function wp_delete_term( $term, $taxonomy, $args = array() ) {
	list( $st ) = __wprs_rest( 'DELETE', '/wp/v2/' . __wprs_tax_base( $taxonomy ) . '/' . (int) $term . '?force=true' );
	return $st < 300;
}

/** The terms of a post. */
function wp_get_post_terms( $post_id = 0, $taxonomy = 'post_tag', $args = array() ) {
	$terms = get_terms( array_merge( (array) $args, array( 'taxonomy' => $taxonomy, 'hide_empty' => false, 'object_ids' => (int) $post_id, 'post' => (int) $post_id ) ) );
	return $terms;
}

function wp_get_object_terms( $object_ids, $taxonomies, $args = array() ) {
	$out = array();
	foreach ( (array) $object_ids as $id ) {
		foreach ( (array) $taxonomies as $tax ) {
			$out = array_merge( $out, (array) wp_get_post_terms( $id, $tax, $args ) );
		}
	}
	return $out;
}

function get_the_terms( $post, $taxonomy ) {
	$p = get_post( $post );
	if ( ! $p ) {
		return false;
	}
	$terms = wp_get_post_terms( $p->ID, $taxonomy );
	return $terms ? $terms : false;
}

function get_the_category( $post_id = false ) {
	return (array) get_the_terms( $post_id ? $post_id : null, 'category' );
}

function get_the_tags( $post_id = 0 ) {
	return get_the_terms( $post_id ? $post_id : null, 'post_tag' );
}

function get_categories( $args = '' ) {
	return get_terms( array_merge( array( 'taxonomy' => 'category' ), wp_parse_args( $args ) ) );
}

function get_tags( $args = '' ) {
	return get_terms( array_merge( array( 'taxonomy' => 'post_tag' ), wp_parse_args( $args ) ) );
}

function has_term( $term = '', $taxonomy = '', $post = null ) {
	$terms = get_the_terms( $post, $taxonomy );
	if ( ! $terms ) {
		return false;
	}
	if ( '' === $term || array() === $term ) {
		return true;
	}
	foreach ( (array) $term as $t ) {
		foreach ( $terms as $x ) {
			if ( (string) $t === (string) $x->term_id || $t === $x->slug || $t === $x->name ) {
				return true;
			}
		}
	}
	return false;
}

function has_category( $category = '', $post = null ) {
	return has_term( $category, 'category', $post );
}

function has_tag( $tag = '', $post = null ) {
	return has_term( $tag, 'post_tag', $post );
}

function get_term_link( $term, $taxonomy = '' ) {
	list( $st, $t ) = __wprs_rest( 'GET', '/wp/v2/' . __wprs_tax_base( $taxonomy ?: ( is_object( $term ) ? $term->taxonomy : 'category' ) ) . '/' . (int) ( is_object( $term ) ? $term->term_id : $term ) );
	return ( 200 === $st && ! empty( $t['link'] ) ) ? $t['link'] : new WP_Error( 'invalid_term', 'Empty Term.' );
}

/** Set a post's terms (IDs, slugs or names; new names are created). $append keeps the old ones. */
function wp_set_object_terms( $object_id, $terms, $taxonomy, $append = false ) {
	$p = get_post( $object_id );
	if ( ! $p ) {
		return new WP_Error( 'invalid_post', 'Invalid post ID.' );
	}
	$ids = array();
	foreach ( (array) $terms as $t ) {
		if ( is_int( $t ) || ( is_string( $t ) && ctype_digit( $t ) ) ) {
			$ids[] = (int) $t;
			continue;
		}
		$found = get_term_by( 'slug', sanitize_title( $t ), $taxonomy ) ?: get_term_by( 'name', $t, $taxonomy );
		if ( $found ) {
			$ids[] = $found->term_id;
		} else {
			$new = wp_insert_term( $t, $taxonomy );
			if ( ! is_wp_error( $new ) ) {
				$ids[] = $new['term_id'];
			}
		}
	}
	if ( $append ) {
		$ids = array_merge( wp_list_pluck( (array) wp_get_post_terms( $p->ID, $taxonomy ), 'term_id' ), $ids );
	}
	$ids = array_values( array_unique( array_map( 'intval', $ids ) ) );
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_rest_base( $p->post_type ) . '/' . (int) $p->ID, array( __wprs_tax_base( $taxonomy ) => $ids ) );
	return $st >= 300 ? __wprs_rest_error( $st, $d ) : $ids;
}

function wp_set_post_terms( $post_id = 0, $terms = '', $taxonomy = 'post_tag', $append = false ) {
	$terms = is_string( $terms ) ? array_filter( array_map( 'trim', explode( ',', $terms ) ) ) : $terms;
	return wp_set_object_terms( $post_id, $terms, $taxonomy, $append );
}

function wp_set_post_categories( $post_id = 0, $post_categories = array(), $append = false ) {
	return wp_set_object_terms( $post_id, array_map( 'intval', (array) $post_categories ), 'category', $append );
}
