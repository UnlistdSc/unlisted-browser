// VEIL page translation (D-036): runs in the page's main frame, evaluated by VEIL's renderer
// process handler (never a <script> of the page). Returns a JSON string.
//   detect            -> {lang, text}
//   collect           -> {count, texts: [{text, html}]}  (remembers the blocks)
//   apply {start, texts} -> {applied}                     (writes translations back in place)
//   restore           -> {restored}
// Inline elements keep their identity: they are sent as <tag data-v=N> and the translated
// markup is rebuilt with the original elements (links keep their listeners).
(function (op, arg) {
  'use strict';
  const KEY = Symbol.for('veil.translate.state');
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'CODE', 'PRE', 'TEXTAREA', 'INPUT', 'SELECT', 'OPTION',
    'SVG', 'MATH', 'CANVAS', 'IFRAME', 'OBJECT', 'EMBED', 'KBD', 'SAMP', 'VAR', 'VIDEO', 'AUDIO', 'HEAD', 'TITLE']);
  const INLINE = new Set(['A', 'ABBR', 'B', 'BDI', 'BDO', 'BR', 'CITE', 'DATA', 'DFN', 'EM', 'I', 'LABEL', 'MARK', 'Q', 'S',
    'SMALL', 'SPAN', 'STRONG', 'SUB', 'SUP', 'TIME', 'U', 'WBR', 'FONT', 'BIG', 'TT', 'INS', 'DEL', 'IMG', 'NOBR']);
  const VOID = new Set(['BR', 'WBR', 'IMG']);
  const MAX_BLOCKS = 4000;
  const MAX_CHARS = 400000;

  const doc = document;
  if (op === 'detect') {
    const body = doc.body;
    return JSON.stringify({ lang: doc.documentElement.lang || '', text: body ? (body.innerText || '').slice(0, 4000) : '' });
  }

  function skipped(el) {
    if (SKIP.has(el.tagName) || el.isContentEditable) return true;
    if (el.getAttribute('translate') === 'no' || el.classList.contains('notranslate')) return true;
    return false;
  }
  function hasText(n) { return /\S/.test(n.textContent || ''); }
  // Only inline elements (and text) below `el`.
  function inlineOnly(el) {
    for (const c of el.children) {
      if (!INLINE.has(c.tagName) || skipped(c) || !inlineOnly(c)) return false;
    }
    return true;
  }
  function esc(s) { return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;'); }
  // Markup of `el`'s children with numbered inline elements; `map` collects them.
  function markup(el, map) {
    let out = '';
    for (const n of el.childNodes) {
      if (n.nodeType === 3) out += esc(n.data);
      else if (n.nodeType === 1) {
        const k = map.length;
        map.push(n);
        const tag = n.tagName.toLowerCase();
        out += VOID.has(n.tagName) ? `<${tag} data-v="${k}">` : `<${tag} data-v="${k}">${markup(n, map)}</${tag}>`;
      }
    }
    return out;
  }

  if (op === 'collect') {
    const old = window[KEY];
    if (old && old.saved.length) restore(old);
    const state = { blocks: [], saved: [] };
    let chars = 0;
    const texts = [];
    function add(entry, text, html) {
      if (state.blocks.length >= MAX_BLOCKS || chars + text.length > MAX_CHARS) return;
      chars += text.length;
      state.blocks.push(entry);
      texts.push({ text, html });
    }
    function walk(el) {
      if (skipped(el) || !hasText(el)) return;
      if (!INLINE.has(el.tagName) && inlineOnly(el)) {
        if (el.children.length === 0) add({ el, plain: true }, el.textContent, false);
        else { const map = []; const m = markup(el, map); add({ el, map }, m, true); }
        return;
      }
      for (const c of Array.from(el.childNodes)) {
        if (c.nodeType === 1) walk(c);
        else if (c.nodeType === 3 && /\S/.test(c.data)) add({ node: c }, c.data, false);
      }
    }
    if (doc.body) walk(doc.body);
    Object.defineProperty(window, KEY, { value: state, configurable: true, enumerable: false, writable: true });
    return JSON.stringify({ count: texts.length, texts });
  }

  function rebuild(target, frag, map, used, saved) {
    const nodes = [];
    for (const n of Array.from(frag.childNodes)) {
      if (n.nodeType === 3) { nodes.push(doc.createTextNode(n.data)); continue; }
      if (n.nodeType !== 1) continue;
      const k = n.getAttribute('data-v');
      const orig = k !== null ? map[Number(k)] : undefined;
      if (orig && !used.has(orig)) {
        used.add(orig);
        if (!VOID.has(orig.tagName)) {
          saved.push([orig, Array.from(orig.childNodes)]);
          rebuild(orig, n, map, used, saved);
        }
        nodes.push(orig);
      } else if (n.textContent) {
        nodes.push(doc.createTextNode(n.textContent));
      }
    }
    // Inline elements the translation dropped (rare) stay, at the end: links are never lost.
    if (target.__veilTop) for (const o of map) if (!used.has(o) && o.parentNode === target && !VOID.has(o.tagName)) nodes.push(o);
    target.replaceChildren(...nodes);
  }

  function restore(state) {
    for (let i = state.saved.length - 1; i >= 0; i--) {
      const [what, orig] = state.saved[i];
      if (what.nodeType === 3) what.data = orig;
      else what.replaceChildren(...orig);
    }
    state.saved = [];
  }

  const state = window[KEY];
  if (!state) return JSON.stringify({ error: 'nothing collected' });
  if (op === 'apply') {
    let applied = 0;
    arg.texts.forEach((t, i) => {
      const b = state.blocks[arg.start + i];
      if (!b || typeof t !== 'string') return;
      if (b.node) {
        // Keep the original's surrounding spaces.
        const lead = (b.node.data.match(/^\s*/) || [''])[0], trail = (b.node.data.match(/\s*$/) || [''])[0];
        state.saved.push([b.node, b.node.data]);
        b.node.data = lead + t.trim() + trail;
      } else if (b.plain) {
        state.saved.push([b.el, Array.from(b.el.childNodes)]);
        b.el.replaceChildren(doc.createTextNode(t));
      } else {
        const tpl = doc.createElement('template');
        tpl.innerHTML = t;
        state.saved.push([b.el, Array.from(b.el.childNodes)]);
        b.el.__veilTop = true;
        rebuild(b.el, tpl.content, b.map, new Set(), state.saved);
        delete b.el.__veilTop;
      }
      applied++;
    });
    return JSON.stringify({ applied });
  }
  if (op === 'restore') {
    restore(state);
    return JSON.stringify({ restored: true });
  }
  return JSON.stringify({ error: 'unknown op' });
})
