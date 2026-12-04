// Regenerates extracted_foreign_curves_vectors.json: the results
// compact-runtime 0.21 computes for the foreign_curves fixture.
//
//   compactc --skip-zk foreign_curves.compact out
//   bun add @midnight-ntwrk/compact-runtime@0.21.0 @noble/curves@2.0.1 @noble/hashes@2.0.1
//   bun foreign_curves_vectors.mjs > ../extracted_foreign_curves_vectors.json
//
// run from a scratch directory holding `out/` and this script.
import { pureCircuits } from './out/contract/index.js';
import * as rt from '@midnight-ntwrk/compact-runtime';
import { secp256k1 } from '@noble/curves/secp256k1.js';
import { p256 } from '@noble/curves/nist.js';
import { ed25519 } from '@noble/curves/ed25519.js';
import { sha256 } from '@noble/hashes/sha2.js';

const M = {
  k1b: 2n ** 256n - 2n ** 32n - 977n,
  k1s: 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n,
  r1b: 2n ** 256n - 2n ** 224n + 2n ** 192n + 2n ** 96n - 1n,
  r1s: 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551n,
  cb: 2n ** 255n - 19n,
  cs: 2n ** 252n + 27742317777372353535851937790883648493n,
};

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
const run = (circuit, ...args) => {
  let result, error;
  try { result = enc(pureCircuits[circuit](...args)); } catch (e) { error = String(e.message ?? e); }
  cases.push({ circuit, args: enc(args), ...(error === undefined ? { result } : { error }) });
};

const b = (1n << 200n) + 12345n;
for (const [c, m] of [['k1BaseOps', M.k1b], ['k1ScalarOps', M.k1s], ['r1BaseOps', M.r1b], ['r1ScalarOps', M.r1s], ['c25519BaseOps', M.cb], ['c25519ScalarOps', M.cs]]) {
  run(c, m - 3n, b);
  run(c, 0n, b);
  run(c, 7n, 0n);
}
const s = 0x1d2c3b4a5968778695a4b3c2d1e0f0e1d2c3b4a5968778695a4b3c2d1e0f0en;
const t = 0x0102030405060708090a0b0c0d0e0f10111213141516171819n;
run('k1Points', s % M.k1s, t);
run('k1Points', s % M.k1s, 0n);
run('k1Identity', s % M.k1s);
run('r1Points', s % M.r1s, t);
run('r1Identity', s % M.r1s);
run('c25519Points', s % M.cs, t);
run('c25519Points', 0n, t);
run('c25519Identity', s % M.cs);
run('jubjubNeg', 123456789n);
run('hashes', [1n, 52435875175126190479447740508185965837690552500527637822603658699938581184512n, 123456789n], new Uint8Array([1, 2, 3, 4, 5]));
const ff = new Uint8Array(32).fill(0xff);
const w = Uint8Array.from({ length: 64 }, (_, i) => (i * 37 + 11) & 0xff);
run('casts', ff, w, 99n);
run('casts', new Uint8Array(32).fill(1), new Uint8Array(64), M.r1b - 1n);

// ECDSA over a 32-byte hash the contract reads big-endian.
const h = sha256(new TextEncoder().encode('moonproof'));
const be = (u8) => BigInt('0x' + hex(u8));
const ecdsa = (curve, cname) => {
  const sk = sha256(new TextEncoder().encode(cname));
  const sig = curve.Signature.fromBytes(curve.sign(h, sk, { prehash: false }));
  const pk = curve.Point.fromBytes(curve.getPublicKey(sk, false)).toAffine();
  const point = { x: pk.x, y: pk.y, identity: false };
  run(cname, h, { r: sig.r, s: sig.s }, point);
  run(cname, h, { r: sig.r, s: (sig.s + 1n) % curve.Point.Fn.ORDER }, point);
  return point;
};
const k1pk = ecdsa(secp256k1, 'verifyK1');
ecdsa(p256, 'verifyR1');
run('verifyK1', h, { r: 1n, s: 1n }, { x: 0n, y: 0n, identity: true });
run('ethAddress', k1pk);

const esk = sha256(new TextEncoder().encode('ed25519'));
const msg = new Uint8Array([104, 101, 108, 108, 111]);
const esig = ed25519.sign(msg, esk);
const R = ed25519.Point.fromBytes(esig.slice(0, 32)).toAffine();
const S = BigInt('0x' + hex(esig.slice(32).reverse()));
const P = ed25519.Point.fromBytes(ed25519.getPublicKey(esk)).toAffine();
run('verifyEd', msg, { r: { x: R.x, y: R.y }, s: S }, { x: P.x, y: P.y });
run('verifyEd', new Uint8Array([104, 101, 108, 108, 112]), { r: { x: R.x, y: R.y }, s: S }, { x: P.x, y: P.y });

// The wire form compact-runtime writes for each type: the atoms of
// `toValue` and the atom kinds of `alignment`.
const encodings = [];
const wire = (type, value) => {
  const t = rt['CompactType' + type];
  encodings.push({
    type,
    value: enc(value),
    atoms: t.toValue(value).map(hex),
    alignment: t.alignment().map((s) => (s.value.tag === 'field' ? 'field' : `bytes:${s.value.length}`)),
  });
};
for (const [type, m] of [['Secp256k1Base', M.k1b], ['Secp256k1Scalar', M.k1s], ['Secp256r1Base', M.r1b], ['Secp256r1Scalar', M.r1s], ['Curve25519Base', M.cb], ['Curve25519Scalar', M.cs]]) {
  for (const v of [0n, 1n, (1n << 192n) - 1n, 1n << 204n, m - 1n, s % m]) wire(type, v);
}
const affine = (p) => p.toAffine();
const k1 = affine(secp256k1.Point.BASE.multiply(s % M.k1s));
const r1 = affine(p256.Point.BASE.multiply(s % M.r1s));
const ed = affine(ed25519.Point.BASE.multiply(s % M.cs));
wire('Secp256k1Point', { x: k1.x, y: k1.y, identity: false });
wire('Secp256k1Point', { x: 0n, y: 0n, identity: true });
wire('Secp256r1Point', { x: r1.x, y: r1.y, identity: false });
wire('Secp256r1Point', { x: 0n, y: 0n, identity: true });
wire('Curve25519Point', { x: ed.x, y: ed.y });
wire('Curve25519Point', { x: 0n, y: 1n });

console.log(JSON.stringify({ circuits: cases, encodings }, null, 1));
