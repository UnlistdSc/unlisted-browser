// VEIL translation engine page (D-036). Runs in VEIL's hidden translation view, served by the
// veil-translate:// scheme of that view's own request context. Drives Bergamot's web worker
// (translator-worker.js, MPL-2.0) and talks to the browser through `veilEngineReply`, a native
// function VEIL's renderer adds to this page only.
'use strict';
(function () {
  const worker = new Worker('translator-worker.js');
  let nextId = 1;
  const pending = new Map();
  worker.onmessage = ({ data: { id, result, error } }) => {
    const p = pending.get(id);
    if (!p) return;
    pending.delete(id);
    if (error) p.reject(new Error(error.message || String(error)));
    else p.resolve(result);
  };
  worker.onerror = (e) => reply({ fatal: String(e.message || e) });
  function call(name, args, transfer) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      pending.set(id, { resolve, reject });
      worker.postMessage({ id, name, args }, transfer || []);
    });
  }
  function reply(o) { window.veilEngineReply(JSON.stringify(o)); }

  const ready = call('initialize', [{ cacheSize: 0 }]);
  const loaded = new Map();
  function load(m) {
    if (!loaded.has(m.key)) {
      loaded.set(m.key, (async () => {
        await ready;
        const get = (f) => fetch(`models/${m.key}/${f}`).then((r) => {
          if (!r.ok) throw new Error(`${m.key}/${f}: ${r.status}`);
          return r.arrayBuffer();
        });
        const [model, shortlist, ...vocabs] = await Promise.all(m.files.map(get));
        await call('loadTranslationModel', [{ from: m.from, to: m.to }, { model, shortlist, vocabs }], [model, shortlist, ...vocabs]);
      })().catch((e) => { loaded.delete(m.key); throw e; }));
    }
    return loaded.get(m.key);
  }

  // Jobs run one at a time, in order; a newer job for the same view drops older ones.
  let queue = Promise.resolve();
  const latest = new Map();
  const BATCH = 16;
  async function translate(req) {
    if (latest.get(req.view) !== req.job) return;
    for (const m of req.models) await load(m);
    const models = req.models.map((m) => ({ from: m.from, to: m.to }));
    for (let i = 0; i < req.texts.length; i += BATCH) {
      if (latest.get(req.view) !== req.job) return;
      const chunk = req.texts.slice(i, i + BATCH);
      const out = await call('translate', [{ models, texts: chunk }]);
      reply({ job: req.job, start: i, texts: out.map((r) => r.target.text) });
    }
    reply({ job: req.job, done: true });
  }
  window.veilTranslate = (json) => {
    const req = JSON.parse(json);
    latest.set(req.view, req.job);
    queue = queue.then(() => translate(req)).catch((e) => reply({ job: req.job, error: String(e && e.message || e) }));
  };
  ready.then(() => reply({ ready: true }), (e) => reply({ fatal: String(e && e.message || e) }));
})();
