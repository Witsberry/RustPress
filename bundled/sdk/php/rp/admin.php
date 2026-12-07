<?php
/*
 * Admin screens: menu pages, meta boxes, dashboard widgets, form helpers.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/*
 * A box of fields on the post editor that RustPress draws, checks and saves as post meta:
 * rp_register_meta_box( 'product-data', array( 'title' => 'Product', 'post_types' => array( 'product' ),
 *     'context' => 'normal', 'fields' => array( array( 'key' => 'price', 'label' => 'Price', 'type' => 'number', 'min' => 0 ) ) ) );
 * Types: text, textarea, html, number, url, email, date, time, datetime, color, checkbox, select,
 * radio, image, file, post, user, repeater (with 'fields').
 */
function rp_register_meta_box( $id, $args ) {
	$GLOBALS['__wprs']['meta_boxes'][ $id ] = array(
		'id'         => $id,
		'title'      => (string) ( $args['title'] ?? $id ),
		'post_types' => array_values( (array) ( $args['post_types'] ?? $args['screen'] ?? array( 'post' ) ) ),
		'context'    => ( $args['context'] ?? 'normal' ) === 'side' ? 'side' : 'normal',
		'fields'     => array_values( (array) ( $args['fields'] ?? array() ) ),
		'keys'       => array_values( (array) ( $args['keys'] ?? array() ) ),
		'capability' => (string) ( $args['capability'] ?? '' ),
		'object'     => (string) ( $args['object'] ?? 'post' ),
		'taxonomies' => array_values( (array) ( $args['taxonomies'] ?? array() ) ),
	);
}

/* WordPress's add_meta_box(): the callback prints the box (receives the post); save in save_post from $_POST. */
function add_meta_box( $id, $title, $callback, $screen = null, $context = 'advanced', $priority = 'default', $callback_args = null ) {
	$GLOBALS['__wprs']['meta_boxes'][ $id ] = array(
		'id'         => $id,
		'title'      => (string) $title,
		'post_types' => array_values( (array) ( $screen ?: array( 'post' ) ) ),
		'context'    => 'side' === $context ? 'side' : 'normal',
		'fields'     => array(),
		'keys'       => array(),
		'capability' => '',
		'cb'         => $callback,
		'cb_args'    => $callback_args,
	);
}

function remove_meta_box( $id, $screen = null, $context = null ) {
	unset( $GLOBALS['__wprs']['meta_boxes'][ $id ] );
}

function __wprs_admin_page( $page_title, $menu_title, $capability, $menu_slug, $callback, $extra ) {
	$GLOBALS['__wprs']['admin_pages'][ $menu_slug ] = array_merge(
		array( 'slug' => $menu_slug, 'title' => $page_title, 'menu_title' => $menu_title, 'capability' => $capability, 'cb' => $callback, 'parent' => '', 'top_level' => false, 'icon' => '', 'position' => null, 'fullscreen' => false ),
		$extra
	);
}

/** A menu of its own; add_submenu_page( $menu_slug, … ) adds its sub-items. */
function add_menu_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '', $icon = '', $position = null ) {
	$icon = is_string( $icon ) ? preg_replace( '/^dashicons-/', '', $icon ) : '';
	__wprs_admin_page( $page_title, $menu_title, $capability, $menu_slug, $callback, array( 'top_level' => true, 'icon' => $icon, 'position' => is_numeric( $position ) ? (float) $position : null ) );
	return 'toplevel_page_' . $menu_slug;
}

/** Under a core menu ('options-general.php', 'edit.php?post_type=product'…), a plugin menu's slug, or null (no menu entry). */
function add_submenu_page( $parent, $page_title, $menu_title, $capability, $menu_slug, $callback = '', $position = null ) {
	$existing = $GLOBALS['__wprs']['admin_pages'][ $menu_slug ] ?? null;
	if ( $existing && $existing['top_level'] && $parent === $menu_slug ) {
		// WordPress's way to name a menu's first item: the top-level page stays as it is.
		$GLOBALS['__wprs']['admin_pages'][ $menu_slug ]['submenu_title'] = (string) $menu_title;
		if ( $callback ) {
			$GLOBALS['__wprs']['admin_pages'][ $menu_slug ]['cb'] = $callback;
		}
		return $parent . '_page_' . $menu_slug;
	}
	__wprs_admin_page( $page_title, $menu_title, $capability, $menu_slug, $callback, array( 'parent' => ( null === $parent || '' === $parent ) ? 'none' : (string) $parent ) );
	return $parent . '_page_' . $menu_slug;
}

function add_options_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'options-general.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_management_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'tools.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_theme_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'themes.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_users_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'users.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_dashboard_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'index.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_posts_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'edit.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_pages_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'edit.php?post_type=page', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_media_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'upload.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_comments_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'edit-comments.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

function add_plugins_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '' ) {
	return add_submenu_page( 'plugins.php', $page_title, $menu_title, $capability, $menu_slug, $callback );
}

/**
 * A settings screen the core draws, checks and saves (no form to write): rp_add_settings_page( 'shop-settings',
 * array( 'title' => 'Shop', 'parent' => 'options-general.php', 'sections' => array( array( 'id' => 'general',
 * 'title' => 'General', 'fields' => array( array( 'key' => 'shop_currency', 'label' => 'Currency', 'type' => 'select',
 * 'options' => array( 'USD', 'EUR' ), 'default' => 'USD' ) ) ) ) ) ). Field types as in rp_register_meta_box; keys
 * are options named <plugin>_…; read them with get_option(). The rp_settings_saved action fires after a save.
 */
function rp_add_settings_page( $slug, $args = array() ) {
	__wprs_admin_page( $args['title'] ?? $slug, $args['menu_title'] ?? ( $args['title'] ?? $slug ), $args['capability'] ?? 'manage_options', $slug, '', array( 'parent' => $args['parent'] ?? 'options-general.php', 'top_level' => ! empty( $args['top_level'] ), 'icon' => $args['icon'] ?? '', 'position' => $args['position'] ?? null, 'sections' => array_values( (array) ( $args['sections'] ?? array() ) ), 'description' => (string) ( $args['description'] ?? '' ) ) );
}

/** A whole-window screen without the admin menu (page builders); $parent as add_submenu_page (null: no menu entry). */
function rp_add_fullscreen_page( $page_title, $capability, $menu_slug, $callback, $parent = null, $menu_title = '' ) {
	add_submenu_page( $parent, $page_title, $menu_title ? $menu_title : $page_title, $capability, $menu_slug, $callback );
	$GLOBALS['__wprs']['admin_pages'][ $menu_slug ]['fullscreen'] = true;
}

function selected( $a, $b = true, $echo = true ) {
	$r = ( (string) $a === (string) $b ) ? " selected='selected'" : '';
	if ( $echo ) {
		echo $r;
	}
	return $r;
}

function checked( $a, $b = true, $echo = true ) {
	$r = ( (string) $a === (string) $b ) ? " checked='checked'" : '';
	if ( $echo ) {
		echo $r;
	}
	return $r;
}

/** A box on the admin dashboard (in wp_dashboard_setup, like WordPress, or anywhere). */
function wp_add_dashboard_widget( $widget_id, $widget_name, $callback, $control_callback = null, $callback_args = null, $context = 'normal', $priority = 'core' ) {
	// $context: 'normal' (left column) or 'side'; $priority: 'high', 'core', 'default' or 'low'
	// (higher first). Each user can still hide or move it (Screen Options on the dashboard).
	$GLOBALS['__wprs']['dashboard_widgets'][ $widget_id ] = array( 'id' => $widget_id, 'title' => $widget_name, 'context' => (string) $context, 'priority' => (string) $priority, 'capability' => 'read', 'cb' => $callback, 'args' => $callback_args );
}

function submit_button( $text = null, $type = 'primary', $name = 'submit', $wrap = true, $other_attributes = null ) {
	echo get_submit_button( $text, $type, $name, $wrap, $other_attributes );
}

function get_submit_button( $text = null, $type = 'primary large', $name = 'submit', $wrap = true, $other_attributes = '' ) {
	$classes = 'button' . implode( '', array_map( function ( $t ) { return in_array( $t, array( 'primary', 'secondary', 'delete', 'small', 'large' ), true ) ? ' button-' . $t : ''; }, explode( ' ', (string) $type ) ) );
	$attrs   = '';
	if ( is_array( $other_attributes ) ) {
		foreach ( $other_attributes as $k => $v ) {
			$attrs .= ' ' . esc_attr( $k ) . '="' . esc_attr( $v ) . '"';
		}
	}
	$button = '<button type="submit" name="' . esc_attr( $name ) . '" id="' . esc_attr( $name ) . '" class="' . esc_attr( $classes ) . '"' . $attrs . '>' . esc_html( null === $text ? 'Save Changes' : $text ) . '</button>';
	return $wrap ? '<p class="submit">' . $button . '</p>' : $button;
}
