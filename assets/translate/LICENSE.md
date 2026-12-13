# Translation engine files

`bergamot-translator-worker.js`, `bergamot-translator-worker.wasm` and `translator-worker.js`
are Bergamot Translator 0.4.9 (https://github.com/browsermt/bergamot-translator), published as
the npm package `@browsermt/bergamot-translator`, © the Bergamot Project contributors, under the
Mozilla Public License 2.0 (https://mozilla.org/MPL/2.0/). The source code of these files is
available at the address above. VEIL ships them unmodified:

| File | SHA-256 |
|------|---------|
| bergamot-translator-worker.js | 748b2418418a2ffc6e70721aeb10098d8e6fb589ea156b91f4ae8bc3490d8f7a |
| bergamot-translator-worker.wasm | 95a2b58dd6773bf1b3f345d71f9149928b9f75f4ec9c9064c0b3e42c298671b2 |
| translator-worker.js | 90257af9ee0758983501bdce77ca7ec168cd7360d4689298c20a81b0251d6b62 |

`engine.html` and `engine.js` are VEIL's own (MPL-2.0, like the rest of VEIL).

They run only in VEIL's hidden translation view, inside Chromium's sandboxed renderer. The
translation models are not shipped: they are downloaded on the user's request from Mozilla's
Firefox Translations models (see docs/SECURITY.md and crates/veil-translate).
