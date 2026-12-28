// Runs in Suvo's isolated world of a page (see ask.rs), called with what to ask and a number.
// The world has its own built-in functions, which the page cannot replace. But an element named
// "activeElement" still hides `document.activeElement` here, so everything goes through the
// prototypes.
(what, number) => {
  const getter = (type, name) => {
    const { get } = Object.getOwnPropertyDescriptor(type.prototype, name);
    return (of) => get.call(of);
  };
  const method = (type, name) => {
    const f = type.prototype[name];
    return (of, ...args) => f.apply(of, args);
  };
  const parentOf = getter(Node, "parentNode");
  const connected = getter(Node, "isConnected");
  const textOf = getter(Node, "textContent");
  const nameOf = getter(Element, "localName");
  const shadowOf = getter(Element, "shadowRoot");
  const slotOf = getter(Element, "assignedSlot");
  const assigned = method(HTMLSlotElement, "assignedNodes");
  const zoomOf = getter(Element, "currentCSSZoom");
  const width = getter(HTMLElement, "offsetWidth");
  const height = getter(HTMLElement, "offsetHeight");
  const attribute = method(Element, "getAttribute");
  const matches = method(Element, "matches");
  const closest = method(Element, "closest");
  const childrenOf = getter(Node, "childNodes");
  const boxes = method(Element, "getClientRects");
  const outerBox = method(Element, "getBoundingClientRect");
  const leftBorder = getter(Element, "clientLeft");
  const topBorder = getter(Element, "clientTop");
  const hostOf = getter(ShadowRoot, "host");
  const designMode = getter(Document, "designMode");
  const nodeType = getter(Node, "nodeType");
  const either = (inDocument, inShadow) => (root, ...args) =>
    (nodeType(root) === 9 ? inDocument : inShadow)(root, ...args);
  const activeIn = either(getter(Document, "activeElement"), getter(ShadowRoot, "activeElement"));
  const at = either(method(Document, "elementFromPoint"), method(ShadowRoot, "elementFromPoint"));
  const all = either(method(Document, "querySelectorAll"), method(DocumentFragment, "querySelectorAll"));

  // The document inside a frame; undefined for another element, null for a frame from another site.
  const frames = { iframe: HTMLIFrameElement, frame: HTMLFrameElement };
  const inside = (el) => {
    const type = frames[nameOf(el)];
    if (!type) return undefined;
    try {
      return getter(type, "contentDocument")(el);
    } catch {
      return null;
    }
  };
  const editable = (el) => {
    try {
      return getter(HTMLElement, "isContentEditable")(el);
    } catch {
      return false; // SVG and MathML.
    }
  };

  // The focused element, inside open shadow roots too.
  const focused = (root) => {
    const el = activeIn(root);
    const shadow = el && shadowOf(el);
    return (shadow && focused(shadow)) || el;
  };

  const PLAIN =
    "a[href], button, summary, input:is([type=button i], [type=checkbox i], [type=radio i]," +
    " [type=submit i], [type=reset i], [type=image i], [type=file i], [type=color i]), img";

  // Lists what is not a text field; an unknown element may hide one in a closed shadow root.
  // A slider counts as one: it uses the keys itself, Home and End too.
  const editing = (doc) => {
    if (designMode(doc) === "on") return true;
    const el = focused(doc);
    if (!el) return false;
    if (editable(el)) return true;
    const frame = inside(el);
    if (frame !== undefined) return frame === null || editing(frame);
    if (["body", "html", "frameset"].includes(nameOf(el))) return matches(el, ":focus-within");
    return !matches(el, PLAIN);
  };

  const blur = method(HTMLElement, "blur");
  const leave = (doc) => {
    const el = focused(doc);
    if (!el) return;
    const frame = inside(el);
    if (frame) leave(frame);
    try {
      blur(el);
    } catch {
      method(SVGElement, "blur")(el);
    }
  };

  const CLICKABLE =
    "a[href], button, input:not([type=hidden i]), textarea, select, summary, [onclick]," +
    " [contenteditable]:not([contenteditable=false i]), [tabindex]:not([tabindex^='-'])," +
    " :is([role=button i], [role=link i], [role=checkbox i], [role=radio i], [role=switch i]," +
    " [role=tab i], [role=option i], [role=menuitem i], [role=combobox i], [role=textbox i])";
  const MOST = 1000;

  // The parent on screen: for an element in a slot, the slot.
  const up = (node) => {
    const slot = nodeType(node) === 1 && slotOf(node);
    if (slot) return slot;
    const parent = parentOf(node);
    if (parent) return parent;
    try {
      return hostOf(node);
    } catch {
      return null;
    }
  };

  // Whether the element is drawn as it is, only moved: not scaled, turned or mirrored.
  const straight = (el, box) => {
    if (Math.abs(box.width - width(el)) > 1 || Math.abs(box.height - height(el)) > 1) return false;
    if (zoomOf(el) !== 1) return false;
    for (let node = el; node; node = up(node)) {
      if (nodeType(node) !== 1) continue;
      const { transform, scale, rotate, offsetPath } = getComputedStyle(node);
      if (transform !== "none" && !transform.startsWith("matrix(1, 0, 0, 1, ")) return false;
      if (scale !== "none" || rotate !== "none" || offsetPath !== "none") return false;
    }
    return true;
  };

  // Where the inside of a frame starts, in the coordinates around it; null if it is not straight.
  const origins = new Map();
  const origin = (frame) => {
    if (!origins.has(frame)) {
      const box = outerBox(frame);
      const style = getComputedStyle(frame);
      const start = straight(frame, box) && {
        x: box.left + leftBorder(frame) + parseFloat(style.paddingLeft),
        y: box.top + topBorder(frame) + parseFloat(style.paddingTop),
      };
      origins.set(frame, start || null);
    }
    return origins.get(frame);
  };

  // What a click at this place of the view reaches.
  const reached = (x, y) => {
    let root = document;
    let found = null;
    for (;;) {
      const el = at(root, x, y);
      if (!el || el === found) return found;
      found = el;
      const frame = inside(el);
      if (frame) {
        const from = origin(el);
        if (!from) return found;
        x -= from.x;
        y -= from.y;
        root = frame;
      } else {
        root = shadowOf(el);
        if (!root) return found;
      }
    }
  };

  // Whether a click there reaches `el` itself or something in it that has no label of its own.
  const hits = (el, x, y) => {
    for (let node = reached(x, y); node; node = up(node)) {
      if (node === el) return true;
      if (nodeType(node) === 1 && matches(node, CLICKABLE)) return false;
    }
    return false;
  };

  // The place to click `el`, whose document starts at `from`, and the place of its label; null if a
  // click would not reach it.
  const place = (el, from) => {
    if (matches(el, ":disabled")) return null;
    for (const box of boxes(el)) {
      const left = Math.max(0, box.left + from.x);
      const top = Math.max(0, box.top + from.y);
      const right = Math.min(innerWidth, box.right + from.x);
      const bottom = Math.min(innerHeight, box.bottom + from.y);
      if (right - left < 3 || bottom - top < 3) continue;
      const x = Math.floor((left + right) / 2);
      const y = Math.floor((top + bottom) / 2);
      if (!hits(el, x, y)) continue;
      // At its corner, unless that is covered (by a sticky header, say): labels would overlap there.
      const places = [[left, top], [left, y]];
      const label = places.find(([left, top]) => hits(el, left + 2, top + 2)) ?? [x, y];
      const [labelX, labelY] = label.map(Math.floor);
      return { x, y, left: labelX, top: labelY, link: matches(el, "a[href]") };
    }
    return null;
  };

  // What an element is: a list may use the same element for something else later.
  // So it is all that it shows: text, attributes and pictures, in slots and shadow roots too, and the
  // text of its row ("Delete" of another mail is something else). When in doubt nothing is clicked.
  const SAYS = [
    "href", "xlink:href", "type", "name", "value", "role", "aria-label", "title", "alt", "src", "d",
  ];
  const says = (el) => SAYS.map((name) => attribute(el, name)?.slice(0, 200));
  const ROW = "li, tr, article, [role=row i], [role=listitem i]";
  // The row an element is in on screen: through slots and out of shadow roots, where `closest` stops.
  const rowOf = (el) => {
    for (let node = el; node; node = up(node)) {
      if (nodeType(node) === 1 && matches(node, ROW)) return node;
    }
    return null;
  };
  // What is drawn in an element, in slots and shadow roots too: its texts, or everything (`fully`).
  const drawn = (el, fully) => {
    const shown = [];
    let nodes = 0;
    const read = (parent) => {
      const slotted = nameOf(parent) === "slot" ? assigned(parent, { flatten: true }) : [];
      const root = shadowOf(parent) ?? parent;
      for (const node of slotted.length ? slotted : childrenOf(root)) {
        if (++nodes > (fully ? 200 : 1000)) return;
        const text = nodeType(node) === 3 && textOf(node).trim().slice(0, 200);
        if (text) shown.push(text);
        if (nodeType(node) !== 1 || matches(node, "style, script, template")) continue;
        if (fully) {
          // An icon may be nothing but a class.
          const icon = matches(node, "i, span, svg, use") && attribute(node, "class");
          shown.push(nameOf(node), icon, says(node));
        }
        read(node);
      }
    };
    read(el);
    return shown;
  };
  // Kept for this one question: a whole page may be one row.
  const rowTexts = new Map();
  const rowText = (row) => {
    if (!rowTexts.has(row)) rowTexts.set(row, drawn(row).join(" ").slice(0, 200));
    return rowTexts.get(row);
  };
  const identity = (el) => {
    const rows = [closest(el, ROW), rowOf(el)].map((row) => row && rowText(row));
    return JSON.stringify([nameOf(el), says(el), drawn(el, true), rows]);
  };
  const kept = Symbol.for("suvo");

  const hints = () => {
    const targets = [];
    globalThis[kept] = [];
    const walk = (root, from, path) => {
      for (const el of all(root, "*")) {
        if (targets.length === MOST) return;
        if (matches(el, CLICKABLE)) {
          const target = place(el, from);
          if (target) {
            targets.push(target);
            globalThis[kept].push({ el, is: identity(el), path });
          }
        }
        const frame = inside(el);
        if (frame) {
          const start = origin(el);
          if (start) walk(frame, { x: from.x + start.x, y: from.y + start.y }, [...path, el]);
        }
        const shadow = shadowOf(el);
        if (shadow) walk(shadow, from, path);
      }
    };
    walk(document, { x: 0, y: 0 }, []);
    return { targets };
  };

  const where = () => {
    const target = globalThis[kept]?.[number];
    if (!target || ![...target.path, target.el].every(connected)) return { target: null };
    if (identity(target.el) !== target.is) return { target: null };
    const from = { x: 0, y: 0 };
    for (const frame of target.path) {
      const start = origin(frame);
      if (!start) return { target: null };
      from.x += start.x;
      from.y += start.y;
    }
    return { target: place(target.el, from) };
  };

  switch (what) {
    case "focus":
      return { editing: editing(document) };
    case "leave":
      leave(document);
      return {};
    case "hints":
      return hints();
    case "where":
      return where();
  }
}
