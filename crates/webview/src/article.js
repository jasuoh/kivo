// Runs in Suvo's isolated world of a page (see ask.rs), called with "readable" or "article".
// Reads only: nothing on the page changes. As in ask.js everything goes through the prototypes,
// because an element named "title" hides `document.title` here too.
(what) => {
  const getter = (type, name) => {
    const { get } = Object.getOwnPropertyDescriptor(type.prototype, name);
    return (of) => get.call(of);
  };
  const method = (type, name) => {
    const f = type.prototype[name];
    return (of, ...args) => f.apply(of, args);
  };
  const nodeType = getter(Node, "nodeType");
  const textOf = getter(Node, "textContent");
  const childrenOf = getter(Node, "childNodes");
  const nameOf = getter(Element, "localName");
  const shadowOf = getter(Element, "shadowRoot");
  const assigned = method(HTMLSlotElement, "assignedNodes");
  const attribute = method(Element, "getAttribute");
  const matches = method(Element, "matches");
  const visible = method(Element, "checkVisibility");
  const all = method(Document, "querySelectorAll");
  const first = method(Document, "querySelector");
  const href = getter(HTMLAnchorElement, "href");
  const rootOf = getter(Document, "documentElement");
  const tidy = (text) => text.replace(/\s+/g, " ").trim();

  // Whether the page has enough running text: Firefox's rule of thumb. It runs after every load, so
  // it looks at no styles but those of long paragraphs.
  const readable = () => {
    let score = 0;
    for (const p of all(document, "p, pre")) {
      const length = tidy(textOf(p)).length;
      if (length < 140 || matches(p, "li p") || !visible(p)) continue;
      score += Math.sqrt(length - 140);
      if (score > 20) return true;
    }
    return false;
  };
  if (what === "readable") return { readable: readable() };

  // Never part of the text.
  const DROPPED =
    "script, style, noscript, template, nav, aside, footer, form, button, input, select, textarea," +
    " iframe, frame, object, embed, video, audio, canvas, svg, math, img, picture, dialog, menu," +
    " [hidden], [aria-hidden=true i], [role=navigation i], [role=complementary i], [role=dialog i]," +
    " [role=contentinfo i], [role=search i], [role=banner i]";
  // What sites put around or into an article, by the names they give it.
  const CLUTTER =
    /(^|[-_\s])(comments?|disqus|share|sharing|social|related|recommend(ed|ations?)?|newsletter|subscribe|promo|advert(isement)?|ads?|sponsor(ed)?|cookies?|consent|breadcrumbs?|sidebar|toolbar|pagination|pager|navbox|editsection|toc|skip-link|print-only)($|[-_\s])/i;
  const INLINE = new Set([
    "a", "abbr", "b", "cite", "code", "del", "em", "i", "ins", "kbd", "mark", "q", "s", "samp", "small",
    "strong", "sub", "sup", "u", "var", "br",
  ]);
  const BLOCK = new Set([
    "p", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre", "ul", "ol", "li", "dl", "dt", "dd", "table",
    "caption", "thead", "tbody", "tfoot", "tr", "th", "td", "figure", "figcaption", "hr",
  ]);
  // Only these belong into them; text between them is white space of the source.
  const ONLY = {
    ul: ["li"], ol: ["li"], dl: ["dt", "dd"], tr: ["th", "td"],
    table: ["caption", "thead", "tbody", "tfoot", "tr"], thead: ["tr"], tbody: ["tr"], tfoot: ["tr"],
  };
  const DEEPEST = 40;
  const MOST_NODES = 200000;
  const MOST_TEXT = 250000;

  const kids = (node) => {
    if (nodeType(node) === 1) {
      if (nameOf(node) === "slot") {
        const slotted = assigned(node, { flatten: true });
        if (slotted.length) return slotted;
      }
      return childrenOf(shadowOf(node) ?? node);
    }
    return childrenOf(node);
  };
  const shown = (el) => {
    if (matches(el, DROPPED)) return false;
    const style = getComputedStyle(el);
    return style.display !== "none" && style.visibility === "visible";
  };
  const cluttered = (el) =>
    CLUTTER.test(attribute(el, "class") ?? "") || CLUTTER.test(attribute(el, "id") ?? "");

  // How much text an element shows: all of it, in links, and in paragraphs worth reading.
  const sizes = new Map();
  let nodes = 0;
  const measure = (el, depth, inLink) => {
    const size = { text: 0, links: 0, good: 0 };
    const link = inLink || matches(el, "a[href]");
    for (const node of kids(el)) {
      if (++nodes > MOST_NODES) break;
      const type = nodeType(node);
      if (type === 3) {
        const length = tidy(textOf(node)).length;
        size.text += length;
        if (link) size.links += length;
      } else if (type === 1 && depth < 200 && shown(node)) {
        const inner = measure(node, depth + 1, link);
        const extra = cluttered(node) && !matches(node, "html, body, main, article");
        size.text += inner.text;
        size.links += inner.links;
        if (!extra) size.good += inner.good;
      }
    }
    // A `div` with text of its own counts too: many pages have no paragraphs.
    const own = matches(el, "p, pre, blockquote, li, dd, td, div, section, article") && !size.good;
    if (own && size.text >= 60 && size.links < size.text / 2) size.good = size.text;
    sizes.set(el, size);
    return size;
  };

  // The smallest element that holds most of the good text; an `article` or `main` with a good part
  // of it wins, since a page of comments can be longer than what they are about.
  const find = () => {
    const top = first(document, "body");
    if (!top || !shown(top)) return null;
    measure(top, 0, false);
    const good = (el) => sizes.get(el)?.good ?? 0;
    const most = (selector, share) => {
      let best = null;
      for (const el of all(document, selector)) if (good(el) > good(best)) best = el;
      return best && good(best) >= good(top) * share ? best : null;
    };
    let root = most("[itemprop~=articleBody]", 0.5) ?? most("article, [role=article i]", 0.5)
      ?? most("main, [role=main i]", 0.3) ?? top;
    for (;;) {
      const next = [...kids(root)].find((el) =>
        nodeType(el) === 1 && !BLOCK.has(nameOf(el)) && good(el) >= good(root) * 0.8);
      if (!next) return good(root) >= 200 ? root : null;
      root = next;
    }
  };

  const root = find();
  if (!root) return { article: null };

  const meta = (selector) => tidy(attribute(first(document, selector) ?? root, "content") ?? "");
  const documentTitle = tidy(getter(Document, "title")(document));
  const headings = [...all(document, "h1")].filter((h) => visible(h)).map((h) => tidy(textOf(h))).filter(Boolean);
  const heading = headings.length === 1 ? headings[0] : headings.find((h) => documentTitle.includes(h));
  const title = heading || meta("meta[property='og:title']") || documentTitle;
  const author = meta("meta[name=author i]");
  const byline = /^https?:/i.test(author) ? "" : author;

  const here = location.href.split("#")[0];
  let left = MOST_TEXT;
  const inline = (list) => list.every((n) => typeof n === "string" || INLINE.has(n[0]));
  const blank = (node) => typeof node === "string" ? !node.trim() : node[0] === "br";

  // Text and inline elements that stand alone become a paragraph.
  const grouped = (list) => {
    const out = [];
    let run = [];
    const end = () => {
      if (run.some((node) => !blank(node))) out.push(["p", {}, ...run]);
      run = [];
    };
    for (const node of list) {
      if (typeof node === "string" || INLINE.has(node[0])) run.push(node);
      else {
        end();
        out.push(node);
      }
    }
    end();
    return out;
  };

  // The children of `el` as text and [name, attributes, ...children].
  const read = (el, depth, pre) => {
    const out = [];
    for (const node of kids(el)) {
      if (left <= 0) break;
      const type = nodeType(node);
      if (type === 3) {
        const raw = textOf(node);
        const text = (pre ? raw : raw.replace(/\s+/g, " ")).slice(0, left);
        left -= text.trim().length;
        if (text && typeof out.at(-1) === "string") out.push(out.pop() + text);
        else if (text) out.push(text);
      }
      if (type !== 1 || depth > DEEPEST || !shown(node)) continue;
      const size = sizes.get(node) ?? { text: 0, links: 0, good: 0 };
      if (cluttered(node) && size.good < sizes.get(root).good / 2) continue;
      let name = nameOf(node);
      if (name === "br" || name === "hr") {
        out.push([name, {}]);
        continue;
      }
      if (name === "h1") {
        if (tidy(textOf(node)) === title) continue;
        name = "h2";
      }
      // A menu in the middle of the text.
      const menu = ["ul", "ol", "div", "section"].includes(name) && !size.good;
      if (menu && size.text && size.links > size.text * 0.8) continue;
      // The sign that links to a heading.
      if (name === "a" && /^[#¶§]?$/.test(tidy(textOf(node)))) continue;
      const inner = read(node, depth + 1, pre || name === "pre");
      if (inner.every(blank)) {
        // The space between two words can be in an element of its own.
        if (inner.length && !BLOCK.has(name)) out.push(" ");
        else if (name === "td" || name === "th") out.push([name, {}]);
        continue;
      }
      if (name === "a") {
        const target = matches(node, "a[href]") && node instanceof HTMLAnchorElement ? href(node) : "";
        // A place on this page is not in the reader.
        const elsewhere = /^https?:/i.test(target) && target.split("#")[0] !== here;
        if (elsewhere && inline(inner)) out.push(["a", { href: target }, ...inner]);
        else out.push(...inner);
      } else if (INLINE.has(name)) {
        if (inline(inner)) out.push([name, {}, ...inner]);
        else out.push(...inner);
      } else if (ONLY[name]) {
        const fits = inner.filter((n) => typeof n !== "string" && ONLY[name].includes(n[0]));
        if (fits.length) out.push([name, {}, ...fits]);
        else out.push(...grouped(inner));
      } else if (name === "p" || /^h\d$/.test(name) || name === "pre") {
        if (inline(inner)) out.push([name, {}, ...inner]);
        else out.push(...grouped(inner));
      } else if (BLOCK.has(name)) {
        out.push([name, {}, ...(inline(inner) && name !== "blockquote" ? inner : grouped(inner))]);
      } else {
        // `display: contents` and unknown elements in a line of text count as text.
        const flows = getComputedStyle(node).display.startsWith("inline");
        out.push(...(flows && inline(inner) ? inner : grouped(inner)));
      }
    }
    return out;
  };
  const body = grouped(read(root, 0, false));
  if (!body.length) return { article: null };
  return {
    article: {
      title,
      byline,
      lang: attribute(rootOf(document), "lang") ?? "",
      rtl: getComputedStyle(root).direction === "rtl",
      cut: left <= 0,
      body,
    },
  };
}
