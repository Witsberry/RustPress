<?php
/*
 * Email, realtime messages and admin notifications.
 *
 * Part of the RustPress PHP SDK, loaded in order by ../wp-plugin.php.
 */

/**
 * Send email through the site's mail settings (needs the "mail" permission). The message is
 * queued and sent in the background with retries; true means it was accepted.
 */
function __wprs_pluggable_wp_mail( $to, $subject, $message, $headers = '', $attachments = array() ) {
	$reply = '';
	$html  = false;
	$cc    = array();
	$bcc   = array();
	foreach ( (array) $headers as $h ) {
		foreach ( preg_split( '/\r?\n/', (string) $h ) as $line ) {
			if ( stripos( $line, 'cc:' ) === 0 ) {
				$cc[] = trim( substr( $line, 3 ) );
			} elseif ( stripos( $line, 'bcc:' ) === 0 ) {
				$bcc[] = trim( substr( $line, 4 ) );
			} elseif ( stripos( $line, 'reply-to:' ) === 0 ) {
				$reply = trim( substr( $line, 9 ) );
			} elseif ( stripos( $line, 'content-type:' ) === 0 && stripos( $line, 'text/html' ) !== false ) {
				$html = true;
			}
		}
	}
	$html = 'text/html' === apply_filters( 'wp_mail_content_type', $html ? 'text/html' : 'text/plain' );
	// Attachments: the plugin's private files (a path under them, or relative to them).
	$files = array();
	foreach ( (array) $attachments as $a ) {
		$a = (string) $a;
		$at = strpos( $a, '/plugin-files/' );
		if ( false !== $at ) {
			$a = substr( $a, $at + 14 );
			$a = substr( $a, strpos( $a, '/' ) + 1 );
		}
		$files[] = ltrim( $a, '/' );
	}
	$args = array( 'op' => 'mail', 'to' => implode( ',', (array) $to ), 'cc' => implode( ',', $cc ), 'bcc' => implode( ',', $bcc ), 'subject' => (string) $subject, 'reply_to' => $reply, 'attachments' => $files );
	if ( $html ) {
		$args['message'] = '';
		$args['html']    = (string) $message;
	} else {
		$args['message'] = (string) $message;
	}
	$r = __wprs_host( $args );
	return ! empty( $r['ok'] );
}

/**
 * Realtime: send an event to browsers on one of the plugin's own channels ('<slug>-…',
 * 'private-<slug>-…', 'presence-<slug>-…') of a realtime app (Settings › Realtime; '' = the first).
 * Returns true, or a WP_Error-like array with 'error'.
 */
function rp_realtime_publish( $channel, $event, $data = null, $app_id = '' ) {
	$r = __wprs_host( array( 'op' => 'realtime_publish', 'app' => (string) $app_id, 'channel' => (string) $channel, 'event' => (string) $event, 'data' => $data ) );
	return empty( $r['error'] ) ? true : $r;
}

/** A notification in the admin bell for administrators; $group replaces an earlier one with the same group. */
function rp_notify_admins( $title, $body = '', $url = '', $group = null ) {
	$op = array( 'op' => 'notify', 'title' => (string) $title, 'body' => (string) $body, 'url' => (string) $url );
	if ( null !== $group ) {
		$op['group'] = (string) $group;
	}
	$r = __wprs_host( $op );
	return empty( $r['error'] );
}
