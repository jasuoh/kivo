// Runs in Kivo's isolated world of a page (see ask.rs), called with what to ask.
// The world has its own built-in functions, which the page cannot replace. But an element named
// "activeElement" still hides `document.activeElement` here, so everything goes through the
// prototypes.
(what) => {
  const getter = (type, name) => {
    const { get } = Object.getOwnPropertyDescriptor(type.prototype, name);
    return (of) => get.call(of);
  };
  const method = (type, name) => {
    const f = type.prototype[name];
    return (of, ...args) => f.apply(of, args);
  };
  const nameOf = getter(Element, "localName");
  const shadowOf = getter(Element, "shadowRoot");
  const matches = method(Element, "matches");
  const designMode = getter(Document, "designMode");
  const nodeType = getter(Node, "nodeType");
  const either = (inDocument, inShadow) => (root) =>
    (nodeType(root) === 9 ? inDocument : inShadow)(root);
  const activeIn = either(getter(Document, "activeElement"), getter(ShadowRoot, "activeElement"));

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
    " [type=submit i], [type=reset i], [type=image i], [type=file i], [type=color i])";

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

  switch (what) {
    case "focus":
      return { editing: editing(document) };
    case "leave":
      leave(document);
      return {};
  }
}
