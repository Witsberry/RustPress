<?php
/*
 * What a plugin adds to the site: shortcodes, REST routes, post types, taxonomies, blocks, pages, AI tools.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

function add_shortcode( $tag, $callback ) {
	$GLOBALS['__wprs']['shortcodes'][ $tag ] = $callback;
}

function shortcode_atts( $pairs, $atts, $shortcode = '' ) {
	$atts = (array) $atts;
	$out  = array();
	foreach ( $pairs as $name => $default ) {
		$out[ $name ] = array_key_exists( $name, $atts ) ? $atts[ $name ] : $default;
	}
	return $out;
}

function register_rest_route( $namespace, $route, $args = array(), $override = false ) {
	$list = isset( $args['callback'] ) ? array( $args ) : $args;
	foreach ( $list as $a ) {
		$methods = $a['methods'] ?? 'GET';
		if ( is_string( $methods ) ) {
			$methods = array_map( 'trim', explode( ',', $methods ) );
		}
		$GLOBALS['__wprs']['routes'][] = array(
			'namespace' => trim( $namespace, '/' ),
			'route'     => '/' . ltrim( $route, '/' ),
			'methods'   => array_map( 'strtoupper', $methods ),
			'callback'  => $a['callback'] ?? null,
			'permission_callback' => $a['permission_callback'] ?? null,
			'csrf'      => ( $a['csrf'] ?? true ) !== false,
		);
	}
	return true;
}

function register_post_type( $name, $args = array() ) {
	$labels = $args['labels'] ?? array();
	$GLOBALS['__wprs']['post_types'][] = array(
		'name'         => $name,
		'label'        => $args['label'] ?? ( $labels['name'] ?? ucfirst( $name ) . 's' ),
		'singular'     => $labels['singular_name'] ?? ucfirst( $name ),
		'public'       => (bool) ( $args['public'] ?? false ),
		'hierarchical' => (bool) ( $args['hierarchical'] ?? false ),
		'show_ui'      => (bool) ( $args['show_ui'] ?? ( $args['public'] ?? false ) ),
		'show_in_rest' => isset( $args['show_in_rest'] ) ? (bool) $args['show_in_rest'] : null,
		'rest_base'    => $args['rest_base'] ?? $name,
		'supports'     => $args['supports'] ?? array( 'title', 'editor' ),
		'taxonomies'   => $args['taxonomies'] ?? array(),
		// true, false or the archive's own address ('shop'); unset: an archive at the type's base.
		'has_archive'  => isset( $args['has_archive'] ) ? ( is_string( $args['has_archive'] ) ? $args['has_archive'] : (bool) $args['has_archive'] ) : null,
		'publicly_queryable'  => isset( $args['publicly_queryable'] ) ? (bool) $args['publicly_queryable'] : null,
		'exclude_from_search' => isset( $args['exclude_from_search'] ) ? (bool) $args['exclude_from_search'] : null,
		'query_var'    => false === ( $args['query_var'] ?? null ) ? false : null,
		'rewrite'      => false === ( $args['rewrite'] ?? null ) ? false : null,
		'rewrite_slug' => is_array( $args['rewrite'] ?? null ) ? ( $args['rewrite']['slug'] ?? $name ) : $name,
		'menu_icon'    => $args['menu_icon'] ?? '',
		'show_in_menu' => isset( $args['show_in_menu'] ) ? ( is_string( $args['show_in_menu'] ) ? $args['show_in_menu'] : (bool) $args['show_in_menu'] ) : null,
		'menu_position' => isset( $args['menu_position'] ) ? (float) $args['menu_position'] : null,
		// 'product' or array( 'product', 'products' ): edit_products, publish_products…
		'capability_type' => is_array( $args['capability_type'] ?? null ) ? array_map( 'strval', array_values( $args['capability_type'] ) ) : (string) ( $args['capability_type'] ?? '' ),
		'capabilities' => (object) array_map( 'strval', (array) ( $args['capabilities'] ?? array() ) ),
	);
	return (object) array( 'name' => $name );
}

/* A template in the editor's Template list, from your templates/ folder (pages unless $post_types says otherwise). Extend "rp/canvas.html" for a page without the theme's header and footer. */
function rp_register_page_template( $file, $label = '', $post_types = array() ) {
	$GLOBALS['__wprs']['page_templates'][] = array( 'file' => (string) $file, 'label' => (string) $label, 'post_types' => array_values( (array) $post_types ) );
}

/* A status for your types (never public: like drafts); names <plugin>_… or wc-…, at most 20 characters. */
function register_post_status( $name, $args = array() ) {
	$GLOBALS['__wprs']['post_statuses'][] = array(
		'name'                   => $name,
		'label'                  => (string) ( $args['label'] ?? $name ),
		'post_types'             => array_values( (array) ( $args['post_types'] ?? array() ) ),
		'show_in_admin_all_list' => (bool) ( $args['show_in_admin_all_list'] ?? true ),
		'show_in_admin_status_list' => (bool) ( $args['show_in_admin_status_list'] ?? true ),
		'public'                 => ! empty( $args['public'] ),
	);
	return (object) array( 'name' => $name );
}

function register_taxonomy( $name, $object_type, $args = array() ) {
	$labels = $args['labels'] ?? array();
	$GLOBALS['__wprs']['taxonomies'][] = array(
		'name'         => $name,
		'label'        => $args['label'] ?? ( $labels['name'] ?? ucfirst( $name ) ),
		'singular'     => $labels['singular_name'] ?? ucfirst( $name ),
		'object_types' => (array) $object_type,
		'hierarchical' => (bool) ( $args['hierarchical'] ?? false ),
		'public'       => (bool) ( $args['public'] ?? true ),
		'show_ui'      => isset( $args['show_ui'] ) ? (bool) $args['show_ui'] : null,
		'publicly_queryable' => isset( $args['publicly_queryable'] ) ? (bool) $args['publicly_queryable'] : null,
		'show_in_rest' => isset( $args['show_in_rest'] ) ? (bool) $args['show_in_rest'] : null,
		'query_var'    => false === ( $args['query_var'] ?? null ) ? false : null,
		'rest_base'    => $args['rest_base'] ?? $name,
		'rewrite'      => false === ( $args['rewrite'] ?? null ) ? false : null,
		'rewrite_slug' => is_array( $args['rewrite'] ?? null ) ? ( $args['rewrite']['slug'] ?? $name ) : $name,
		// manage_terms, edit_terms, delete_terms, assign_terms: the capability each needs.
		'capabilities' => (object) array_map( 'strval', (array) ( $args['capabilities'] ?? array() ) ),
	);
	return true;
}

/**
 * register_block_type( 'shop/card', array( 'render_callback' => $cb, 'title' => 'Product card',
 * 'attributes' => array( 'title' => array( 'type' => 'string', 'default' => '' ) ) ) ), or a folder
 * with a block.json (its "render": "file:./render.php" is included with $attributes and $content).
 * Blocks with a title or attributes appear in the editor with a settings form and a live preview.
 */
function register_block_type( $name, $args = array() ) {
	if ( is_string( $name ) && ( is_dir( $name ) || substr( $name, -10 ) === 'block.json' ) ) {
		$file = is_dir( $name ) ? rtrim( $name, '/' ) . '/block.json' : $name;
		$meta = is_file( $file ) ? json_decode( (string) file_get_contents( $file ), true ) : null;
		if ( ! is_array( $meta ) || empty( $meta['name'] ) ) {
			return false;
		}
		$dir = dirname( $file );
		if ( ! isset( $args['render_callback'] ) && isset( $meta['render'] ) && strpos( $meta['render'], 'file:' ) === 0 ) {
			$render_file = realpath( $dir . '/' . ltrim( substr( $meta['render'], 5 ), './' ) );
			if ( $render_file && strpos( $render_file, realpath( $dir ) ) === 0 ) {
				$args['render_callback'] = function ( $attributes, $content ) use ( $render_file ) {
					$block = (object) array( 'attributes' => $attributes );
					ob_start();
					include $render_file;
					return ob_get_clean();
				};
			}
		}
		$args = array_merge( $meta, $args );
		$name = $meta['name'];
	}
	$GLOBALS['__wprs']['blocks'][ $name ] = $args['render_callback'] ?? function ( $attributes, $content ) { return $content; };
	if ( isset( $args['title'] ) || ! empty( $args['attributes'] ) ) {
		$GLOBALS['__wprs']['block_types'][ $name ] = array(
			'name'        => $name,
			'title'       => (string) ( $args['title'] ?? '' ),
			'description' => (string) ( $args['description'] ?? '' ),
			'category'    => (string) ( $args['category'] ?? '' ),
			'icon'        => is_string( $args['icon'] ?? null ) ? $args['icon'] : '',
			'keywords'    => array_values( (array) ( $args['keywords'] ?? array() ) ),
			'attributes'  => (object) ( $args['attributes'] ?? array() ),
			'post_types'  => array_values( (array) ( $args['post_types'] ?? array() ) ),
			'preview'     => (bool) ( $args['preview'] ?? true ),
			'supports'    => (object) ( $args['supports'] ?? array() ),
		);
	}
	return true;
}

function unregister_block_type( $name ) {
	unset( $GLOBALS['__wprs']['blocks'][ $name ], $GLOBALS['__wprs']['block_types'][ $name ] );
	return true;
}

function register_block_type_from_metadata( $path, $args = array() ) {
	return register_block_type( $path, $args );
}

/**
 * Answer a public address at the site root, e.g. rp_register_page( '/sitemap.xml', $cb ).
 * {name} matches one path segment, a trailing * the rest. The callback gets
 * array( method, path, params, body, headers ) and returns HTML, or array( 'status', 'body', 'headers' ).
 */
function rp_register_page( $path, $callback, $methods = array( 'GET' ), $args = array() ) {
	// 'csrf' => false: accept posts from other sites carrying the visitor's cookies (a payment
	// page posting back). Webhooks from other servers carry no cookies and need nothing.
	$GLOBALS['__wprs']['public_pages'][ '/' . ltrim( $path, '/' ) ] = array( 'cb' => $callback, 'methods' => (array) $methods, 'csrf' => ( $args['csrf'] ?? true ) !== false );
}

/** An admin-ajax action (wp_ajax_<action>) that accepts requests from other sites. */
function rp_csrf_except_ajax( $action ) {
	$GLOBALS['__wprs']['csrf_except_ajax'][] = (string) $action;
}

/*
 * A tool for the site's AI agents and MCP clients:
 * rp_register_ai_tool( 'create_product', array( 'description' => 'Create a product as a draft', 'risk' => 'draft',
 *     'input_schema' => array( 'type' => 'object', 'properties' => array( 'title' => array( 'type' => 'string' ) ), 'required' => array( 'title' ) ) ),
 *     function ( $args, $ctx ) { return array( 'id' => rp_db_insert( 'products', array( 'title' => sanitize_text_field( $args['title'] ) ) ) ); } );
 * risk: 'read' (looks only), 'draft' (drafts or plugin data, nothing live) or 'ask' (changes the
 * site: runs once the owner approves; the default). ability: 'content' (default) or 'site'.
 * Validate $args like any input; return a string or an array with only what the agent needs.
 */
function rp_register_ai_tool( $name, $args, $callback ) {
	$GLOBALS['__wprs']['ai_tools'][ $name ] = array(
		'description'  => (string) ( $args['description'] ?? '' ),
		'input_schema' => $args['input_schema'] ?? array( 'type' => 'object', 'properties' => new stdClass() ),
		'risk'         => (string) ( $args['risk'] ?? 'ask' ),
		'ability'      => (string) ( $args['ability'] ?? 'content' ),
		'cb'           => $callback,
	);
}

/* The active theme's colours and fonts: array( 'colors' => [ name, value, css ], 'fonts', 'variables' ). */
function rp_design_tokens() {
	return __wprs_host( array( 'op' => 'design_tokens' ) );
}

/* Your templates/<name> as HTML (shortcodes, block renders, routes), as wc_get_template_html():
   the theme overrides it with templates/plugins/<your-slug>/<name>. The template sees $context
   plus site and theme_url (.html only). Lists: one call, loop in the template. '' (and a warning) when it can't be rendered. */
function rp_render_template( $name, $context = array() ) {
	$r = __wprs_host( array( 'op' => 'render_template', 'name' => (string) $name, 'context' => (object) $context ) );
	if ( ! is_array( $r ) || ! isset( $r['html'] ) ) {
		trigger_error( (string) ( $r['error'] ?? 'The template could not be rendered.' ), E_USER_WARNING );
		return '';
	}
	return (string) $r['html'];
}
