<?php
/*
 * Widgets and sidebars.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/**
 * WordPress's widget class. A registered widget becomes a block (widget/<id_base>) that sidebars
 * and pages can use; widget() draws it. RustPress extension: $fields (block attributes, e.g.
 * array( 'title' => array( 'type' => 'string', 'default' => 'Latest' ) )) gives it a settings form.
 */
class WP_Widget {
	public $id_base;
	public $name;
	public $widget_options  = array();
	public $control_options = array();
	public $fields          = array();
	public $number          = 1;
	public $id;
	public function __construct( $id_base = '', $name = '', $widget_options = array(), $control_options = array() ) {
		$this->id_base         = $id_base ? strtolower( preg_replace( '/[^a-z0-9_-]+/i', '-', (string) $id_base ) ) : strtolower( preg_replace( '/[^a-z0-9_-]+/i', '-', get_class( $this ) ) );
		$this->name            = (string) $name;
		$this->widget_options  = (array) $widget_options;
		$this->control_options = (array) $control_options;
		$this->id              = $this->id_base . '-' . $this->number;
	}
	public function widget( $args, $instance ) {}
	public function form( $instance ) {
		return 'noform';
	}
	public function update( $new_instance, $old_instance ) {
		return $new_instance;
	}
	public function get_field_id( $field_name ) {
		return 'widget-' . $this->id_base . '-' . $this->number . '-' . $field_name;
	}
	public function get_field_name( $field_name ) {
		return 'widget-' . $this->id_base . '[' . $this->number . '][' . $field_name . ']';
	}
}

function register_widget( $widget ) {
	$w = is_string( $widget ) ? new $widget() : $widget;
	if ( ! $w instanceof WP_Widget || '' === $w->id_base ) {
		return;
	}
	$attributes = $w->fields ? $w->fields : array( 'title' => array( 'type' => 'string', 'default' => '' ) );
	register_block_type( 'widget/' . $w->id_base, array(
		'title'           => $w->name,
		'description'     => (string) ( $w->widget_options['description'] ?? '' ),
		'category'        => 'widgets',
		'icon'            => 'list',
		'attributes'      => $attributes,
		'render_callback' => function ( $attrs ) use ( $w ) {
			$class = (string) ( $w->widget_options['classname'] ?? 'widget_' . $w->id_base );
			ob_start();
			$w->widget( array( 'before_widget' => '<section class="widget ' . esc_attr( $class ) . '">', 'after_widget' => '</section>', 'before_title' => '<h2 class="widget-title">', 'after_title' => '</h2>', 'widget_id' => $w->id, 'id' => 'sidebar-1', 'name' => 'Sidebar' ), (array) $attrs );
			return ob_get_clean();
		},
	) );
}

function unregister_widget( $widget ) {
	$w = is_string( $widget ) && class_exists( $widget ) ? new $widget() : $widget;
	if ( $w instanceof WP_Widget ) {
		unregister_block_type( 'widget/' . $w->id_base );
	}
}

function the_widget( $widget, $instance = array(), $args = array() ) {
	$w = is_string( $widget ) ? new $widget() : $widget;
	if ( $w instanceof WP_Widget ) {
		$w->widget( wp_parse_args( $args, array( 'before_widget' => '<div class="widget">', 'after_widget' => '</div>', 'before_title' => '<h2 class="widget-title">', 'after_title' => '</h2>' ) ), (array) $instance );
	}
}

function register_sidebar( $args = array() ) {
	// Sidebars belong to themes (style.css "Sidebars:"); a plugin's request is ignored.
	return is_array( $args ) ? ( $args['id'] ?? 'sidebar-1' ) : 'sidebar-1';
}

function is_active_widget( $callback = false, $widget_id = false, $id_base = false, $skip_inactive = true ) {
	return false;
}
