<?php
/**
 * RustPress plugin SDK for PHP.
 *
 * Prepended automatically to PHP plugins (php -d auto_prepend_file=...), so a plugin written
 * the classic way — add_filter(), add_action(), add_shortcode(), register_rest_route(),
 * register_post_type(), add_menu_page() — runs against the Rust core unchanged.
 *
 * How it works: the core starts PHP with one JSON request (stdin, or the HTTP body when the
 * plugin is served with `php -S`). The plugin file runs and registers its callbacks; when it
 * finishes, this SDK runs the callbacks the request asks for and prints one JSON reply.
 *
 * The SDK lives in rp/, one file per subject, loaded here in order (later files may use
 * what earlier ones define while they load).
 */

if ( defined( 'WP_RS_SDK_LOADED' ) ) {
	return;
}
define( 'WP_RS_SDK_LOADED', true );
define( 'ABSPATH', __DIR__ . '/' );
define( 'WPINC', 'wp-includes' );

require __DIR__ . '/rp/constants.php';
require __DIR__ . '/rp/request.php';
require __DIR__ . '/rp/host.php';
require __DIR__ . '/rp/hooks.php';
require __DIR__ . '/rp/conditionals.php';
require __DIR__ . '/rp/plugin.php';
require __DIR__ . '/rp/registrations.php';
require __DIR__ . '/rp/meta.php';
require __DIR__ . '/rp/options.php';
require __DIR__ . '/rp/db.php';
require __DIR__ . '/rp/posts.php';
require __DIR__ . '/rp/template-tags.php';
require __DIR__ . '/rp/media.php';
require __DIR__ . '/rp/terms.php';
require __DIR__ . '/rp/users.php';
require __DIR__ . '/rp/comments.php';
require __DIR__ . '/rp/auth.php';
require __DIR__ . '/rp/urls.php';
require __DIR__ . '/rp/paths.php';
require __DIR__ . '/rp/formatting.php';
require __DIR__ . '/rp/i18n.php';
require __DIR__ . '/rp/http.php';
require __DIR__ . '/rp/assets.php';
require __DIR__ . '/rp/admin.php';
require __DIR__ . '/rp/settings.php';
require __DIR__ . '/rp/widgets.php';
require __DIR__ . '/rp/rewrite.php';
require __DIR__ . '/rp/jobs.php';
require __DIR__ . '/rp/messages.php';
require __DIR__ . '/rp/files.php';
require __DIR__ . '/rp/rest.php';
require __DIR__ . '/rp/responses.php';
require __DIR__ . '/rp/pluggable.php';
require __DIR__ . '/rp/dispatch.php';
