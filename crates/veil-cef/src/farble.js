'use strict';
// Fingerprinting protection (VEIL Shields, D-033). Runs before page scripts in every frame;
// SEED (uint32) and STRICT (bool) are the arguments of the enclosing function.
// Wrapped functions keep their name, length and native-looking source text.
const W = (typeof window !== 'undefined') ? window : self;
const nativeToString = Function.prototype.toString;
const sources = new WeakMap();
const define = Object.defineProperty;
const describe = Object.getOwnPropertyDescriptor;

function rng(s) {
  return function () {
    s = (s + 0x6D2B79F5) | 0;
    let t = Math.imul(s ^ (s >>> 15), 1 | s);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function disguise(fake, real, name) {
  try { define(fake, 'name', { value: name, configurable: true }); } catch (e) {}
  try { define(fake, 'length', { value: real.length, configurable: true }); } catch (e) {}
  sources.set(fake, nativeToString.call(real));
}

const toStringProxy = ({ toString() {
  if (sources.has(this)) return sources.get(this);
  return nativeToString.call(this);
} }).toString;
disguise(toStringProxy, nativeToString, 'toString');
define(Function.prototype, 'toString', { value: toStringProxy, writable: true, configurable: true, enumerable: false });

// Replaces proto[name] (a method) with impl(original, thisArg, args).
function method(proto, name, impl) {
  if (!proto) return;
  const d = describe(proto, name);
  if (!d || typeof d.value !== 'function') return;
  const real = d.value;
  const fake = ({ [name](...args) { return impl(real, this, args); } })[name];
  disguise(fake, real, name);
  define(proto, name, { value: fake, writable: d.writable, configurable: d.configurable, enumerable: d.enumerable });
}

// Replaces the getter of proto[name] with impl(originalGetter, thisArg).
function getter(proto, name, impl) {
  if (!proto) return;
  const d = describe(proto, name);
  if (!d || typeof d.get !== 'function') return;
  const real = d.get;
  const fake = describe({ get [name]() { return impl(real, this); } }, name).get;
  disguise(fake, real, 'get ' + name);
  define(proto, name, { get: fake, set: d.set, configurable: d.configurable, enumerable: d.enumerable });
}

// ---- Canvas ------------------------------------------------------------------------------

// Flips the low bit of a few visible pixels' colour channels; positions depend on the site
// seed and the image size only, so repeated reads agree.
function farbleImage(data, w, h) {
  if (!data || data.length < 4) return;
  const pixels = (data.length / 4) | 0;
  const r = rng(SEED ^ Math.imul(w | 0, 73856093) ^ Math.imul(h | 0, 19349663));
  const wanted = Math.min(32, 1 + (pixels >>> 6));
  let done = 0;
  for (let tries = 0; done < wanted && tries < wanted * 8; tries++) {
    const p = Math.floor(r() * pixels) * 4;
    const c = Math.floor(r() * 3);
    if (data[p + 3] === 0) continue;
    data[p + c] ^= 1;
    done++;
  }
}

const CanvasProto = W.HTMLCanvasElement && W.HTMLCanvasElement.prototype;
const Ctx2D = W.CanvasRenderingContext2D && W.CanvasRenderingContext2D.prototype;
const Offscreen = W.OffscreenCanvas && W.OffscreenCanvas.prototype;
const OffCtx2D = W.OffscreenCanvasRenderingContext2D && W.OffscreenCanvasRenderingContext2D.prototype;
const realGetImageData = Ctx2D && Ctx2D.getImageData;
const realPutImageData = Ctx2D && Ctx2D.putImageData;
const realDrawImage = Ctx2D && Ctx2D.drawImage;
const realGetContext = CanvasProto && CanvasProto.getContext;
const realCreate = W.Document && W.Document.prototype.createElement;
const realOffGetContext = Offscreen && Offscreen.getContext;
const realOffGetImageData = OffCtx2D && OffCtx2D.getImageData;
const realOffPutImageData = OffCtx2D && OffCtx2D.putImageData;
const realOffDrawImage = OffCtx2D && OffCtx2D.drawImage;
const MAX_PIXELS = 16 * 1024 * 1024;

// A copy of the canvas with the farbled pixels, or null (then the original is used).
function farbledCopy(canvas) {
  const w = canvas.width, h = canvas.height;
  if (!w || !h || w * h > MAX_PIXELS || !realCreate) return null;
  const copy = realCreate.call(W.document, 'canvas');
  copy.width = w; copy.height = h;
  const ctx = realGetContext.call(copy, '2d');
  realDrawImage.call(ctx, canvas, 0, 0);
  const img = realGetImageData.call(ctx, 0, 0, w, h);
  farbleImage(img.data, w, h);
  realPutImageData.call(ctx, img, 0, 0);
  return copy;
}

function farbledOffscreen(canvas) {
  const w = canvas.width, h = canvas.height;
  if (!w || !h || w * h > MAX_PIXELS) return null;
  const copy = new W.OffscreenCanvas(w, h);
  const ctx = realOffGetContext.call(copy, '2d');
  realOffDrawImage.call(ctx, canvas, 0, 0);
  const img = realOffGetImageData.call(ctx, 0, 0, w, h);
  farbleImage(img.data, w, h);
  realOffPutImageData.call(ctx, img, 0, 0);
  return copy;
}

function viaCopy(make) {
  return function (real, self, args) {
    let copy = null;
    try { copy = make(self); } catch (e) { copy = null; }
    return real.apply(copy || self, args);
  };
}

if (CanvasProto && realGetImageData) {
  method(CanvasProto, 'toDataURL', viaCopy(farbledCopy));
  method(CanvasProto, 'toBlob', viaCopy(farbledCopy));
  method(Ctx2D, 'getImageData', function (real, self, args) {
    const img = real.apply(self, args);
    farbleImage(img.data, img.width, img.height);
    return img;
  });
}
if (Offscreen && realOffGetImageData) {
  method(Offscreen, 'convertToBlob', viaCopy(farbledOffscreen));
  method(OffCtx2D, 'getImageData', function (real, self, args) {
    const img = real.apply(self, args);
    farbleImage(img.data, img.width, img.height);
    return img;
  });
}

// ---- WebGL --------------------------------------------------------------------------------

const UNMASKED_VENDOR = 0x9245, UNMASKED_RENDERER = 0x9246;
for (const name of ['WebGLRenderingContext', 'WebGL2RenderingContext']) {
  const proto = W[name] && W[name].prototype;
  if (!proto) continue;
  method(proto, 'readPixels', function (real, self, args) {
    const out = real.apply(self, args);
    const pixels = args[6];
    if (pixels && pixels.BYTES_PER_ELEMENT === 1 && typeof pixels.length === 'number') {
      farbleImage(pixels, args[2], args[3]);
    }
    return out;
  });
  if (STRICT) {
    method(proto, 'getParameter', function (real, self, args) {
      if (args[0] === UNMASKED_VENDOR) return 'Google Inc.';
      if (args[0] === UNMASKED_RENDERER) return 'ANGLE (Generic GPU)';
      return real.apply(self, args);
    });
  }
}

// ---- Audio --------------------------------------------------------------------------------

// A factor just below 1, fixed for the site and session.
const audioFactor = 1 - (0.00001 + rng(SEED ^ 0x5bd1e995)() * 0.00009);
const farbled = new WeakSet();
function scale(arr) {
  if (!arr || farbled.has(arr)) return;
  for (let i = 0; i < arr.length; i++) arr[i] *= audioFactor;
  farbled.add(arr);
}
const AudioBufferProto = W.AudioBuffer && W.AudioBuffer.prototype;
method(AudioBufferProto, 'getChannelData', function (real, self, args) {
  const data = real.apply(self, args);
  scale(data);
  return data;
});
method(AudioBufferProto, 'copyFromChannel', function (real, self, args) {
  const out = real.apply(self, args);
  const dest = args[0];
  if (dest) for (let i = 0; i < dest.length; i++) dest[i] *= audioFactor;
  return out;
});
const Analyser = W.AnalyserNode && W.AnalyserNode.prototype;
method(Analyser, 'getFloatFrequencyData', function (real, self, args) {
  const out = real.apply(self, args);
  const dest = args[0];
  if (dest) for (let i = 0; i < dest.length; i++) dest[i] *= audioFactor;
  return out;
});

// ---- Hardware -----------------------------------------------------------------------------

const NavProto = W.Navigator && W.Navigator.prototype;
getter(NavProto, 'hardwareConcurrency', function (real, self) {
  const n = real.call(self);
  if (typeof n !== 'number' || n <= 2) return n;
  if (STRICT) return 4;
  return 2 + Math.floor(rng(SEED ^ 0x27d4eb2d)() * (n - 1));
});
