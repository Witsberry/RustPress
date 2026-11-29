<?php
/**
 * Plugin Name: Hello PHP
 * Description: A classic PHP plugin running on the Rust core: reading time on posts, a [hello] shortcode, a footer note, an admin page and a REST route.
 * Version: 1.0.0
 * Author: RustPress examples
 */

// Reading time above every single post (the_content filter).
add_filter( 'the_content', 'hello_php_reading_time', 20 );
function hello_php_reading_time( $content ) {
	$words   = str_word_count( wp_strip_all_tags( $content ) );
	$minutes = max( 1, (int) ceil( $words / 200 ) );
	return '<p class="reading-time">☕ ' . $minutes . ' min read</p>' . $content;
}

// [hello name="Ada"] → a greeting.
add_shortcode( 'hello', function ( $atts ) {
	$atts = shortcode_atts( array( 'name' => 'friend' ), $atts );
	return '<strong class="hello-php">Hello, ' . esc_html( $atts['name'] ) . '! (from PHP)</strong>';
} );

// A line printed in the site footer (wp_footer action).
add_action( 'wp_footer', function () {
	echo '<p class="hello-php-footer">Reading times by the Hello PHP plugin.</p>';
} );

// A short tip on every admin screen (admin_notices action).
add_action( 'admin_notices', function () {
	$tips = array(
		'Small steps every day add up.',
		'Write the headline last.',
		'One idea per paragraph.',
		'Read it aloud before you publish.',
	);
	echo '<div class="notice notice-info"><p>' . esc_html( $tips[ array_rand( $tips ) ] ) . '</p></div>';
} );

// Settings › Hello PHP.
add_options_page( 'Hello PHP', 'Hello PHP', 'manage_options', 'hello-php', function () {
	if ( 'POST' === $_SERVER['REQUEST_METHOD'] && isset( $_POST['greeting'] ) ) {
		update_option( 'hello_php_greeting', sanitize_text_field( $_POST['greeting'] ) );
		echo '<div class="notice notice-success"><p>Saved.</p></div>';
	}
	$greeting = get_option( 'hello_php_greeting', 'Hello' );
	echo '<div class="wrap"><h1>Hello PHP</h1>';
	echo '<p>This screen is rendered by a PHP plugin through the Rust core.</p>';
	echo '<form method="post"><table class="form-table"><tr><th><label for="greeting">Greeting</label></th>';
	echo '<td><input name="greeting" id="greeting" class="regular-text" value="' . esc_attr( $greeting ) . '"></td></tr></table>';
	echo '<p class="submit"><button class="button button-primary">Save Changes</button></p></form></div>';
} );

// GET /rp-json/hello/v1/greet/{name}
register_rest_route( 'hello/v1', '/greet/{name}', array(
	'methods'             => 'GET',
	'callback'            => function ( $request ) {
		return array( 'message' => get_option( 'hello_php_greeting', 'Hello' ) . ', ' . $request->get_param( 'name' ) . '!', 'site' => get_bloginfo( 'name' ) );
	},
	'permission_callback' => '__return_true',
) );
