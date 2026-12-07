<?php
/*
 * The database: rp_db_* helpers, $wpdb and dbDelta().
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/*
 * The plugin's own tables: rp_db_create_table( 'orders', array( 'status' => 'string', 'total' => 'float' ), array( 'status' ) );
 * Types: int, float, bool, string (<= 191 chars), text, datetime, json; `id` is added. Values are
 * always bound, never SQL. Index the columns you filter or sort by. Every call returns the host's
 * reply: array( 'error' => '…' ) on failure. Writes empty the page cache unless $affects_pages is false.
 */
function rp_db_create_table( $table, $columns, $indexes = array() ) {
	return __wprs_host( array( 'op' => 'db_create_table', 'table' => $table, 'columns' => (object) $columns, 'indexes' => $indexes ) );
}

function rp_db_drop_table( $table ) {
	return __wprs_host( array( 'op' => 'db_drop_table', 'table' => $table ) );
}

function rp_db_insert( $table, $row, $affects_pages = true ) {
	$r = __wprs_host( array( 'op' => 'db_insert', 'table' => $table, 'row' => (object) $row, 'affects_pages' => $affects_pages ) );
	return isset( $r['id'] ) ? (int) $r['id'] : false;
}

function rp_db_update( $table, $where, $set, $affects_pages = true ) {
	$r = __wprs_host( array( 'op' => 'db_update', 'table' => $table, 'where' => (object) $where, 'set' => (object) $set, 'affects_pages' => $affects_pages ) );
	return isset( $r['updated'] ) ? (int) $r['updated'] : false;
}

function rp_db_delete( $table, $where, $affects_pages = true ) {
	$r = __wprs_host( array( 'op' => 'db_delete', 'table' => $table, 'where' => (object) $where, 'affects_pages' => $affects_pages ) );
	return isset( $r['deleted'] ) ? (int) $r['deleted'] : false;
}

function rp_db_count( $table, $where = array() ) {
	$r = __wprs_host( array( 'op' => 'db_count', 'table' => $table, 'where' => (object) $where ) );
	return isset( $r['value'] ) ? (int) $r['value'] : 0;
}

function rp_db_transaction( $ops ) {
	return __wprs_host( array( 'op' => 'db_transaction', 'ops' => array_values( $ops ) ) );
}

/* $args: order_by, order ('asc'|'desc'), limit (<= 1000, default 100), offset. */
function rp_db_select( $table, $where = array(), $args = array() ) {
	$r = __wprs_host( array_merge( array( 'op' => 'db_select', 'table' => $table, 'where' => (object) $where ), array_intersect_key( $args, array_flip( array( 'order_by', 'order', 'limit', 'offset' ) ) ) ) );
	return isset( $r['rows'] ) ? $r['rows'] : array();
}

// WordPress's database object for ported plugins. Every statement goes to the core, which parses
// it, allows the plugin's own tables (made with dbDelta / CREATE TABLE) and reading the content
// tables (with content:read), binds every value and runs it on SQLite, MySQL or PostgreSQL. New
// code should use rp_db_* and WP_Query instead.

#[AllowDynamicProperties]
class wpdb {
	public $prefix = 'rp_';
	public $base_prefix = 'rp_';
	public $insert_id = 0;
	public $num_rows = 0;
	public $rows_affected = 0;
	public $last_error = '';
	public $last_query = '';
	public $last_result = array();
	public $show_errors = false;
	public $suppress_errors = false;
	public $charset = 'utf8mb4';
	public $collate = 'utf8mb4_unicode_ci';
	public $blogid = 1;
	public $siteid = 1;
	public function __construct() {
		$this->prefix      = (string) __wprs_ctx( 'site.db_prefix', 'rp_' );
		$this->base_prefix = $this->prefix;
		foreach ( array( 'posts', 'postmeta', 'terms', 'term_taxonomy', 'term_relationships', 'termmeta', 'comments', 'commentmeta', 'users', 'usermeta', 'options', 'links' ) as $t ) {
			$this->$t = $this->prefix . $t;
		}
	}
	public function get_blog_prefix( $blog_id = null ) {
		return $this->prefix;
	}
	public function get_charset_collate() {
		return '';
	}
	public function esc_like( $text ) {
		return addcslashes( (string) $text, '_%\\' );
	}
	public function _real_escape( $s ) {
		return addslashes( (string) $s );
	}
	public function _escape( $data ) {
		return is_array( $data ) ? array_map( array( $this, '_escape' ), $data ) : $this->_real_escape( $data );
	}
	public function escape( $data ) {
		return $this->_escape( $data );
	}
	/** prepare( 'SELECT * FROM t WHERE a = %s AND b = %d', $a, $b ): %s %d %f %i, %% for a literal %. */
	public function prepare( $query, ...$args ) {
		if ( 1 === count( $args ) && is_array( $args[0] ) ) {
			$args = $args[0];
		}
		$i = 0;
		$self = $this;
		$out = preg_replace_callback( '/%(%|(?:\d+\$)?[sdfFi])/', function ( $m ) use ( &$i, $args, $self ) {
			if ( '%' === $m[1] ) {
				return '%';
			}
			$spec = substr( $m[1], -1 );
			if ( strpos( $m[1], '$' ) !== false ) {
				$v = $args[ (int) $m[1] - 1 ] ?? null;
			} else {
				$v = $args[ $i++ ] ?? null;
			}
			switch ( $spec ) {
				case 'd':
					return (string) (int) $v;
				case 'f':
				case 'F':
					return (string) (float) $v;
				case 'i':
					return '`' . str_replace( '`', '``', (string) $v ) . '`';
				default:
					return "'" . $self->_real_escape( (string) $v ) . "'";
			}
		}, (string) $query );
		return $out;
	}
	private function run( $sql ) {
		$this->last_query = (string) $sql;
		$this->last_error = '';
		$r = __wprs_host( array( 'op' => 'wpdb', 'sql' => (string) $sql ) );
		if ( ! is_array( $r ) || isset( $r['error'] ) ) {
			$this->last_error = (string) ( $r['error'] ?? 'The database request failed.' );
			if ( ! $this->suppress_errors ) {
				error_log_rs( 'wpdb: ' . $this->last_error . ' [' . substr( (string) $sql, 0, 300 ) . ']' );
			}
			return null;
		}
		$this->rows_affected = (int) ( $r['rows_affected'] ?? 0 );
		if ( ! empty( $r['insert_id'] ) ) {
			$this->insert_id = (int) $r['insert_id'];
		}
		$cols = (array) ( $r['columns'] ?? array() );
		$this->last_result = array();
		foreach ( (array) ( $r['rows'] ?? array() ) as $row ) {
			$o = new stdClass();
			foreach ( $cols as $n => $c ) {
				$o->$c = $row[ $n ];
			}
			$this->last_result[] = $o;
		}
		$this->num_rows = count( $this->last_result );
		return $r;
	}
	public function query( $query ) {
		$r = $this->run( $query );
		if ( null === $r ) {
			return false;
		}
		return preg_match( '/^\s*(select|show|describe)/i', (string) $query ) ? $this->num_rows : $this->rows_affected;
	}
	public function get_results( $query = null, $output = OBJECT ) {
		if ( $query && null === $this->run( $query ) ) {
			return null;
		}
		$out = array();
		foreach ( $this->last_result as $o ) {
			if ( ARRAY_A === $output ) {
				$out[] = get_object_vars( $o );
			} elseif ( ARRAY_N === $output ) {
				$out[] = array_values( get_object_vars( $o ) );
			} elseif ( OBJECT_K === $output ) {
				$v = get_object_vars( $o );
				$k = reset( $v );
				if ( ! isset( $out[ $k ] ) ) {
					$out[ $k ] = $o;
				}
			} else {
				$out[] = $o;
			}
		}
		return $out;
	}
	public function get_row( $query = null, $output = OBJECT, $y = 0 ) {
		$rows = $this->get_results( $query, ARRAY_A === $output ? ARRAY_A : ( ARRAY_N === $output ? ARRAY_N : OBJECT ) );
		return $rows[ $y ] ?? null;
	}
	public function get_var( $query = null, $x = 0, $y = 0 ) {
		$rows = $this->get_results( $query, ARRAY_N );
		return $rows[ $y ][ $x ] ?? null;
	}
	public function get_col( $query = null, $x = 0 ) {
		$rows = $this->get_results( $query, ARRAY_N );
		return array_map( function ( $r ) use ( $x ) { return $r[ $x ] ?? null; }, (array) $rows );
	}
	private function formatted( $data, $format ) {
		$vals = array();
		$i    = 0;
		foreach ( $data as $k => $v ) {
			$f = is_array( $format ) ? ( $format[ $i ] ?? '%s' ) : ( $format ? $format : '%s' );
			$i++;
			$vals[ $k ] = null === $v ? 'NULL' : $this->prepare( $f, $v );
		}
		return $vals;
	}
	private function where_sql( $where, $format ) {
		$parts = array();
		foreach ( $this->formatted( $where, $format ) as $k => $v ) {
			$parts[] = '`' . str_replace( '`', '', $k ) . '`' . ( 'NULL' === $v ? ' IS NULL' : ' = ' . $v );
		}
		return implode( ' AND ', $parts );
	}
	public function insert( $table, $data, $format = null ) {
		$vals = $this->formatted( (array) $data, $format );
		$cols = implode( ', ', array_map( function ( $c ) { return '`' . str_replace( '`', '', $c ) . '`'; }, array_keys( $vals ) ) );
		return $this->query( "INSERT INTO `$table` ($cols) VALUES (" . implode( ', ', $vals ) . ')' );
	}
	public function update( $table, $data, $where, $format = null, $where_format = null ) {
		$set = array();
		foreach ( $this->formatted( (array) $data, $format ) as $k => $v ) {
			$set[] = '`' . str_replace( '`', '', $k ) . '` = ' . $v;
		}
		return $this->query( "UPDATE `$table` SET " . implode( ', ', $set ) . ' WHERE ' . $this->where_sql( (array) $where, $where_format ) );
	}
	public function delete( $table, $where, $where_format = null ) {
		return $this->query( "DELETE FROM `$table` WHERE " . $this->where_sql( (array) $where, $where_format ) );
	}
	/** REPLACE: update the row with this id, or insert it. */
	public function replace( $table, $data, $format = null ) {
		$data = (array) $data;
		if ( ! empty( $data['id'] ) && $this->get_var( $this->prepare( "SELECT id FROM `$table` WHERE id = %d", $data['id'] ) ) ) {
			$id = $data['id'];
			unset( $data['id'] );
			$r = $this->update( $table, $data, array( 'id' => $id ) );
			$this->insert_id = (int) $id;
			return $r;
		}
		return $this->insert( $table, $data, $format );
	}
	public function tables( $scope = 'all', $prefix = true ) {
		return array( 'posts' => $this->posts, 'postmeta' => $this->postmeta, 'terms' => $this->terms, 'term_taxonomy' => $this->term_taxonomy, 'term_relationships' => $this->term_relationships, 'termmeta' => $this->termmeta, 'comments' => $this->comments, 'commentmeta' => $this->commentmeta );
	}
	public function show_errors( $show = true ) {
		$prev = $this->show_errors;
		$this->show_errors = $show;
		return $prev;
	}
	public function hide_errors() {
		return $this->show_errors( false );
	}
	public function suppress_errors( $suppress = true ) {
		$prev = $this->suppress_errors;
		$this->suppress_errors = (bool) $suppress;
		return $prev;
	}
	public function print_error( $str = '' ) {
		if ( $this->show_errors ) {
			echo '<div class="error"><p>' . esc_html( $str ? $str : $this->last_error ) . '</p></div>';
		}
	}
	public function flush() {
		$this->last_result = array();
		$this->last_error  = '';
	}
	public function db_version() {
		return '8.0';
	}
	public function has_cap( $db_cap ) {
		return false; // no database-specific features: the same SQL runs on every database
	}
}

$GLOBALS['wpdb'] = new wpdb();

/** dbDelta(): create the tables, or add the columns they don't have yet (plugin tables). */
function dbDelta( $queries = '', $execute = true ) {
	global $wpdb;
	$list = is_array( $queries ) ? $queries : array_filter( array_map( 'trim', explode( ';', (string) $queries ) ) );
	$done = array();
	foreach ( $list as $q ) {
		if ( '' === trim( $q ) ) {
			continue;
		}
		$ok = $wpdb->query( $q );
		$done[] = ( false === $ok ? 'Failed: ' . $wpdb->last_error : 'Done' ) . ' ' . substr( preg_replace( '/\s+/', ' ', $q ), 0, 80 );
	}
	return $done;
}

function maybe_create_table( $table_name, $create_ddl ) {
	global $wpdb;
	return false !== $wpdb->query( $create_ddl );
}
