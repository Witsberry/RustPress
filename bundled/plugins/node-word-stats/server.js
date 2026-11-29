// A RustPress plugin written in JavaScript and served over HTTP (runtime "http").
const wp = require(process.env.WP_RS_SDK + '/js/wp-plugin.js')();

const count = (html) => String(html || '').replace(/<[^>]*>/g, ' ').split(/\s+/).filter(Boolean).length;

// [word_count] → words in the whole site.
wp.addShortcode('word_count', async () => {
  const posts = (await wp.api('GET', '/wp/v2/posts?per_page=100')) || [];
  const total = posts.reduce((n, p) => n + count(p.content && p.content.rendered), 0);
  return `<span class="word-count">${total.toLocaleString('en-US')} words published so far</span>`;
});

// GET /rp-json/stats/v1/words
wp.registerRestRoute('stats/v1', '/words', {
  methods: 'GET',
  callback: async () => {
    const posts = (await wp.api('GET', '/wp/v2/posts?per_page=100')) || [];
    const perPost = posts.map((p) => ({ id: p.id, title: p.title.rendered, words: count(p.content.rendered) }));
    return { total: perPost.reduce((n, p) => n + p.words, 0), posts: perPost };
  },
});

wp.run();
