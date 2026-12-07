<?php
/*
 * Posts: WP_Post, WP_Query, get_posts(), wp_insert_post(), revisions.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/* Revisions of a post, newest first, as WordPress: post objects keyed by ID (needs content:read). */
function wp_get_post_revisions( $post_id, $args = array() ) {
	$id  = (int) ( is_object( $post_id ) ? $post_id->ID : $post_id );
	$r   = __wprs_host( array( 'op' => 'revisions', 'id' => $id ) );
	$out = array();
	foreach ( (array) ( $r['revisions'] ?? array() ) as $rev ) {
		$out[ (int) $rev['id'] ] = (object) array(
			'ID'           => (int) $rev['id'],
			'post_author'  => (string) $rev['author'],
			'post_date'    => (string) $rev['date'],
			'post_title'   => (string) $rev['title'],
			'post_content' => (string) ( $rev['content'] ?? '' ),
			'post_excerpt' => (string) ( $rev['excerpt'] ?? '' ),
			'post_parent'  => $id,
			'post_type'    => 'revision',
			'post_status'  => 'inherit',
		);
	}
	if ( ! empty( $args['posts_per_page'] ) && (int) $args['posts_per_page'] > 0 ) {
		$out = array_slice( $out, 0, (int) $args['posts_per_page'], true );
	}
	return ! empty( $args['fields'] ) && 'ids' === $args['fields'] ? array_keys( $out ) : $out;
}

/* Put a revision back, with the meta registered with revisions_enabled (needs content:write). */
function wp_restore_post_revision( $revision_id, $fields = null ) {
	$r = __wprs_host( array( 'op' => 'restore_revision', 'id' => (int) $revision_id ) );
	return isset( $r['post_id'] ) ? (int) $r['post_id'] : null;
}

/** A post, the shape WordPress code expects (from WP_Query / get_posts / get_post). */
#[AllowDynamicProperties]
class WP_Post {
	public $ID = 0;
	public $post_author = 0;
	public $post_date = '';
	public $post_date_gmt = '';
	public $post_content = '';
	public $post_title = '';
	public $post_excerpt = '';
	public $post_status = 'publish';
	public $comment_status = 'open';
	public $post_password = '';
	public $post_name = '';
	public $post_modified = '';
	public $post_parent = 0;
	public $guid = '';
	public $menu_order = 0;
	public $post_type = 'post';
	public $comment_count = 0;
	public $filter = 'raw';
	public function __construct( $data = array() ) {
		foreach ( (array) $data as $k => $v ) {
			$this->$k = $v;
		}
	}
	public function to_array() {
		return get_object_vars( $this );
	}
}

/** A post from the core's query reply. */
function __wprs_query_post( $p ) {
	$post = new WP_Post( array(
		'ID'            => (int) ( $p['id'] ?? 0 ),
		'post_author'   => (int) ( $p['author'] ?? 0 ),
		'post_date'     => str_replace( 'T', ' ', (string) ( $p['date'] ?? '' ) ),
		'post_date_gmt' => str_replace( 'T', ' ', (string) ( $p['date'] ?? '' ) ),
		'post_content'  => (string) ( $p['content'] ?? '' ),
		'post_title'    => (string) ( $p['title'] ?? '' ),
		'post_excerpt'  => (string) ( $p['excerpt'] ?? '' ),
		'post_status'   => (string) ( $p['status'] ?? 'publish' ),
		'post_name'     => (string) ( $p['slug'] ?? '' ),
		'post_modified' => str_replace( 'T', ' ', (string) ( $p['modified'] ?? '' ) ),
		'post_parent'   => (int) ( $p['parent'] ?? 0 ),
		'guid'          => (string) ( $p['url'] ?? '' ),
		'menu_order'    => (int) ( $p['menu_order'] ?? 0 ),
		'post_type'     => (string) ( $p['type'] ?? 'post' ),
	) );
	$post->featured_media = (int) ( $p['featured_media'] ?? 0 );
	if ( isset( $p['meta'] ) ) {
		$post->meta = (array) $p['meta'];
	}
	return $post;
}

/** Posts kept from queries by ID, so get_post() inside a loop doesn't ask again. */
$GLOBALS['__wprs_posts'] = array();

/**
 * WP_Query: post_type, post_status, posts_per_page, paged, offset, orderby (date, title,
 * menu_order, meta_value, meta_value_num, post__in, rand…), order, meta_key/meta_value,
 * meta_query (nested, compare =, !=, >, >=, <, <=, LIKE, IN, BETWEEN, EXISTS… type NUMERIC/DATE),
 * tax_query (field term_id/slug/name, operator IN/NOT IN/AND/EXISTS), s, author, post_parent,
 * post__in, post__not_in, cat, category_name, tag, fields => 'ids'. Published posts of public
 * types need no permission; drafts and private types need content:read.
 */
class WP_Query {
	public $query = array();
	public $query_vars = array();
	public $posts = array();
	public $post_count = 0;
	public $found_posts = 0;
	public $max_num_pages = 0;
	public $current_post = -1;
	public $in_the_loop = false;
	public $post = null;
	public function __construct( $query = '' ) {
		if ( ! empty( $query ) ) {
			$this->query( $query );
		}
	}
	public function query( $query ) {
		$this->query      = wp_parse_args( $query );
		$this->query_vars = $this->query;
		return $this->get_posts();
	}
	public function get( $key, $default = '' ) {
		return $this->query_vars[ $key ] ?? $default;
	}
	public function set( $key, $value ) {
		$this->query_vars[ $key ] = $value;
	}
	public function get_posts() {
		$ids = 'ids' === ( $this->query_vars['fields'] ?? '' );
		$r   = __wprs_host( array( 'op' => 'query_posts', 'args' => $this->query_vars, 'fields' => $ids ? 'ids' : '', 'content' => true, 'meta_keys' => (array) ( $this->query_vars['rp_meta_keys'] ?? array() ) ) );
		if ( ! is_array( $r ) || isset( $r['error'] ) ) {
			error_log_rs( (string) ( $r['error'] ?? 'WP_Query: the query failed' ) );
			$r = array();
		}
		$list = (array) ( $r['posts'] ?? array() );
		if ( $ids ) {
			$this->posts = array_map( 'intval', $list );
		} else {
			$this->posts = array_map( '__wprs_query_post', $list );
			foreach ( $this->posts as $p ) {
				$GLOBALS['__wprs_posts'][ $p->ID ] = $p;
			}
		}
		$this->post_count    = count( $this->posts );
		$this->found_posts   = (int) ( $r['found_posts'] ?? 0 );
		$this->max_num_pages = (int) ( $r['max_num_pages'] ?? 0 );
		$this->current_post  = -1;
		$this->post          = $this->posts[0] ?? null;
		return $this->posts;
	}
	public function have_posts() {
		if ( $this->current_post + 1 < $this->post_count ) {
			return true;
		}
		if ( $this->in_the_loop && $this->post_count > 0 ) {
			$this->in_the_loop = false;
			$this->rewind_posts();
		}
		return false;
	}
	public function the_post() {
		$this->in_the_loop = true;
		$this->current_post++;
		$this->post      = $this->posts[ $this->current_post ];
		$GLOBALS['post'] = $this->post;
	}
	public function next_post() {
		$this->current_post++;
		$this->post = $this->posts[ $this->current_post ] ?? null;
		return $this->post;
	}
	public function rewind_posts() {
		$this->current_post = -1;
		$this->post         = $this->posts[0] ?? null;
	}
	public function reset_postdata() {
		wp_reset_postdata();
	}
}

function get_posts( $args = array() ) {
	$args = wp_parse_args( $args, array( 'numberposts' => 5, 'post_type' => 'post', 'orderby' => 'date', 'order' => 'DESC' ) );
	if ( ! isset( $args['posts_per_page'] ) ) {
		$args['posts_per_page'] = $args['numberposts'];
	}
	if ( ! empty( $args['include'] ) ) {
		$args['post__in'] = wp_parse_id_list( $args['include'] );
	}
	if ( ! empty( $args['exclude'] ) ) {
		$args['post__not_in'] = wp_parse_id_list( $args['exclude'] );
	}
	if ( isset( $args['category'] ) && $args['category'] ) {
		$args['cat'] = (int) $args['category'];
	}
	$q = new WP_Query( $args );
	return $q->posts;
}

function wp_parse_id_list( $list ) {
	$list = is_array( $list ) ? $list : preg_split( '/[\s,]+/', (string) $list );
	return array_values( array_unique( array_filter( array_map( 'absint', $list ) ) ) );
}

/** One post by ID (any public type; drafts and private types need content:read), or a WP_Post. */
function get_post( $post = null, $output = 'OBJECT' ) {
	if ( $post instanceof WP_Post ) {
		$p = $post;
	} elseif ( null === $post || 0 === $post ) {
		$p = $GLOBALS['post'] ?? null;
		if ( ! $p && get_queried_object_id() ) {
			$p = get_post( get_queried_object_id() );
		}
	} else {
		$id = (int) $post;
		$p  = $GLOBALS['__wprs_posts'][ $id ] ?? null;
		if ( ! $p && $id > 0 ) {
			$r = __wprs_host( array( 'op' => 'query_posts', 'args' => array( 'p' => $id, 'post_type' => 'any', 'post_status' => 'any', 'posts_per_page' => 1 ), 'content' => true ) );
			if ( empty( $r['posts'] ) ) {
				$r = __wprs_host( array( 'op' => 'query_posts', 'args' => array( 'p' => $id, 'post_type' => 'any', 'posts_per_page' => 1 ), 'content' => true ) );
			}
			$p = empty( $r['posts'][0] ) ? null : __wprs_query_post( $r['posts'][0] );
			if ( $p ) {
				$GLOBALS['__wprs_posts'][ $id ] = $p;
			}
		}
	}
	if ( $p && 'ARRAY_A' === $output ) {
		return $p->to_array();
	}
	return $p;
}

function get_post_field( $field, $post = null, $context = 'display' ) {
	$p = get_post( $post );
	return $p ? ( $p->$field ?? '' ) : '';
}

function get_post_status( $post = null ) {
	$p = get_post( $post );
	return $p ? $p->post_status : false;
}

function get_page_by_path( $page_path, $output = 'OBJECT', $post_type = 'page' ) {
	$posts = get_posts( array( 'name' => basename( trim( (string) $page_path, '/' ) ), 'post_type' => $post_type, 'posts_per_page' => 1 ) );
	return $posts[0] ?? null;
}

// Writing content goes through the site's REST API with this plugin's permissions (content:write
// to change posts, terms and comments; users to change users). Errors come back as WP_Error.

/** A REST call that returns [status, data]. */
function __wprs_rest( $method, $path, $body = null ) {
	$r = __wprs_host( array( 'op' => 'rest', 'method' => $method, 'path' => $path, 'body' => $body ) );
	return array( (int) ( $r['status'] ?? 500 ), $r['data'] ?? null );
}

function __wprs_rest_error( $status, $data, $code = 'rest_error' ) {
	return new WP_Error( is_array( $data ) && isset( $data['code'] ) ? $data['code'] : $code, is_array( $data ) && isset( $data['message'] ) ? $data['message'] : 'The request failed (' . $status . ').', array( 'status' => $status ) );
}

/** The REST collection of a content type (posts, pages, media, or its rest_base). */
function __wprs_rest_base( $type ) {
	$map = array( 'post' => 'posts', 'page' => 'pages', 'attachment' => 'media' );
	if ( isset( $map[ $type ] ) ) {
		return $map[ $type ];
	}
	static $cache = array();
	if ( ! isset( $cache[ $type ] ) ) {
		list( $st, $d ) = __wprs_rest( 'GET', '/wp/v2/types/' . rawurlencode( $type ) );
		$cache[ $type ] = ( 200 === $st && ! empty( $d['rest_base'] ) ) ? $d['rest_base'] : $type;
	}
	return $cache[ $type ];
}

function __wprs_post_body( $postarr ) {
	$keys = array( 'post_title' => 'title', 'post_content' => 'content', 'post_excerpt' => 'excerpt', 'post_status' => 'status', 'post_name' => 'slug', 'post_author' => 'author', 'post_parent' => 'parent', 'menu_order' => 'menu_order', 'post_password' => 'password', 'comment_status' => 'comment_status', 'ping_status' => 'ping_status', 'post_date' => 'date', 'post_date_gmt' => 'date_gmt' );
	$body = array();
	foreach ( $keys as $wp => $rest ) {
		if ( array_key_exists( $wp, $postarr ) ) {
			$body[ $rest ] = $postarr[ $wp ];
		}
	}
	if ( isset( $body['date'] ) ) {
		$body['date'] = str_replace( ' ', 'T', (string) $body['date'] );
	}
	if ( ! empty( $postarr['meta_input'] ) && is_array( $postarr['meta_input'] ) ) {
		$body['meta'] = $postarr['meta_input'];
	}
	if ( ! empty( $postarr['post_category'] ) ) {
		$body['categories'] = array_map( 'intval', (array) $postarr['post_category'] );
	}
	if ( ! empty( $postarr['tags_input'] ) ) {
		$body['tags'] = array_map( 'intval', array_filter( (array) $postarr['tags_input'], 'is_numeric' ) );
	}
	if ( isset( $postarr['_thumbnail_id'] ) ) {
		$body['featured_media'] = (int) $postarr['_thumbnail_id'];
	}
	return $body;
}

/** wp_insert_post(): the new post's ID, or 0 / WP_Error ($wp_error). */
function wp_insert_post( $postarr, $wp_error = false, $fire_after_hooks = true ) {
	$postarr = is_object( $postarr ) ? get_object_vars( $postarr ) : (array) $postarr;
	if ( ! empty( $postarr['ID'] ) ) {
		return wp_update_post( $postarr, $wp_error );
	}
	$type = $postarr['post_type'] ?? 'post';
	$body = __wprs_post_body( $postarr );
	if ( ! isset( $body['status'] ) ) {
		$body['status'] = 'draft';
	}
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_rest_base( $type ), $body );
	if ( $st >= 300 || empty( $d['id'] ) ) {
		return $wp_error ? __wprs_rest_error( $st, $d, 'db_insert_error' ) : 0;
	}
	$id = (int) $d['id'];
	// Meta the REST API doesn't show (keys not registered for it).
	foreach ( (array) ( $postarr['meta_input'] ?? array() ) as $k => $v ) {
		if ( ! isset( $d['meta'][ $k ] ) ) {
			update_post_meta( $id, $k, $v );
		}
	}
	foreach ( (array) ( $postarr['tax_input'] ?? array() ) as $tax => $terms ) {
		wp_set_object_terms( $id, $terms, $tax );
	}
	unset( $GLOBALS['__wprs_posts'][ $id ] );
	return $id;
}

function wp_update_post( $postarr = array(), $wp_error = false, $fire_after_hooks = true ) {
	$postarr = is_object( $postarr ) ? get_object_vars( $postarr ) : (array) $postarr;
	$id      = (int) ( $postarr['ID'] ?? 0 );
	$current = $id ? get_post( $id ) : null;
	if ( ! $current ) {
		return $wp_error ? new WP_Error( 'invalid_post', 'Invalid post ID.' ) : 0;
	}
	list( $st, $d ) = __wprs_rest( 'POST', '/wp/v2/' . __wprs_rest_base( $current->post_type ) . '/' . $id, __wprs_post_body( $postarr ) );
	if ( $st >= 300 ) {
		return $wp_error ? __wprs_rest_error( $st, $d, 'db_update_error' ) : 0;
	}
	foreach ( (array) ( $postarr['meta_input'] ?? array() ) as $k => $v ) {
		if ( ! isset( $d['meta'][ $k ] ) ) {
			update_post_meta( $id, $k, $v );
		}
	}
	foreach ( (array) ( $postarr['tax_input'] ?? array() ) as $tax => $terms ) {
		wp_set_object_terms( $id, $terms, $tax );
	}
	unset( $GLOBALS['__wprs_posts'][ $id ] );
	return $id;
}

function wp_delete_post( $postid = 0, $force_delete = false ) {
	$p = get_post( $postid );
	if ( ! $p ) {
		return false;
	}
	list( $st ) = __wprs_rest( 'DELETE', '/wp/v2/' . __wprs_rest_base( $p->post_type ) . '/' . (int) $p->ID . ( $force_delete ? '?force=true' : '' ) );
	unset( $GLOBALS['__wprs_posts'][ $p->ID ] );
	return $st < 300 ? $p : false;
}

function wp_trash_post( $post_id = 0 ) {
	return wp_delete_post( $post_id, false );
}

function wp_count_posts( $type = 'post', $perm = '' ) {
	$counts = array( 'publish' => 0, 'draft' => 0, 'pending' => 0, 'private' => 0, 'future' => 0, 'trash' => 0 );
	foreach ( array_keys( $counts ) as $status ) {
		$q = new WP_Query( array( 'post_type' => $type, 'post_status' => $status, 'posts_per_page' => 1, 'fields' => 'ids' ) );
		$counts[ $status ] = $q->found_posts;
	}
	return (object) $counts;
}

function get_edit_post_link( $post = 0, $context = 'display' ) {
	$p = get_post( $post ?: null );
	return $p ? admin_url( 'post.php?post=' . (int) $p->ID . '&action=edit' ) : '';
}

function set_post_thumbnail( $post, $thumbnail_id ) {
	$p = get_post( $post );
	return $p ? (bool) wp_update_post( array( 'ID' => $p->ID, '_thumbnail_id' => (int) $thumbnail_id ) ) : false;
}

function __wprs_post_object( $p ) {
	return (object) array(
		'ID'           => $p['id'] ?? 0,
		'post_title'   => $p['title']['rendered'] ?? '',
		'post_content' => $p['content']['raw'] ?? ( $p['content']['rendered'] ?? '' ),
		'post_excerpt' => $p['excerpt']['rendered'] ?? '',
		'post_name'    => $p['slug'] ?? '',
		'post_type'    => $p['type'] ?? 'post',
		'post_status'  => $p['status'] ?? 'publish',
		'post_date'    => str_replace( 'T', ' ', $p['date'] ?? '' ),
		'guid'         => $p['link'] ?? '',
	);
}

function get_permalink( $post = 0 ) {
	$p = is_object( $post ) ? $post : get_post( $post );
	return $p ? $p->guid : '';
}
