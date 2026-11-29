---
name: seo
description: Search optimisation for content and themes — titles, headings, meta, structured data, links, performance signals. Load when writing content or building templates.
---
# SEO

## Content
- One topic per page; match search intent (answer first, details after).
- Title ≤ 60 chars, primary phrase early, unique per page. Meta description 140–160 chars, a reason to click.
- One `h1` = page topic; `h2/h3` outline the answer. Short paragraphs, descriptive subheads.
- Slugs: short, lowercase, hyphenated, no dates/stop-words unless meaningful.
- Internal links with descriptive anchor text (never "click here"); link new posts from older relevant ones.
- Images: descriptive file names + alt text; compress; width/height set.

## Templates (themes)
- `<title>` from `page_title`; `<meta name="description">` from excerpt on singular views.
- Canonical URL on every page; `noindex` on search results and thin archives.
- Open Graph/Twitter tags: title, description, image (featured image), url.
- JSON-LD: `Article`/`BlogPosting` (headline, datePublished, dateModified, author, image) on posts; `WebSite` + `SearchAction` on home; `BreadcrumbList` on hierarchical pages.
- Semantic HTML (`article`, `time datetime`), clean heading order, crawlable `a[href]` navigation.
- Sitemap at `/sitemap.xml` and robots.txt are built in — don't duplicate.

## Signals
- Fast LCP (< 2.5s): hero image preloaded, no render-blocking JS. CLS < 0.1: reserve media space.
- Mobile-friendly, HTTPS, no intrusive interstitials.
