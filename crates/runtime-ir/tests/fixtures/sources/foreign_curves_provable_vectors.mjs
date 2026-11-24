// Regenerates extracted_foreign_curves_provable_vectors.json: the
// arguments every circuit of the foreign_curves_provable fixture is
// called with, real signatures among them, and the results
// noble-curves computes for them.
//
//   bun add @noble/curves@2.0.1 @noble/hashes@2.0.1
//   bun foreign_curves_provable_vectors.mjs > ../extracted_foreign_curves_provable_vectors.json
//
// A case without a `result` is one noble cannot compute independently
// (Jubjub, Compact's keccak256 over a Field vector); the circuit's
// own constraints are its check.
import { secp256k1 } from '@noble/curves/secp256k1.js';
import { p256 } from '@noble/curves/nist.js';
import { ed25519 } from '@noble/curves/ed25519.js';
import { sha256 } from '@noble/hashes/sha2.js';
import { keccak_256 } from '@noble/hashes/sha3.js';

const M = {
  k1b: 2n ** 256n - 2n ** 32n - 977n,
  k1s: 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n,
  r1b: 2n ** 256n - 2n ** 224n + 2n ** 192n + 2n ** 96n - 1n,
  r1s: 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551n,
  cb: 2n ** 255n - 19n,
  cs: 2n ** 252n + 27742317777372353535851937790883648493n,
};

const mod = (a, m) => ((a % m) + m) % m;
const inv = (a, m) => {
  let [r0, r1, s0, s1] = [mod(a, m), m, 1n, 0n];
  while (r1 !== 0n) {
    const q = r0 / r1;
    [r0, r1] = [r1, r0 - q * r1];
    [s0, s1] = [s1, s0 - q * s1];
  }
  if (r0 !== 1n) throw new Error('not invertible');
  return mod(s0, m);
};
const le = (u8) => BigInt('0x' + (Buffer.from(u8).reverse().toString('hex') || '0'));
const le32 = (n) => { const b = new Uint8Array(32); let x = n; for (let i = 0; i < 32; i++) { b[i] = Number(x & 0xffn); x >>= 8n; } return b; };
const hex = (u8) => Buffer.from(u8).toString('hex');
const enc = (v) => {
  if (typeof v === 'bigint') return hex(le32(v));
  if (v instanceof Uint8Array) return hex(v);
  if (typeof v === 'boolean') return v;
  if (Array.isArray(v)) return v.map(enc);
  if (typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, enc(x)]));
  throw new Error('cannot encode ' + typeof v);
};

const cases = [];
const run = (circuit, args, result) =>
  cases.push({ circuit, args: enc(args), ...(result === undefined ? {} : { result: enc(result) }) });

const b = (1n << 200n) + 12345n;
for (const [c, base, scalar] of [['k1Fields', M.k1b, M.k1s], ['r1Fields', M.r1b, M.r1s], ['c25519Fields', M.cb, M.cs]]) {
  for (const [x, y] of [[base - 3n, b], [7n, scalar - 1n]]) {
    run(c, [x, y], [mod(-x, base), inv(x, base), mod(-y, scalar), inv(y, scalar)]);
  }
}

const weierstrass = (p) => {
  if (p.is0()) return { x: 0n, y: 0n, identity: true };
  const a = p.toAffine();
  return { x: a.x, y: a.y, identity: false };
};
const edwards = (p) => { const a = p.toAffine(); return { x: a.x, y: a.y }; };
const s = 0x1d2c3b4a5968778695a4b3c2d1e0f0e1d2c3b4a5968778695a4b3c2d1e0f0en;
const t = 0x0102030405060708090a0b0c0d0e0f10111213141516171819n;
const u = 0x0badc0ffee0ddf00dn;
for (const [c, curve, n, point] of [
  ['k1Points', secp256k1, M.k1s, weierstrass],
  ['r1Points', p256, M.r1s, weierstrass],
  ['c25519Points', ed25519, M.cs, edwards],
]) {
  const G = curve.Point.BASE;
  const q = G.multiply(u);
  const r = G.multiply(mod(s - t * u, n));
  const ra = r.toAffine();
  run(c, [s % n, t, point(q)], [ra.x, ra.y]);
}

run('jubjubNeg', [123456789n]);
run('hashes', [[1n, 52435875175126190479447740508185965837690552500527637822603658699938581184512n, 123456789n], new Uint8Array([1, 2, 3, 4, 5])]);

const w = Uint8Array.from({ length: 64 }, (_, i) => (i * 37 + 11) & 0xff);
const small = Uint8Array.from({ length: 32 }, (_, i) => (i < 31 ? (i * 29 + 3) & 0xff : 0x0f));
run('casts', [small, w], [le(small), le(small), le(small), le(small), le(small), mod(le(w), M.cs)]);

// ECDSA over a 32-byte hash the contract reads big-endian.
const h = sha256(new TextEncoder().encode('moonproof'));
const ecdsa = (curve, cname) => {
  const sk = sha256(new TextEncoder().encode(cname));
  const sig = curve.Signature.fromBytes(curve.sign(h, sk, { prehash: false }));
  const pk = weierstrass(curve.Point.fromBytes(curve.getPublicKey(sk, false)));
  run(cname, [h, { r: sig.r, s: sig.s }, pk], true);
  run(cname, [h, { r: sig.r, s: (sig.s + 1n) % curve.Point.Fn.ORDER }, pk], false);
  return pk;
};
const k1pk = ecdsa(secp256k1, 'verifyK1');
ecdsa(p256, 'verifyR1');

const be32 = (n) => le32(n).reverse();
const eth = keccak_256(new Uint8Array([...be32(k1pk.x), ...be32(k1pk.y)])).slice(12);
run('k1EthAddress', [k1pk], eth);

const esk = sha256(new TextEncoder().encode('ed25519'));
const msg = new Uint8Array([104, 101, 108, 108, 111]);
const esig = ed25519.sign(msg, esk);
const R = edwards(ed25519.Point.fromBytes(esig.slice(0, 32)));
const S = le(esig.slice(32));
const P = edwards(ed25519.Point.fromBytes(ed25519.getPublicKey(esk)));
run('verifyEd', [msg, { r: R, s: S }, P], true);
run('verifyEd', [new Uint8Array([104, 101, 108, 108, 112]), { r: R, s: S }, P], false);

console.log(JSON.stringify({ circuits: cases }, null, 1));
