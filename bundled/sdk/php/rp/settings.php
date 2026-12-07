<?php
/*
 * The Settings API: register_setting(), add_settings_section(), settings_fields()…
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

// register_setting(), add_settings_section(), add_settings_field(), settings_fields(),
// do_settings_sections(), add_settings_error(), settings_errors(), like WordPress. Forms that
// post to options.php are sent back to the plugin's own screen, where the group's registered
// settings are saved (through their sanitize_callback) before the screen is drawn again.

$GLOBALS['__wprs_settings'] = array( 'registered' => array(), 'sections' => array(), 'fields' => array(), 'errors' => array() );

function register_setting( $option_group, $option_name, $args = array() ) {
	if ( is_callable( $args ) ) {
		$args = array( 'sanitize_callback' => $args );
	}
	$args = wp_parse_args( $args, array( 'type' => 'string', 'default' => false, 'sanitize_callback' => null ) );
	$GLOBALS['__wprs_settings']['registered'][ $option_group ][ $option_name ] = $args;
	if ( false !== $args['default'] ) {
		add_filter( 'default_option_' . $option_name, function () use ( $args ) { return $args['default']; } );
	}
}

function unregister_setting( $option_group, $option_name ) {
	unset( $GLOBALS['__wprs_settings']['registered'][ $option_group ][ $option_name ] );
}

function get_registered_settings() {
	$out = array();
	foreach ( $GLOBALS['__wprs_settings']['registered'] as $group => $list ) {
		foreach ( $list as $name => $args ) {
			$out[ $name ] = $args + array( 'group' => $group );
		}
	}
	return $out;
}

function add_settings_section( $id, $title, $callback, $page, $args = array() ) {
	$GLOBALS['__wprs_settings']['sections'][ $page ][ $id ] = array( 'id' => $id, 'title' => $title, 'callback' => $callback, 'args' => $args );
}

function add_settings_field( $id, $title, $callback, $page, $section = 'default', $args = array() ) {
	$GLOBALS['__wprs_settings']['fields'][ $page ][ $section ][ $id ] = array( 'id' => $id, 'title' => $title, 'callback' => $callback, 'args' => $args );
}

/** The hidden fields a settings form needs (the core adds its nonce to the form). */
function settings_fields( $option_group ) {
	echo '<input type="hidden" name="option_page" value="' . esc_attr( $option_group ) . '" />';
	echo '<input type="hidden" name="action" value="update" />';
}

function do_settings_sections( $page ) {
	$sections = $GLOBALS['__wprs_settings']['sections'][ $page ] ?? array();
	foreach ( $sections as $section ) {
		if ( ! empty( $section['args']['before_section'] ) ) {
			echo $section['args']['before_section'];
		}
		if ( $section['title'] ) {
			echo '<h2>' . esc_html( $section['title'] ) . '</h2>';
		}
		if ( $section['callback'] ) {
			call_user_func( $section['callback'], $section );
		}
		if ( ! empty( $GLOBALS['__wprs_settings']['fields'][ $page ][ $section['id'] ] ) ) {
			echo '<table class="form-table" role="presentation">';
			do_settings_fields( $page, $section['id'] );
			echo '</table>';
		}
		if ( ! empty( $section['args']['after_section'] ) ) {
			echo $section['args']['after_section'];
		}
	}
}

function do_settings_fields( $page, $section ) {
	foreach ( $GLOBALS['__wprs_settings']['fields'][ $page ][ $section ] ?? array() as $field ) {
		$class = empty( $field['args']['class'] ) ? '' : ' class="' . esc_attr( $field['args']['class'] ) . '"';
		echo '<tr' . $class . '>';
		if ( ! empty( $field['args']['label_for'] ) ) {
			echo '<th scope="row"><label for="' . esc_attr( $field['args']['label_for'] ) . '">' . esc_html( $field['title'] ) . '</label></th>';
		} else {
			echo '<th scope="row">' . esc_html( $field['title'] ) . '</th>';
		}
		echo '<td>';
		call_user_func( $field['callback'], $field['args'] );
		echo '</td></tr>';
	}
}

function add_settings_error( $setting, $code, $message, $type = 'error' ) {
	$GLOBALS['__wprs_settings']['errors'][] = array( 'setting' => $setting, 'code' => $code, 'message' => $message, 'type' => $type );
}

function get_settings_errors( $setting = '', $sanitize = false ) {
	return array_values( array_filter( $GLOBALS['__wprs_settings']['errors'], function ( $e ) use ( $setting ) { return '' === $setting || $e['setting'] === $setting; } ) );
}

function settings_errors( $setting = '', $sanitize = false, $hide_on_update = false ) {
	foreach ( get_settings_errors( $setting ) as $e ) {
		$type = in_array( $e['type'], array( 'error', 'success', 'warning', 'info', 'updated' ), true ) ? ( 'updated' === $e['type'] ? 'success' : $e['type'] ) : 'error';
		echo '<div id="setting-error-' . esc_attr( $e['code'] ) . '" class="notice notice-' . esc_attr( $type ) . ' settings-error is-dismissible"><p><strong>' . wp_kses_post( $e['message'] ) . '</strong></p></div>';
	}
}

/** Save a posted settings group: only its registered options, each through its sanitize_callback. */
function __wprs_save_settings( $group ) {
	$registered = $GLOBALS['__wprs_settings']['registered'][ $group ] ?? null;
	if ( ! $registered ) {
		add_settings_error( 'general', 'unknown_group', 'These settings are not registered.', 'error' );
		return;
	}
	if ( ! current_user_can( apply_filters( 'option_page_capability_' . $group, 'manage_options' ) ) ) {
		add_settings_error( 'general', 'forbidden', 'Sorry, you are not allowed to manage these options.', 'error' );
		return;
	}
	foreach ( $registered as $name => $args ) {
		$value = $_POST[ $name ] ?? null;
		if ( ! empty( $args['sanitize_callback'] ) && is_callable( $args['sanitize_callback'] ) ) {
			$value = call_user_func( $args['sanitize_callback'], $value );
		}
		$value = apply_filters( 'sanitize_option_' . $name, $value, $name, null );
		update_option( $name, $value );
	}
	if ( ! get_settings_errors() ) {
		add_settings_error( 'general', 'settings_updated', 'Settings saved.', 'success' );
	}
}
