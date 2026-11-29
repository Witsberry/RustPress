<?php
/**
 * Plugin Name: Simple Books
 * Description: Adds a "Books" content type with a "Genres" taxonomy and a [book_list] shortcode — a custom post type defined in PHP.
 * Version: 1.0.0
 * Author: RustPress examples
 */

register_post_type( 'book', array(
	'labels'      => array( 'name' => 'Books', 'singular_name' => 'Book' ),
	'public'      => true,
	'has_archive' => true,
	'rest_base'   => 'books',
	'supports'    => array( 'title', 'editor', 'excerpt', 'thumbnail' ),
	'taxonomies'  => array( 'genre' ),
	'menu_icon'   => 'book',
	'rewrite'     => array( 'slug' => 'books' ),
) );

register_taxonomy( 'genre', 'book', array(
	'labels'       => array( 'name' => 'Genres', 'singular_name' => 'Genre' ),
	'hierarchical' => true,
	'rewrite'      => array( 'slug' => 'genre' ),
) );

add_shortcode( 'book_list', function ( $atts ) {
	$atts  = shortcode_atts( array( 'count' => 5 ), $atts );
	$books = get_posts( array( 'post_type' => 'books', 'numberposts' => (int) $atts['count'] ) );
	if ( ! $books ) {
		return '<p>No books yet.</p>';
	}
	$out = '<ul class="book-list">';
	foreach ( $books as $b ) {
		$out .= '<li><a href="' . esc_url( $b->guid ) . '">' . esc_html( $b->post_title ) . '</a></li>';
	}
	return $out . '</ul>';
} );
