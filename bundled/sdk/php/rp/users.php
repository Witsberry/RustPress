<?php
/*
 * Users, roles and capabilities: WP_User, current_user_can(), get_users()…
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/**
 * user_has_cap as WordPress calls it: ( $allcaps, $caps, $args, $user ) → $allcaps. The core sends
 * ( $allowed, $user_id, $cap, $object_id, { caps, allcaps } ) and gets a yes or no back.
 */
function __wprs_user_has_cap( $req, $args ) {
	$allowed = (bool) ( $args[0] ?? false );
	$uid     = (int) ( $args[1] ?? 0 );
	$cap     = (string) ( $args[2] ?? '' );
	$info    = (array) ( $args[4] ?? array() );
	$caps    = array_values( (array) ( $info['caps'] ?? array( $cap ) ) );
	$allcaps = (array) ( $info['allcaps'] ?? array() );
	$wpargs  = isset( $args[3] ) ? array( $cap, $uid, (int) $args[3] ) : array( $cap, $uid );
	$user    = null;
	// What earlier callbacks decided: a callback that hands back $allcaps unchanged keeps it.
	if ( ! in_array( 'do_not_allow', $caps, true ) ) {
		$allcaps = array_merge( $allcaps, array_fill_keys( $caps, $allowed ) );
	}
	foreach ( __wprs_sorted( 'user_has_cap' ) as $h ) {
		if ( 'filter' !== $h['type'] || ( isset( $req['priority'] ) && (int) $h['priority'] !== (int) $req['priority'] ) ) {
			continue;
		}
		if ( null === $user && $h['args'] >= 4 ) {
			// Built from what the core sent; the rest of the user loads only if a callback reads it
			// (a lookup per check made admin pages many times slower).
			$user = new __WPRS_Lazy_User( $uid, array_values( (array) ( $info['roles'] ?? array() ) ), $allcaps );
		}
		$r = call_user_func_array( $h['cb'], array_slice( array( $allcaps, $caps, $wpargs, $user ), 0, max( 1, $h['args'] ) ) );
		if ( is_array( $r ) ) {
			$allcaps = $r;
			$allowed = ! in_array( 'do_not_allow', $caps, true );
			foreach ( $caps as $c ) {
				$allowed = $allowed && ! empty( $allcaps[ $c ] );
			}
		} elseif ( is_bool( $r ) ) {
			// A callback that answers yes or no for the capability asked.
			$allowed = $r;
			$allcaps = array_merge( $allcaps, array_fill_keys( $caps, $r ) );
		}
	}
	return $allowed;
}

/** A user, the shape WordPress code expects (no password hash, no email unless allowed). */
function __wprs_user( $u ) {
	$user = new WP_User( (int) ( $u['id'] ?? 0 ) );
	$user->display_name  = (string) ( $u['name'] ?? '' );
	$user->user_nicename = (string) ( $u['slug'] ?? '' );
	$user->user_login    = (string) ( $u['username'] ?? ( $u['slug'] ?? '' ) );
	$user->user_email    = (string) ( $u['email'] ?? '' );
	$user->user_url      = (string) ( $u['url'] ?? '' );
	$user->description   = (string) ( $u['description'] ?? '' );
	$user->roles         = (array) ( $u['roles'] ?? array() );
	return $user;
}

/** get_users( array( 'role', 'include', 'search', 'number', 'orderby', 'order', 'fields' ) ) (needs the users permission). */
function get_users( $args = array() ) {
	$args = wp_parse_args( $args, array( 'number' => 100 ) );
	$q    = array( 'per_page' => min( 100, max( 1, (int) $args['number'] ) ), 'context' => 'edit' );
	if ( ! empty( $args['role'] ) ) {
		$q['roles'] = implode( ',', (array) $args['role'] );
	}
	if ( ! empty( $args['role__in'] ) ) {
		$q['roles'] = implode( ',', (array) $args['role__in'] );
	}
	if ( ! empty( $args['include'] ) ) {
		$q['include'] = implode( ',', wp_parse_id_list( $args['include'] ) );
	}
	if ( ! empty( $args['search'] ) ) {
		$q['search'] = trim( (string) $args['search'], '*' );
	}
	foreach ( array( 'orderby', 'order' ) as $k ) {
		if ( ! empty( $args[ $k ] ) ) {
			$q[ $k ] = strtolower( (string) $args[ $k ] );
		}
	}
	list( $st, $list ) = __wprs_rest( 'GET', '/wp/v2/users?' . http_build_query( $q ) );
	if ( $st >= 300 ) {
		return array();
	}
	$users = array_map( '__wprs_user', (array) $list );
	if ( 'ID' === ( $args['fields'] ?? '' ) || 'ids' === ( $args['fields'] ?? '' ) ) {
		return wp_list_pluck( $users, 'ID' );
	}
	return $users;
}

function __wprs_pluggable_get_userdata( $user_id ) {
	list( $st, $u ) = __wprs_rest( 'GET', '/wp/v2/users/' . (int) $user_id . '?context=edit' );
	if ( 200 !== $st ) {
		list( $st, $u ) = __wprs_rest( 'GET', '/wp/v2/users/' . (int) $user_id );
	}
	return ( 200 === $st && ! empty( $u['id'] ) ) ? __wprs_user( $u ) : false;
}

function __wprs_pluggable_get_user_by( $field, $value ) {
	if ( 'id' === $field || 'ID' === $field ) {
		return __wprs_pluggable_get_userdata( (int) $value );
	}
	$search = array( 'search' => (string) $value, 'number' => 20 );
	foreach ( get_users( $search ) as $u ) {
		if ( ( 'email' === $field && 0 === strcasecmp( $u->user_email, (string) $value ) ) || ( 'login' === $field && $u->user_login === $value ) || ( 'slug' === $field && $u->user_nicename === $value ) ) {
			return $u;
		}
	}
	return false;
}

function get_current_user_id() {
	return (int) __wprs_ctx( 'user.id', 0 );
}

/* The signed-in visitor (ID 0 when nobody is): ID, roles, and has_cap() like WP_User. */
/** A user, the shape WordPress code expects (never a password hash). */
#[AllowDynamicProperties]
class WP_User {
	public $ID = 0;
	public $roles = array();
	public $user_login = '';
	public $user_email = '';
	public $user_nicename = '';
	public $user_url = '';
	public $display_name = '';
	public $description = '';
	public $caps = array();
	public function __construct( $id = 0, $name = '', $site_id = '' ) {
		if ( is_object( $id ) ) {
			foreach ( get_object_vars( $id ) as $k => $v ) {
				$this->$k = $v;
			}
			return;
		}
		$this->ID = (int) $id;
	}
	public function exists() {
		return $this->ID > 0;
	}
	public function has_cap( $cap, ...$args ) {
		return $this->ID > 0 && user_can( $this->ID, $cap, ...$args );
	}
	public function get( $key ) {
		return $this->$key ?? '';
	}
	public function has_prop( $key ) {
		return isset( $this->$key );
	}
	public function __get( $key ) {
		return 'data' === $key ? $this : null;
	}
}

/** A WP_User with ID, roles and allcaps set; its other fields load on first read. */
class __WPRS_Lazy_User extends WP_User {
	private $__loaded = false;
	public $allcaps = array();
	public function __construct( $id, $roles, $allcaps ) {
		$this->ID      = (int) $id;
		$this->roles   = $roles;
		$this->allcaps = $allcaps;
		$this->caps    = array_fill_keys( $roles, true );
		unset( $this->user_login, $this->user_email, $this->user_nicename, $this->user_url, $this->display_name, $this->description );
	}
	public function __get( $key ) {
		if ( 'data' === $key ) {
			return $this;
		}
		if ( ! $this->__loaded && in_array( $key, array( 'user_login', 'user_email', 'user_nicename', 'user_url', 'display_name', 'description' ), true ) ) {
			$this->__loaded = true;
			foreach ( array( 'user_login', 'user_email', 'user_nicename', 'user_url', 'display_name', 'description' ) as $k ) {
				$this->$k = '';
			}
			$u = $this->ID > 0 ? get_userdata( $this->ID ) : false;
			if ( $u ) {
				foreach ( get_object_vars( $u ) as $k => $v ) {
					if ( ! in_array( $k, array( 'ID', 'roles', 'allcaps', 'caps' ), true ) ) {
						$this->$k = $v;
					}
				}
			}
			return $this->$key;
		}
		return null;
	}
	public function __isset( $key ) {
		return null !== $this->__get( $key );
	}
}

function __wprs_pluggable_wp_get_current_user() {
	$u        = new WP_User( get_current_user_id() );
	$u->roles = array_values( (array) __wprs_ctx( 'user.roles', array() ) );
	return $u;
}

/* The current user's roles, e.g. array( 'editor' ); empty for visitors. */
/* Roles (needs the "users" permission; site-wide capabilities also "site"). */
class WP_Role {
	public $name;
	public $capabilities;
	public function __construct( $role, $capabilities = array() ) {
		$this->name         = $role;
		$this->capabilities = (array) $capabilities;
	}
	public function add_cap( $cap, $grant = true ) {
		$r = __wprs_host( array( 'op' => 'add_cap', 'role' => $this->name, 'cap' => (string) $cap, 'grant' => (bool) $grant ) );
		if ( ! empty( $r['ok'] ) ) {
			$this->capabilities[ $cap ] = (bool) $grant;
		}
	}
	public function remove_cap( $cap ) {
		$r = __wprs_host( array( 'op' => 'remove_cap', 'role' => $this->name, 'cap' => (string) $cap ) );
		if ( ! empty( $r['ok'] ) ) {
			unset( $this->capabilities[ $cap ] );
		}
	}
	public function has_cap( $cap ) {
		return ! empty( $this->capabilities[ $cap ] );
	}
}

function add_role( $role, $display_name, $capabilities = array() ) {
	$r = __wprs_host( array( 'op' => 'add_role', 'role' => (string) $role, 'name' => (string) $display_name, 'capabilities' => (object) $capabilities ) );
	return ! empty( $r['ok'] ) ? new WP_Role( $role, $capabilities ) : null;
}

function remove_role( $role ) {
	__wprs_host( array( 'op' => 'remove_role', 'role' => (string) $role ) );
}

function get_role( $role ) {
	$r = __wprs_host( array( 'op' => 'get_role', 'role' => (string) $role ) );
	return empty( $r['value'] ) ? null : new WP_Role( $role, $r['value']['capabilities'] ?? array() );
}

function get_editable_roles() {
	$r = __wprs_host( array( 'op' => 'get_roles' ) );
	return (array) ( $r['value'] ?? array() );
}

function rp_set_user_role( $user_id, $role ) {
	$r = __wprs_host( array( 'op' => 'set_user_role', 'user_id' => (int) $user_id, 'role' => (string) $role ) );
	return ! empty( $r['ok'] );
}

function rp_current_user_roles() {
	return array_values( (array) __wprs_ctx( 'user.roles', array() ) );
}

function __wprs_pluggable_is_user_logged_in() {
	return get_current_user_id() > 0;
}

function current_user_can( $capability, ...$args ) {
	// While describing (no user), registrations behind a capability check are still seen; the
	// core checks capabilities again for every screen, and the plugin runs as the real user then.
	if ( ! empty( $GLOBALS['__wprs_describing'] ) ) {
		return true;
	}
	$uid = get_current_user_id();
	if ( $uid <= 0 ) {
		return false;
	}
	// The core's check (roles, custom capabilities, ownership of the post in $args[0]).
	$r = __wprs_host( array( 'op' => 'user_can', 'user_id' => $uid, 'cap' => (string) $capability, 'object_id' => (int) ( $args[0] ?? 0 ) ) );
	return ! empty( $r['value'] );
}

function user_can( $user, $capability, ...$args ) {
	$uid = is_object( $user ) ? (int) $user->ID : (int) $user;
	$r   = __wprs_host( array( 'op' => 'user_can', 'user_id' => $uid, 'cap' => (string) $capability, 'object_id' => (int) ( $args[0] ?? 0 ) ) );
	return ! empty( $r['value'] );
}
