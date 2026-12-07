<?php
/*
 * Scheduled events (wp-cron), the job queue and Action Scheduler functions.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/** Run `$hook` (an action) every `$recurrence` (hourly, twicedaily, daily, weekly) from `$timestamp`. */
function wp_schedule_event( $timestamp, $recurrence, $hook, $args = array(), $wp_error = false ) {
	$r = __wprs_host( array( 'op' => 'cron_schedule', 'timestamp' => (int) $timestamp, 'recurrence' => $recurrence, 'hook' => $hook, 'args' => array_values( (array) $args ) ) );
	return ! empty( $r['ok'] ) ? true : ( $wp_error ? new WP_Error( 'schedule_event_false', $r['error'] ?? 'Could not schedule the event.' ) : false );
}

/** Run `$hook` once at `$timestamp`. */
function wp_schedule_single_event( $timestamp, $hook, $args = array(), $wp_error = false ) {
	$r = __wprs_host( array( 'op' => 'cron_schedule', 'timestamp' => (int) $timestamp, 'hook' => $hook, 'args' => array_values( (array) $args ) ) );
	return ! empty( $r['ok'] ) ? true : ( $wp_error ? new WP_Error( 'schedule_event_false', $r['error'] ?? 'Could not schedule the event.' ) : false );
}

/** Timestamp of the next run of `$hook` with these args, or false. */
function wp_next_scheduled( $hook, $args = array() ) {
	$r = __wprs_host( array( 'op' => 'cron_next', 'hook' => $hook, 'args' => array_values( (array) $args ) ) );
	return isset( $r['value'] ) && null !== $r['value'] ? (int) $r['value'] : false;
}

function wp_unschedule_event( $timestamp, $hook, $args = array() ) {
	$r = __wprs_host( array( 'op' => 'cron_unschedule', 'timestamp' => (int) $timestamp, 'hook' => $hook, 'args' => array_values( (array) $args ) ) );
	return ! empty( $r['ok'] );
}

/** Remove every scheduled `$hook` event (with these args; all of them when `$args` is null). */
function wp_clear_scheduled_hook( $hook, $args = null ) {
	$r = __wprs_host( array( 'op' => 'cron_clear', 'hook' => $hook, 'args' => null === $args ? null : array_values( (array) $args ) ) );
	return (int) ( $r['value'] ?? 0 );
}

function wp_unschedule_hook( $hook ) {
	return wp_clear_scheduled_hook( $hook, null );
}

function wp_get_schedules() {
	$r = __wprs_host( array( 'op' => 'cron_schedules' ) );
	return $r['value'] ?? array();
}

/**
 * Background jobs with retries: $hook (registered with add_action) runs later in a worker; throw
 * to fail it and it runs again after a growing pause (30 s, 2 min, 10 min by default).
 * $opts: delay, attempts, backoff (seconds per retry), timeout, unique, queue. Returns the job id.
 */
function wp_rs_queue_push( $hook, $args = array(), $opts = array() ) {
	$r = __wprs_host( array_merge( array( 'attempts' => 3 ), (array) $opts, array( 'op' => 'queue_push', 'hook' => (string) $hook, 'args' => array_values( (array) $args ) ) ) );
	if ( is_array( $r ) && ! empty( $r['error'] ) ) {
		throw new RuntimeException( $r['error'] );
	}
	return (int) ( $r['id'] ?? 0 );
}

function wp_rs_queue_cancel( $id = 0, $unique = '' ) {
	$r = __wprs_host( array( 'op' => 'queue_cancel', 'id' => (int) $id, 'unique' => (string) $unique ) );
	return (int) ( $r['cancelled'] ?? 0 );
}

// Action Scheduler (WooCommerce's job library) functions, on the RustPress queue.
function __wprs_as_key( $hook, $args, $group ) {
	return 'as:' . md5( $hook . '|' . wp_json_encode( array_values( (array) $args ) ) . '|' . $group );
}

if ( ! function_exists( 'as_enqueue_async_action' ) ) {
	function as_enqueue_async_action( $hook, $args = array(), $group = '', $unique = false, $priority = 10 ) {
		return wp_rs_queue_push( $hook, $args, array( 'queue' => $group, 'unique' => $unique ? __wprs_as_key( $hook, $args, $group ) : '' ) );
	}
	function as_schedule_single_action( $timestamp, $hook, $args = array(), $group = '', $unique = false, $priority = 10 ) {
		return wp_rs_queue_push( $hook, $args, array( 'queue' => $group, 'delay' => max( 0, (int) $timestamp - time() ), 'unique' => $unique ? __wprs_as_key( $hook, $args, $group ) : '' ) );
	}
	function as_unschedule_action( $hook, $args = array(), $group = '' ) {
		return wp_rs_queue_cancel( 0, __wprs_as_key( $hook, $args, $group ) ) > 0 ? 1 : null;
	}
}
