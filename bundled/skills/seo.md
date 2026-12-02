---
name: seo
description: Search optimisation: titles, meta, headings, slugs, links, images, what the core already prints. Load when writing content or building templates.
---
# SEO

## Content
- One topic per page; match search intent (answer first, details after).
- Title ≤ 60 chars, primary phrase early, unique. Meta description 140–160 chars, a reason to click (set per page in its "Search & sharing" box).
- One `h1` = page topic; `h2/h3` outline the answer. Short paragraphs, descriptive subheads.
- Slugs: short, lowercase, hyphenated; no dates or stop-words unless meaningful.
- Internal links with descriptive anchors (never "click here"); link new posts from older relevant ones.
- Images: descriptive file names and alt text, compressed, width/height set.

## Built into the core: never duplicate in a theme
`{{ wp_head }}` prints the description, canonical, robots (noindex on search results and 404 by default), Open Graph, Twitter cards and a JSON-LD `@graph` (WebSite + SearchAction, Organization/Person/LocalBusiness, WebPage, BlogPosting, BreadcrumbList) from Settings › SEO and each page's "Search & sharing" box. `/sitemap.xml`, robots.txt, /llms.txt and `/page.md` versions exist. Extra structured data (Product, Event, Recipe, FAQ…) is a plugin adding nodes through the `rp_schema_graph` filter.

## Templates
- `<title>{{ page_title }}</title>`.
- Semantic HTML (`article`, `time datetime`), clean heading order, crawlable `a[href]` navigation.

## Signals
- LCP < 2.5s: hero image preloaded, no render-blocking JS. CLS < 0.1: reserve media space.
- Mobile-friendly, HTTPS, no intrusive interstitials.
