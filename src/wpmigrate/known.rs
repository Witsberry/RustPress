//! What common WordPress plugins and themes do, how RustPress covers each, and the names their
//! data goes by (options, tables, shortcodes, content types, meta keys). One table, no
//! per-plugin code: detection, `meta_keys` owners and the panel all read it.
//!
//! Coverage: "core" (built in), "bundled" (a plugin that ships with RustPress), "not needed"
//! (what it did is handled another way, said in `how`), "rebuild-light" (rebuild only what the
//! site uses) or "not supported" (not as a whole). Only claim "core" for what the code has.

/// A WordPress plugin (or a theme, in KNOWN_THEMES) and its data. Names are exact, or a prefix
/// when they end in `_` or `-`.
pub struct Known {
    pub slugs: &'static [&'static str],
    pub name: &'static str,
    pub what: &'static str,
    pub coverage: &'static str,
    pub how: &'static str,
    pub options: &'static [&'static str],
    pub tables: &'static [&'static str],
    pub shortcodes: &'static [&'static str],
    pub post_types: &'static [&'static str],
    pub meta: &'static [&'static str],
}

const N: &[&str] = &[];

macro_rules! k {
    ($slugs:expr, $name:expr, $cov:expr, $what:expr, $how:expr, o: $o:expr, t: $t:expr, s: $s:expr, p: $p:expr, m: $m:expr) => {
        Known { slugs: $slugs, name: $name, what: $what, coverage: $cov, how: $how, options: $o, tables: $t, shortcodes: $s, post_types: $p, meta: $m }
    };
}

const SEO_MAP: &str = "Settings › SEO, sitemaps, Open Graph and JSON-LD are built in. Per-page titles, descriptions and noindex convert with propose_wp_conversion (seo); the old meta stays.";
const FIELDS_MAP: &str =
    "Custom fields are built in (declared field boxes, registered meta). Values stay in meta as they are; read_field_definitions maps the field groups to boxes, post types and taxonomies.";
const BUILDER_MAP: &str = "Convert each page (read_builder_data) to blocks and theme templates that look the same; the builder doesn't run.";
const BLOCKS_MAP: &str = "Its blocks are saved in the content as <!-- wp:… --> comments: recreate the blocks used (by name) in the theme or a small plugin; the content stays.";
const FORMS_MAP: &str = "A small sandboxed forms plugin that reads the stored forms (and entries) in place and sends mail through the core (Settings › Email).";
const CACHE_HOW: &str = "Not needed: Settings › Speed has the page cache, minifying and a CDN; no PHP runs to slow pages down.";
const IMAGES_HOW: &str = "Not needed: the core makes the image sizes (Settings › Media; `rp media regenerate` rebuilds them). Compress big originals before upload if needed.";
const SECURITY_HOW: &str = "Not needed: no PHP runs here; sign-in has brute-force limits built in (throttle), plugins can add a second factor through `authenticate`. A firewall or malware scan isn't built in: put one in front (the host or a CDN) if wanted.";
const BACKUP_HOW: &str = "Not needed as a plugin: back up the database with the host's tools and the content folder (`rp backup` packs the themes and plugins).";
const MAIL_HOW: &str = "Settings › Email sends through SMTP: map the host, port, encryption and sender (wp_inventory shows them); the password is never read: the owner types it in.";
const LMS_HOW: &str = "Rebuild the parts used as a RustPress plugin that reads the courses, lessons and progress where they are (posts, meta, its tables).";
const MEMBER_HOW: &str = "Rebuild the rules used (who may see what) as a plugin on `user_has_cap`/content filters, reading the levels and members in place; payments are the owner's choice.";

pub const KNOWN: &[Known] = &[
    // Shop
    k!(&["woocommerce"], "WooCommerce", "rebuild-light", "Shop: products (_price, _sku, _stock, pa_* attributes, variations), cart, checkout, orders (HPOS wc_orders tables or shop_order posts), coupons.", "It can't run here. Rebuild only the shop parts used as a RustPress plugin that reads products (product posts and their meta) and orders (wc_orders tables when HPOS is on, else shop_order posts) in place; payment providers are the owner's choice.", o: &["woocommerce_", "wc_", "_wc_"], t: &["woocommerce_", "wc_", "actionscheduler_"], s: &["woocommerce_", "products", "product", "product_page", "product_category", "product_categories", "add_to_cart", "add_to_cart_url", "shop_messages", "recent_products", "featured_products", "sale_products", "best_selling_products", "top_rated_products"], p: &["product", "product_variation", "shop_order", "shop_order_refund", "shop_coupon", "shop_order_placehold"], m: &["_price", "_regular_price", "_sale_price", "_sku", "_stock", "_stock_status", "_manage_stock", "_product_attributes", "_product_image_gallery", "_downloadable", "_virtual", "_weight", "_length", "_width", "_height", "attribute_", "_order_", "_billing_", "_shipping_", "_customer_user", "_wc_", "total_sales", "_tax_", "_backorders"]),
    k!(&["woocommerce-subscriptions"], "WooCommerce Subscriptions", "rebuild-light", "Recurring orders (shop_subscription).", "Part of the shop rebuild: read the subscriptions in place; renewals need a payment provider the owner chooses.", o: &["woocommerce_subscriptions"], t: N, s: N, p: &["shop_subscription"], m: &["_subscription_", "_schedule_"]),
    k!(&["woocommerce-bookings"], "WooCommerce Bookings", "rebuild-light", "Bookable products and bookings (wc_booking).", "Part of the shop rebuild: read bookings and resources in place.", o: &["wc_bookings"], t: N, s: N, p: &["wc_booking", "bookable_resource", "bookable_person"], m: &["_wc_booking_"]),
    k!(&["woocommerce-memberships"], "WooCommerce Memberships", "rebuild-light", "Members-only content and plans.", MEMBER_HOW, o: &["wc_memberships"], t: N, s: &["wcm_"], p: &["wc_membership_plan", "wc_user_membership"], m: &["_wc_memberships_"]),
    k!(&["easy-digital-downloads", "easy-digital-downloads-pro"], "Easy Digital Downloads", "rebuild-light", "Digital product shop: downloads, orders, customers.", "Rebuild the parts used as a plugin reading downloads (download posts) and the edd_ tables in place.", o: &["edd_"], t: &["edd_"], s: &["downloads", "purchase_link", "download_checkout", "download_history", "purchase_history", "edd_"], p: &["download", "edd_payment", "edd_discount", "edd_log"], m: &["edd_", "_edd_"]),
    // Builders
    k!(&["elementor", "elementor-pro"], "Elementor", "rebuild-light", "Page builder: pages, templates, global colours and fonts (the kit).", "Convert each builder page to blocks and theme templates that look the same (read_builder_data); map the kit's colours and fonts to theme options (elementor_kit).", o: &["elementor_", "_elementor"], t: &["e_"], s: &["elementor-template"], p: &["elementor_library", "elementor_snippet", "elementor_font", "elementor_icons"], m: &["_elementor_"]),
    k!(&["js_composer"], "WPBakery Page Builder", "rebuild-light", "Page builder storing layouts as [vc_*] shortcodes in the content.", BUILDER_MAP, o: &["wpb_", "vc_", "wpb_js_"], t: N, s: &["vc_"], p: &["templatera", "vc_grid_item"], m: &["_wpb_", "_vc_"]),
    k!(&["divi-builder"], "Divi Builder", "rebuild-light", "Page builder storing layouts as [et_pb_*] shortcodes in the content.", BUILDER_MAP, o: &["et_", "divi"], t: N, s: &["et_pb_"], p: &["et_pb_layout", "et_template", "et_header_layout", "et_body_layout", "et_footer_layout"], m: &["_et_"]),
    k!(&["beaver-builder-lite-version", "bb-plugin"], "Beaver Builder", "rebuild-light", "Page builder storing layouts in _fl_builder_data meta.", BUILDER_MAP, o: &["_fl_builder_", "fl_builder_", "fl-builder-"], t: N, s: &["fl_builder_insert_layout"], p: &["fl-builder-template", "fl-theme-layout"], m: &["_fl_builder_"]),
    k!(&["oxygen"], "Oxygen", "rebuild-light", "Site builder storing pages in ct_builder_json / ct_builder_shortcodes meta and templates as ct_template posts.", BUILDER_MAP, o: &["oxygen_", "ct_"], t: N, s: &["ct_", "oxygen"], p: &["ct_template", "oxy_user_library"], m: &["ct_builder_", "ct_other_template", "ct_template_", "_ct_"]),
    k!(&["essential-addons-for-elementor-lite", "essential-addons-elementor"], "Essential Addons for Elementor", "rebuild-light", "Extra Elementor widgets.", "Part of the Elementor conversion: its widgets (eael-*) are read with read_builder_data like the rest.", o: &["eael_"], t: N, s: N, p: N, m: &["_eael_"]),
    k!(&["happy-elementor-addons", "happy-elementor-addons-pro"], "Happy Addons", "rebuild-light", "Extra Elementor widgets.", "Part of the Elementor conversion (ha-* widgets).", o: &["happyaddons_"], t: N, s: N, p: N, m: N),
    k!(&["ultimate-elementor"], "Ultimate Addons for Elementor", "rebuild-light", "Extra Elementor widgets.", "Part of the Elementor conversion (uael-* widgets).", o: &["uael_"], t: N, s: N, p: N, m: N),
    k!(&["jet-elements", "jetsmartfilters", "jet-smart-filters", "jet-blocks", "jet-tabs", "jet-menu"], "JetElements / JetSmartFilters", "rebuild-light", "Crocoblock Elementor widgets and listing filters.", "Part of the Elementor conversion; filters become a small query form over the listing (read_field_definitions shows JetEngine queries).", o: &["jet_", "jet-"], t: &["jet_smart_filters"], s: N, p: &["jet-smart-filters"], m: &["_jet_"]),
    // Blocks
    k!(&["ultimate-addons-for-gutenberg"], "Spectra (UAG)", "rebuild-light", "Extra blocks (uagb/*).", BLOCKS_MAP, o: &["uag_", "uagb_", "spectra_"], t: N, s: N, p: &["spectra-popup"], m: &["_uag_", "_uagb_"]),
    k!(&["kadence-blocks", "kadence-blocks-pro"], "Kadence Blocks", "rebuild-light", "Extra blocks (kadence/*).", BLOCKS_MAP, o: &["kadence_blocks", "kt_"], t: N, s: N, p: &["kadence_form", "kadence_lottie", "kadence_navigation", "kadence_header"], m: &["_kad_", "_kadence_"]),
    k!(&["generateblocks", "generateblocks-pro"], "GenerateBlocks", "rebuild-light", "Layout blocks (generateblocks/*).", BLOCKS_MAP, o: &["generateblocks"], t: N, s: N, p: &["gblocks_templates", "gblocks_global_style"], m: &["_generateblocks_"]),
    k!(&["stackable-ultimate-gutenberg-blocks"], "Stackable", "rebuild-light", "Extra blocks (stackable/*).", BLOCKS_MAP, o: &["stackable_", "stk_"], t: N, s: N, p: N, m: &["_stackable_"]),
    // SEO
    k!(&["wordpress-seo", "wordpress-seo-premium"], "Yoast SEO", "core", "SEO titles and descriptions, sitemaps, schema, breadcrumbs; Premium adds redirects.", SEO_MAP, o: &["wpseo", "wpseo_", "wpseo-"], t: &["yoast_"], s: &["wpseo_breadcrumb"], p: N, m: &["_yoast_wpseo_"]),
    k!(&["seo-by-rank-math", "seo-by-rank-math-pro"], "Rank Math", "core", "SEO titles and descriptions, sitemaps, schema, redirects.", "Settings › SEO is built in; per-page rank_math_* meta and its redirects convert with propose_wp_conversion (seo, redirects).", o: &["rank_math_", "rank-math-", "rank_math"], t: &["rank_math_"], s: N, p: &["rank_math_schema"], m: &["rank_math_"]),
    k!(&["all-in-one-seo-pack", "all-in-one-seo-pack-pro"], "All in One SEO", "core", "SEO titles and descriptions, sitemaps, schema.", SEO_MAP, o: &["aioseo_", "aioseo", "aioseop_"], t: &["aioseo_"], s: N, p: N, m: &["_aioseo_", "_aioseop_"]),
    k!(&["wp-seopress", "wp-seopress-pro"], "SEOPress", "core", "SEO titles and descriptions, sitemaps, redirects.", SEO_MAP, o: &["seopress_", "seopress"], t: &["seopress_"], s: N, p: &["seopress_404", "seopress_schemas"], m: &["_seopress_"]),
    k!(&["autodescription"], "The SEO Framework", "core", "SEO titles and descriptions.", SEO_MAP, o: &["autodescription-", "the_seo_framework"], t: N, s: N, p: N, m: &["_genesis_", "_open_graph_", "_twitter_", "_social_image_", "_tsf_", "redirect", "exclude_local_search", "exclude_from_archive"]),
    k!(&["redirection"], "Redirection", "core", "Redirects and 404 logs.", "Tools › Redirects is built in; its redirection_items convert with propose_wp_conversion (redirects).", o: &["redirection_"], t: &["redirection_"], s: N, p: N, m: N),
    k!(&["safe-redirect-manager"], "Safe Redirect Manager", "core", "Redirects stored as redirect_rule posts.", "Tools › Redirects is built in; its rules convert with propose_wp_conversion (redirects).", o: &["srm_"], t: N, s: N, p: &["redirect_rule"], m: &["_redirect_rule_"]),
    // Fields
    k!(&["advanced-custom-fields", "advanced-custom-fields-pro", "acf"], "Advanced Custom Fields", "core", "Custom fields on posts, pages, terms, users and options pages.", FIELDS_MAP, o: &["acf_", "_acf", "options_", "_options_"], t: N, s: &["acf"], p: &["acf-field-group", "acf-field", "acf-post-type", "acf-taxonomy", "acf-ui-options-page"], m: N),
    k!(&["jet-engine"], "JetEngine", "core", "Custom post types, taxonomies, meta boxes, relations, listings and queries.", "Post types, taxonomies and meta boxes map to the core's (read_field_definitions); relations to post fields; listings to theme templates.", o: &["jet_engine", "jet-engine"], t: &["jet_post_types", "jet_taxonomies", "jet_rel_", "jet_engine_"], s: &["jet_engine"], p: &["jet-engine", "jet-engine-query"], m: N),
    k!(&["meta-box", "meta-box-aio", "mb-custom-post-type", "meta-box-builder"], "Meta Box", "core", "Custom fields (meta boxes), post types, taxonomies.", FIELDS_MAP, o: &["meta_box", "mb_", "rwmb_"], t: &["mb_relationships"], s: &["rwmb_meta"], p: &["meta-box", "mb-post-type", "mb-taxonomy", "mb-relationship", "mb-settings-page"], m: N),
    k!(&["pods"], "Pods", "core", "Custom content types, fields and taxonomies.", FIELDS_MAP, o: &["pods_", "_pods_"], t: &["pods_", "podsrel"], s: &["pods"], p: &["_pods_pod", "_pods_field", "_pods_group", "_pods_template"], m: N),
    k!(&["types", "toolset-blocks"], "Toolset Types", "core", "Custom post types, taxonomies and fields (wpcf-* meta).", FIELDS_MAP, o: &["wpcf-", "wpcf_", "toolset_"], t: &["toolset_"], s: &["types", "wpv-"], p: &["wp-types-group", "wp-types-user-group", "wp-types-term-group", "view", "view-template"], m: &["wpcf-", "_wpcf_", "_wpv_"]),
    k!(&["custom-post-type-ui"], "Custom Post Type UI", "core", "Custom post types and taxonomies.", "Registered post types and taxonomies are built in: read_field_definitions maps cptui_post_types/cptui_taxonomies.", o: &["cptui_"], t: N, s: N, p: N, m: N),
    k!(&["cmb2"], "CMB2", "core", "Meta boxes declared in PHP code.", "The boxes live in the theme's or a plugin's PHP: read_wp_source (search new_cmb2_box) and declare the same fields; values stay in meta.", o: N, t: N, s: N, p: N, m: N),
    k!(&["carbon-fields"], "Carbon Fields", "core", "Fields declared in PHP code (values in _-prefixed meta and options).", "Read the Container::make calls with read_wp_source and declare the same fields; values stay where they are.", o: &["_carbon_", "carbon_fields"], t: N, s: N, p: N, m: N),
    // Forms
    k!(&["contact-form-7"], "Contact Form 7", "rebuild-light", "Contact forms sent by email.", FORMS_MAP, o: &["wpcf7", "wpcf7_"], t: N, s: &["contact-form-7", "contact-form"], p: &["wpcf7_contact_form"], m: &["_form", "_mail", "_messages"]),
    k!(&["wpforms-lite", "wpforms"], "WPForms", "rebuild-light", "Forms and their entries.", FORMS_MAP, o: &["wpforms_", "wpforms"], t: &["wpforms_"], s: &["wpforms"], p: &["wpforms", "wpforms_log"], m: &["wpforms_"]),
    k!(&["gravityforms"], "Gravity Forms", "rebuild-light", "Forms, entries, notifications, add-ons (payments, CRM).", FORMS_MAP, o: &["gform_", "rg_gforms", "gravityforms", "gf_"], t: &["gf_", "rg_"], s: &["gravityform", "gravityforms"], p: N, m: N),
    k!(&["ninja-forms"], "Ninja Forms", "rebuild-light", "Forms and submissions.", FORMS_MAP, o: &["ninja_forms_", "nf_"], t: &["nf3_"], s: &["ninja_form", "ninja_forms"], p: &["nf_sub"], m: &["_form_id", "_field_", "_seq_num"]),
    k!(&["fluentform", "fluentformpro"], "Fluent Forms", "rebuild-light", "Forms and entries.", FORMS_MAP, o: &["fluentform_", "_fluentform_"], t: &["fluentform_"], s: &["fluentform"], p: N, m: N),
    k!(&["formidable", "formidable-pro"], "Formidable Forms", "rebuild-light", "Forms, entries and views.", FORMS_MAP, o: &["frm_", "frmpro_"], t: &["frm_"], s: &["formidable", "frm-"], p: &["frm_display", "frm_form_actions", "frm_styles"], m: N),
    k!(&["forminator"], "Forminator", "rebuild-light", "Forms, polls and quizzes.", FORMS_MAP, o: &["forminator_"], t: &["frmt_"], s: &["forminator_form", "forminator_poll", "forminator_quiz"], p: &["forminator_forms", "forminator_polls", "forminator_quizzes"], m: &["forminator_"]),
    // Multilingual
    k!(&["sitepress-multilingual-cms", "wpml-string-translation"], "WPML", "rebuild-light", "Translated posts and terms linked in icl_translations; string translations.", "Interface translations are built in (Settings › General, languages); content translations aren't: rebuild a small plugin that reads icl_translations in place and links the language versions (hreflang, switcher).", o: &["icl_", "wpml_", "_wpml"], t: &["icl_"], s: &["wpml_language_selector_widget", "wpml_"], p: N, m: &["_wpml_", "_icl_"]),
    k!(&["polylang", "polylang-pro"], "Polylang", "rebuild-light", "Languages as terms (language, term_language) and translation groups (post_translations, term_translations).", "Content translations aren't built in: rebuild a small plugin reading the language and post_translations terms in place (hreflang, switcher).", o: &["polylang", "polylang_", "pll_"], t: N, s: N, p: N, m: &["_pll_"]),
    k!(&["translatepress-multilingual"], "TranslatePress", "rebuild-light", "Translations of rendered text in trp_ tables.", "Rebuild a small plugin that serves the translated strings from the trp_ tables in place, or move them into the content.", o: &["trp_"], t: &["trp_"], s: &["language-switcher"], p: N, m: N),
    // Events, LMS, membership, community
    k!(&["the-events-calendar", "events-calendar-pro"], "The Events Calendar", "rebuild-light", "Events (tribe_events) with venues and organizers; dates in _Event* meta.", "Rebuild the listing and event pages as a theme/plugin over the tribe_events posts and their _Event* meta in place.", o: &["tribe_", "tec_"], t: &["tec_"], s: &["tribe_events", "tribe_"], p: &["tribe_events", "tribe_venue", "tribe_organizer"], m: &["_EventStartDate", "_EventEndDate", "_EventStartDateUTC", "_EventEndDateUTC", "_EventAllDay", "_EventVenueID", "_EventOrganizerID", "_EventCost", "_EventURL", "_EventTimezone", "_VenueAddress", "_VenueCity", "_VenueCountry", "_VenueZip", "_VenuePhone", "_OrganizerEmail", "_OrganizerPhone", "_tribe_"]),
    k!(&["events-manager"], "Events Manager", "rebuild-light", "Events, locations and bookings (em_ tables).", "Rebuild the parts used over the event posts and em_ tables in place.", o: &["dbem_", "em_"], t: &["em_"], s: &["events_list", "event", "locations_list", "event_form"], p: &["event", "location", "event-recurring"], m: &["_event_", "_location_"]),
    k!(&["sfwd-lms"], "LearnDash", "rebuild-light", "Courses, lessons, topics, quizzes, progress.", LMS_HOW, o: &["learndash_", "sfwd_"], t: &["learndash_"], s: &["ld_", "learndash_", "course_"], p: &["sfwd-courses", "sfwd-lessons", "sfwd-topic", "sfwd-quiz", "sfwd-question", "sfwd-certificates", "groups"], m: &["_sfwd-", "_ld_", "ld_", "course_"]),
    k!(&["tutor", "tutor-pro"], "Tutor LMS", "rebuild-light", "Courses, lessons, quizzes, enrolments.", LMS_HOW, o: &["tutor_"], t: &["tutor_"], s: &["tutor_"], p: &["courses", "lesson", "tutor_quiz", "tutor_enrolled", "tutor_assignments"], m: &["_tutor_"]),
    k!(&["lifterlms"], "LifterLMS", "rebuild-light", "Courses, memberships, enrolments.", LMS_HOW, o: &["lifterlms_", "llms_"], t: &["lifterlms_"], s: &["lifterlms_"], p: &["course", "lesson", "llms_quiz", "llms_membership", "llms_order"], m: &["_llms_"]),
    k!(&["memberpress"], "MemberPress", "rebuild-light", "Memberships, rules and transactions.", MEMBER_HOW, o: &["mepr_", "mepr-"], t: &["mepr_"], s: &["mepr-"], p: &["memberpressproduct", "memberpressrule", "memberpressgroup", "mp-reminder"], m: &["_mepr_"]),
    k!(&["paid-memberships-pro"], "Paid Memberships Pro", "rebuild-light", "Membership levels and members (pmpro_ tables).", MEMBER_HOW, o: &["pmpro_"], t: &["pmpro_"], s: &["pmpro_", "membership"], p: N, m: &["_pmpro_"]),
    k!(&["restrict-content", "restrict-content-pro"], "Restrict Content", "rebuild-light", "Members-only content.", MEMBER_HOW, o: &["rcp_"], t: &["rcp_", "restrict_content_pro"], s: &["restrict", "rcp_"], p: N, m: &["rcp_", "_rcp_"]),
    k!(&["ultimate-member"], "Ultimate Member", "rebuild-light", "Member profiles, directories, registration forms.", "Rebuild the parts used (profiles, directory) reading user meta and um_form posts in place; sign-up is the core's.", o: &["um_"], t: &["um_"], s: &["ultimatemember"], p: &["um_form", "um_directory", "um_role"], m: &["um_", "_um_"]),
    k!(&["bbpress"], "bbPress", "rebuild-light", "Forums, topics and replies as posts.", "Rebuild the forum views as a plugin over the forum/topic/reply posts in place.", o: &["_bbp_"], t: N, s: &["bbp-"], p: &["forum", "topic", "reply"], m: &["_bbp_"]),
    k!(&["buddypress"], "BuddyPress", "rebuild-light", "Social network: profiles, activity, groups, messages (bp_ tables).", "A big rebuild: ask the owner which parts are used; the bp_ tables stay in place.", o: &["bp-", "bp_"], t: &["bp_"], s: N, p: &["bp-email"], m: &["_bp_"]),
    // Content
    k!(&["tablepress"], "TablePress", "rebuild-light", "Tables stored as JSON in tablepress_table posts.", "A small block or shortcode that renders the stored table JSON in place.", o: &["tablepress_"], t: N, s: &["table", "table-info"], p: &["tablepress_table"], m: &["_tablepress_"]),
    k!(&["smart-slider-3", "nextend-smart-slider3-pro"], "Smart Slider 3", "rebuild-light", "Sliders in nextend2_ tables.", "Recreate each slider used as a light block (images and captions from its tables).", o: &["n2_", "smart_slider"], t: &["nextend2_"], s: &["smartslider3"], p: N, m: N),
    k!(&["revslider"], "Slider Revolution", "rebuild-light", "Sliders in revslider_ tables.", "Recreate each slider used as a light block; animations become CSS.", o: &["revslider", "rs-"], t: &["revslider_"], s: &["rev_slider"], p: N, m: N),
    k!(&["ml-slider"], "MetaSlider", "rebuild-light", "Slideshows as ml-slider posts.", "Recreate each slideshow used as a light block from its attachments.", o: &["metaslider_", "ms_"], t: N, s: &["metaslider", "ml-slider"], p: &["ml-slider", "ml-slide"], m: &["ml-slider_", "_wp_attachment_image_alt"]),
    k!(&["nextgen-gallery"], "NextGEN Gallery", "rebuild-light", "Galleries in ngg_ tables and gallery folders.", "Import the images into the media library (proposed), then use core galleries.", o: &["ngg_", "photocrati_"], t: &["ngg_"], s: &["ngg", "nggallery", "ngg_images", "imagebrowser", "slideshow", "nggtags"], p: &["ngg_album", "ngg_gallery", "ngg_pictures", "displayed_gallery"], m: N),
    k!(&["envira-gallery-lite", "envira-gallery"], "Envira Gallery", "rebuild-light", "Galleries as envira posts.", "Use core galleries ([gallery], the gallery block) built from the attachments listed in each envira post.", o: &["envira_"], t: N, s: &["envira-gallery"], p: &["envira"], m: &["_eg_"]),
    k!(&["foogallery"], "FooGallery", "rebuild-light", "Galleries as foogallery posts.", "Use core galleries built from each foogallery post's attachments.", o: &["foogallery"], t: N, s: &["foogallery"], p: &["foogallery"], m: &["foogallery_"]),
    k!(&["instagram-feed", "instagram-feed-pro", "custom-facebook-feed", "custom-twitter-feeds", "feeds-for-youtube"], "Smash Balloon feeds", "rebuild-light", "Social feeds (Instagram, Facebook, X, YouTube).", "Needs an account token the owner connects again; rebuild a small block that fetches the feed server-side through the core.", o: &["sb_", "sbi_", "cff_", "ctf_", "sby_"], t: &["sbi_", "cff_", "ctf_"], s: &["instagram-feed", "custom-facebook-feed", "custom-twitter-feeds", "youtube-feed"], p: N, m: N),
    // Marketing, analytics, mail
    k!(&["google-analytics-for-wordpress", "google-analytics-premium"], "MonsterInsights", "rebuild-light", "Google Analytics tag and reports.", "Put the measurement ID (G-…) in the theme's or a small plugin's head output; reports stay in Google Analytics.", o: &["monsterinsights_"], t: N, s: N, p: N, m: N),
    k!(&["google-site-kit"], "Site Kit by Google", "rebuild-light", "Google tags (Analytics, Search Console, AdSense).", "Add the tag IDs to the head through a small plugin; verify Search Console again.", o: &["googlesitekit_"], t: N, s: N, p: N, m: N),
    k!(&["insert-headers-and-footers", "wpcode-premium", "header-footer-code-manager"], "WPCode / Insert Headers and Footers", "rebuild-light", "Header and footer scripts (analytics, pixels), PHP snippets.", "Review each snippet with the owner; tracking tags go in a small plugin's head output. PHP snippets are never copied: rebuild what each does.", o: &["ihaf_", "wpcode_"], t: &["hfcm_"], s: &["wpcode"], p: &["wpcode"], m: N),
    k!(&["mailchimp-for-wp"], "Mailchimp for WP", "rebuild-light", "Newsletter sign-up forms.", "A small form plugin that posts to Mailchimp; the owner enters the API key in its settings (never read here).", o: &["mc4wp_", "mc4wp"], t: N, s: &["mc4wp_form"], p: &["mc4wp-form"], m: N),
    k!(&["pixelyoursite", "pixelyoursite-pro"], "PixelYourSite", "rebuild-light", "Meta/Google/TikTok pixels.", "Add the pixel IDs to the head through a small plugin, with consent if the site asks for it.", o: &["pys_", "pixel_your_site"], t: N, s: N, p: N, m: N),
    k!(&["wp-mail-smtp", "wp-mail-smtp-pro"], "WP Mail SMTP", "core", "Sends mail through SMTP or a mail API.", MAIL_HOW, o: &["wp_mail_smtp", "wp_mail_smtp_"], t: &["wpmailsmtp_"], s: N, p: N, m: N),
    k!(&["fluent-smtp"], "FluentSMTP", "core", "Sends mail through SMTP or a mail API.", MAIL_HOW, o: &["fluentmail-settings", "fluentmail_"], t: &["fsmpt_"], s: N, p: N, m: N),
    k!(&["post-smtp"], "Post SMTP", "core", "Sends mail through SMTP or a mail API.", MAIL_HOW, o: &["postman_options", "postman_"], t: &["post_smtp_"], s: N, p: N, m: N),
    // Covered elsewhere
    k!(&["wp-rocket", "w3-total-cache", "litespeed-cache", "wp-super-cache", "autoptimize", "wp-fastest-cache"], "Caching / speed plugin", "not needed", "Page cache, minifying, CDN.", CACHE_HOW, o: &["wp_rocket", "w3tc_", "litespeed", "wpsupercache", "autoptimize", "wpfc-"], t: &["litespeed_"], s: N, p: N, m: N),
    k!(&["wp-smushit", "ewww-image-optimizer", "shortpixel-image-optimiser", "imagify", "regenerate-thumbnails"], "Image optimiser", "not needed", "Compresses images, makes sizes.", IMAGES_HOW, o: &["wp-smush", "ewww_", "wp-short-pixel", "imagify_"], t: &["smush_", "ewwwio_", "shortpixel_"], s: N, p: N, m: &["wp-smpro-", "ewww_", "_shortpixel_", "_imagify_"]),
    k!(&["wordfence", "sucuri-scanner", "better-wp-security", "ithemes-security-pro", "limit-login-attempts-reloaded", "all-in-one-wp-security-and-firewall", "two-factor", "wp-2fa", "really-simple-ssl"], "Security plugin", "not needed", "Firewall, malware scan, login limits, 2FA, HTTPS.", SECURITY_HOW, o: &["wordfence", "wf_", "sucuriscan", "itsec", "limit_login_", "aiowps_", "wp_2fa", "rsssl_"], t: &["wf", "itsec_", "aiowps_"], s: N, p: N, m: &["_two_factor_", "wp_2fa_"]),
    k!(&["updraftplus", "duplicator", "duplicator-pro", "all-in-one-wp-migration", "backwpup"], "Backup / migration plugin", "not needed", "Backups and site moves.", BACKUP_HOW, o: &["updraft_", "duplicator_", "ai1wm_", "backwpup"], t: &["duplicator_"], s: N, p: N, m: N),
    k!(&["akismet"], "Akismet", "rebuild-light", "Comment spam filter.", "Not built in: comments can be held and marked spam; a small plugin on preprocess_comment can call Akismet with a key the owner enters.", o: &["akismet_", "wordpress_api_key"], t: N, s: N, p: N, m: &["akismet_"]),
    k!(&["classic-editor", "classic-widgets"], "Classic Editor / Widgets", "not needed", "Old editor screens.", "Not needed: RustPress has its own editor and widgets screens; content stays as it is.", o: &["classic-editor-"], t: N, s: N, p: N, m: N),
    k!(&["duplicate-post", "duplicate-page"], "Duplicate Post", "rebuild-light", "A \"Copy\" link on posts.", "A tiny plugin adding the row action (post_row_actions) that copies a post as a draft.", o: &["duplicate_post_"], t: N, s: N, p: N, m: &["_dp_original"]),
    k!(&["user-role-editor", "members"], "Role editor", "rebuild-light", "Custom roles and capabilities.", "The roles stay in the wp_user_roles option, which the core reads; editing them needs a small settings plugin.", o: &["user_role_editor", "ure_", "members_"], t: N, s: &["members_"], p: N, m: N),
    k!(&["cookie-law-info", "complianz-gdpr", "complianz-gdpr-premium", "cookie-notice"], "Cookie consent", "rebuild-light", "Cookie banner and script blocking.", "Not built in: a small plugin showing the banner and holding back tracking tags until consent.", o: &["cookielawinfo", "cky_", "complianz", "cmplz_", "cookie_notice"], t: &["cky_", "cmplz_"], s: &["cookie_", "cmplz-"], p: &["cookielawinfo", "cmplz-dataleak", "cmplz-processing"], m: N),
    k!(&["jetpack"], "Jetpack", "not supported", "Many modules: stats, related posts, sharing, CDN, security, forms.", "Not as a whole. Check which modules are on (jetpack_active_modules) and cover each one: the core (sitemaps, SEO, image sizes, speed) or a small plugin.", o: &["jetpack", "jetpack_"], t: &["jetpack_"], s: &["jetpack_", "contact-field"], p: &["jetpack-portfolio", "jetpack-testimonial", "feedback"], m: &["_jetpack_"]),
];

/// Themes that carry plugin features or a builder inside them.
pub const KNOWN_THEMES: &[Known] = &[
    k!(&["astra"], "Astra", "rebuild-light", "Light theme with Customizer settings (astra-settings); Astra Pro adds hooks, mega menus.", "Recreate the look as a RustPress theme; map astra-settings colours, fonts and layout to theme options.", o: &["astra-settings", "astra_", "_astra"], t: N, s: N, p: &["astra-advanced-hook", "astra_adv_header"], m: &["ast-", "site-sidebar-layout", "site-content-layout", "_astra_"]),
    k!(&["generatepress"], "GeneratePress", "rebuild-light", "Light theme (generate_settings); GP Premium adds Elements (hooks, layouts).", "Recreate the look; map generate_settings; GP Elements (gp_elements posts) become template parts.", o: &["generate_", "gp_"], t: N, s: N, p: &["gp_elements"], m: &["_generate_", "_gp_"]),
    k!(&["kadence"], "Kadence", "rebuild-light", "Theme with Customizer settings (theme_mods); Kadence Pro adds header/footer builders.", "Recreate the look; map theme_mods_kadence colours (palette in kadence_global_palette), fonts and header layout.", o: &["kadence_", "theme_mods_kadence"], t: N, s: N, p: &["kadence_element", "kadence_conversions"], m: &["_kad_"]),
    k!(&["oceanwp"], "OceanWP", "rebuild-light", "Theme with Customizer settings; Ocean Extra adds metaboxes and widgets.", "Recreate the look from theme_mods_oceanwp; ocean_* page meta (layouts) maps to templates.", o: &["oceanwp_", "ocean_", "theme_mods_oceanwp"], t: N, s: &["oceanwp_"], p: &["oceanwp_library"], m: &["ocean_"]),
    k!(&["hello-elementor"], "Hello Elementor", "rebuild-light", "Blank theme for Elementor; the look lives in Elementor.", "Recreate the look from the Elementor kit (elementor_kit) and pages.", o: N, t: N, s: N, p: N, m: N),
    k!(&["Divi", "divi", "Extra", "extra"], "Divi", "rebuild-light", "Theme with the Divi Builder ([et_pb_*] shortcodes, et_divi options, Theme Builder layouts).", "Recreate the look; convert pages (read_builder_data divi) and Theme Builder layouts (et_template posts) to templates.", o: &["et_divi", "et_", "divi_"], t: N, s: &["et_pb_"], p: &["et_pb_layout", "et_template", "et_header_layout", "et_body_layout", "et_footer_layout", "project"], m: &["_et_"]),
    k!(&["Avada", "avada"], "Avada", "rebuild-light", "Theme with Fusion Builder ([fusion_*] shortcodes), Fusion Core (portfolio, FAQ, slides) and fusion_options.", "Recreate the look from fusion_options; convert pages (read_builder_data avada); portfolio/FAQ posts stay and get templates.", o: &["fusion_options", "avada_", "fusion_", "awb_"], t: &["fusion_"], s: &["fusion_"], p: &["avada_portfolio", "avada_faq", "slide", "fusion_template", "fusion_element", "awb_off_canvas", "fusion_icons"], m: &["_fusion", "pyre_", "fusion_builder_status", "_awb_"]),
    k!(&["enfold"], "Enfold", "rebuild-light", "Theme with the Avia Layout Builder ([av_*] shortcodes).", "Recreate the look from avia_options_enfold; convert pages (read_builder_data enfold).", o: &["avia_options_", "avia_"], t: N, s: &["av_"], p: &["portfolio", "alb_custom_layout"], m: &["_aviaLayoutBuilder_active", "_avia_", "_aviaLayoutBuilderCleanData"]),
    k!(&["flatsome"], "Flatsome", "rebuild-light", "Shop theme with UX Builder ([ux_*] shortcodes) and theme_mods.", "Recreate the look from theme_mods_flatsome; convert pages (read_builder_data flatsome); blocks (blocks posts) become template parts.", o: &["theme_mods_flatsome", "flatsome_"], t: N, s: &["ux_", "section", "row", "col", "block", "featured_box", "button", "gap", "title"], p: &["blocks", "featured_item"], m: &["_flatsome_", "_footer", "_header"]),
    k!(&["betheme"], "BeTheme", "rebuild-light", "Theme with Muffin Builder (mfn-page-items meta).", "Recreate the look from betheme options; convert pages (read_builder_data betheme).", o: &["betheme", "mfn-"], t: N, s: &["mfn_"], p: &["portfolio", "slide", "template", "offer", "testimonial", "client"], m: &["mfn-page-items", "mfn-post-", "mfn-builder-"]),
    k!(&["x", "pro"], "X / Pro (Cornerstone)", "rebuild-light", "Theme with Cornerstone (_cornerstone_data meta).", "Recreate the look; convert pages (read_builder_data cornerstone).", o: &["cornerstone_", "x_", "cs_"], t: N, s: &["cs_", "x_"], p: &["cs_template", "cs_global_block", "cs_user_templates"], m: &["_cornerstone_data", "_cornerstone_", "_cs_"]),
    k!(&["jupiter", "jupiterx"], "Jupiter", "rebuild-light", "Theme with mk_* shortcodes (Jupiter) or Elementor (JupiterX).", "Recreate the look; mk_* shortcodes convert like WPBakery (read_builder_data wpbakery).", o: &["mk_", "jupiterx", "jupiter_"], t: N, s: &["mk_"], p: &["portfolio", "mk_", "jupiterx-"], m: &["_mk_", "_jupiterx_"]),
    k!(&["dt-the7", "the7"], "The7", "rebuild-light", "Theme with dt_* shortcodes (with WPBakery or Elementor).", "Recreate the look from the7 options; dt_* shortcodes convert like WPBakery.", o: &["the7", "dt_"], t: N, s: &["dt_"], p: &["dt_portfolio", "dt_testimonials", "dt_team", "dt_logos", "dt_benefits", "dt_gallery", "dt_slideshow"], m: &["_dt_"]),
    k!(&["salient"], "Salient", "rebuild-light", "Theme with nectar_* shortcodes on a bundled WPBakery.", "Recreate the look from salient_redux; nectar_* and vc_* convert (read_builder_data salient).", o: &["salient_redux", "salient_", "nectar_"], t: N, s: &["nectar_", "vc_"], p: &["portfolio", "nectar_slider", "home_slider"], m: &["_nectar_"]),
    k!(&["Newspaper", "newspaper", "Newsmag"], "Newspaper (tagDiv)", "rebuild-light", "News theme with tagDiv Composer (td_* shortcodes, tdc_ content) and td_ options.", "Recreate the look from td_011 options; td_* blocks convert (read_builder_data newspaper).", o: &["td_", "tds_", "tdc_"], t: N, s: &["td_", "tdc_", "tdm_", "tdb_", "vc_"], p: &["tdb_templates", "tdc-review-criteria"], m: &["td_", "tdc_", "_td_"]),
    k!(&["bridge"], "Bridge (Qode)", "rebuild-light", "Theme with qode_* options and shortcodes on WPBakery.", "Recreate the look from qode_options_proya; qode/vc shortcodes convert like WPBakery.", o: &["qode_"], t: N, s: &["qode_", "vc_", "no_"], p: &["portfolio_page", "slides", "carousels", "testimonials"], m: &["qode_", "_qode_"]),
    k!(&["porto"], "Porto", "rebuild-light", "Shop theme with porto_* shortcodes and options.", "Recreate the look from porto_settings; porto_* shortcodes convert like WPBakery.", o: &["porto_"], t: N, s: &["porto_"], p: &["portfolio", "member", "faq", "event", "porto_builder"], m: &["porto_", "_porto_"]),
    k!(&["woodmart"], "Woodmart", "rebuild-light", "Shop theme with woodmart_* options and its own blocks.", "Recreate the look from xts-woodmart-options; layouts (woodmart_layout) become templates.", o: &["xts-woodmart-", "woodmart_"], t: N, s: &["woodmart_", "html_block"], p: &["cms_block", "woodmart_layout", "woodmart_slide", "woodmart_sidebar"], m: &["_woodmart_"]),
    k!(&["Impreza", "impreza"], "Impreza", "rebuild-light", "Theme with us_* shortcodes (Live Builder) and usof_options.", "Recreate the look from usof_options_Impreza; us_* shortcodes convert (read_builder_data impreza).", o: &["usof_options", "us_"], t: N, s: &["us_", "vc_"], p: &["us_portfolio", "us_page_block", "us_content_template", "us_header", "us_grid_layout", "us_testimonial"], m: &["us_", "_us_"]),
    k!(&["uncode"], "Uncode", "rebuild-light", "Theme with uncode_* options on a bundled WPBakery.", "Recreate the look from uncode options; vc_* convert like WPBakery.", o: &["uncode", "ot-"], t: N, s: &["uncode_", "vc_"], p: &["portfolio", "uncodeblock", "uncode_gallery"], m: &["_uncode_"]),
    k!(&["bb-theme"], "Beaver Builder Theme", "rebuild-light", "Theme for Beaver Builder (fl_ theme mods).", "Recreate the look from theme_mods_bb-theme; pages convert like Beaver Builder.", o: &["fl-theme", "theme_mods_bb-theme"], t: N, s: N, p: N, m: &["_fl_"]),
    k!(&["kalium"], "Kalium", "rebuild-light", "Portfolio theme with laborator options.", "Recreate the look from its options; portfolio posts get templates.", o: &["kalium_", "laborator_"], t: N, s: &["lab_"], p: &["portfolio"], m: &["_kalium_"]),
    k!(&["bricks"], "Bricks", "rebuild-light", "A theme that is a builder: pages in _bricks_page_content_2 meta, templates as bricks_template.", "Recreate the look; convert pages (read_builder_data bricks) and templates (header, footer) to template parts.", o: &["bricks_"], t: N, s: N, p: &["bricks_template"], m: &["_bricks_"]),
];

/// The KNOWN entry for a plugin slug.
pub fn known(slug: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.slugs.contains(&slug))
}

/// The KNOWN_THEMES entry for a theme folder (or its parent's).
pub fn known_theme(slug: &str) -> Option<&'static Known> {
    KNOWN_THEMES.iter().find(|k| k.slugs.contains(&slug))
}

/// `name` matches one of `patterns`: exactly, or by prefix for a pattern ending in `_` or `-`.
pub fn matches_any(name: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| name == *p || ((p.ends_with('_') || p.ends_with('-')) && name.starts_with(p)))
}

/// Meta keys WordPress itself keeps.
const WP_META: &[&str] = &[
    "_edit_lock",
    "_edit_last",
    "_thumbnail_id",
    "_wp_",
    "_menu_item_",
    "_oembed_",
    "_pingme",
    "_encloseme",
    "_trackbackme",
    "_customize_",
    "enclosure",
    "session_tokens",
    "wp_",
    "nickname",
    "first_name",
    "last_name",
    "description",
    "rich_editing",
    "syntax_highlighting",
    "comment_shortcuts",
    "admin_color",
    "use_ssl",
    "show_admin_bar_front",
    "locale",
    "dismissed_wp_pointers",
    "show_welcome_panel",
    "last_update",
    "community-events-location",
    "closedpostboxes_",
    "metaboxhidden_",
    "manageedit-",
    "screen_layout_",
    "meta-box-order_",
    "nav_menu_recently_edited",
    "managenav-menuscolumnshidden",
];

/// Who a meta key probably belongs to (by the names in KNOWN and KNOWN_THEMES).
pub fn meta_owner(key: &str) -> Option<&'static str> {
    if matches_any(key, WP_META) {
        return Some("WordPress");
    }
    KNOWN.iter().chain(KNOWN_THEMES.iter()).find(|k| matches_any(key, k.meta) || (key.len() > 1 && matches_any(key, k.options) && k.options.iter().any(|o| o.len() >= 4))).map(|k| k.name)
}
