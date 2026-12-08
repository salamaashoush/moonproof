/**
 * Production bundle secret scanner for `@moonproof/unplugin`.
 *
 * Inspects emitted chunks and assets for leaked development seeds (64-hex
 * strings in any case, raw bytes, or base64/base64url encodings) and inline
 * BIP-39 mnemonics declared in `moonproof.toml` or `.moonproof/dev.json`.
 */

export interface OutputFile {
  readonly file: string;
  readonly content: string | Uint8Array;
}

function base64Inside(bytes: Buffer, alignment: number): string {
  const padded = new Uint8Array(alignment + bytes.length);
  padded.set(bytes, alignment);
  const text = Buffer.from(padded).toString("base64");
  const bits = 8 * (alignment + bytes.length);
  return text.slice(Math.ceil((8 * alignment) / 6), Math.floor(bits / 6));
}

function encodedNeedles(raw: Buffer, utf8Text: Buffer): readonly { readonly text: string; readonly form: string }[] {
  const out: { text: string; form: string }[] = [];
  for (const [source, label] of [
    [raw, "raw bytes"],
    [utf8Text, "text"],
  ] as const) {
    for (const alignment of [0, 1, 2]) {
      const b64 = base64Inside(source, alignment);
      if (b64.length < 8) continue;
      const url = b64.replaceAll("+", "-").replaceAll("/", "_");
      out.push({ text: b64, form: `base64 of ${label}` });
      if (url !== b64) out.push({ text: url, form: `base64url of ${label}` });
    }
  }
  return out;
}

function leaked(file: string, prefix: string, form: string): Error {
  return new Error(
    `[moonproof] Production build leaked a development secret (prefix ${prefix}..., as ${form}) in "${file}". Development secrets must never ship in production bundles.`,
  );
}

/**
 * Throws naming the first output holding any development secret (hex seed or
 * mnemonic phrase) in plaintext, raw bytes, or base64/base64url form.
 */
export function scanOutputsForDevSecrets(
  outputs: Iterable<OutputFile>,
  devSecrets: readonly string[],
): void {
  const normalized = [...new Set(devSecrets.map((s) => s.trim()).filter((s) => s.length >= 16))];
  if (normalized.length === 0) return;

  const hexSeeds: {
    readonly lower: string;
    readonly prefix: string;
    readonly raw: Buffer;
    readonly encoded: readonly { readonly text: string; readonly form: string }[];
  }[] = [];
  const phrases: {
    readonly text: string;
    readonly lower: string;
    readonly prefix: string;
    readonly encoded: readonly { readonly text: string; readonly form: string }[];
  }[] = [];

  for (const secret of normalized) {
    const cleanHex = secret.replace(/^0x/i, "");
    if (/^[0-9a-f]{64}$/i.test(cleanHex)) {
      const lower = cleanHex.toLowerCase();
      const raw = Buffer.from(lower, "hex");
      hexSeeds.push({
        lower,
        prefix: lower.slice(0, 8),
        raw,
        encoded: encodedNeedles(raw, Buffer.from(lower, "latin1")),
      });
    } else {
      const buf = Buffer.from(secret, "utf8");
      phrases.push({
        text: secret,
        lower: secret.toLowerCase(),
        prefix: secret.slice(0, 8),
        encoded: encodedNeedles(buf, buf),
      });
    }
  }

  for (const { file, content } of outputs) {
    const bytes = typeof content === "string" ? Buffer.from(content, "utf8") : Buffer.from(content);
    const latin1 = bytes.toString("latin1");
    const lowerText = latin1.toLowerCase();

    for (const seed of hexSeeds) {
      if (lowerText.includes(seed.lower)) {
        throw leaked(file, seed.prefix, "hex text");
      }
      if (bytes.indexOf(seed.raw) >= 0) {
        throw leaked(file, seed.prefix, "raw bytes");
      }
      for (const enc of seed.encoded) {
        if (latin1.includes(enc.text)) {
          throw leaked(file, seed.prefix, enc.form);
        }
      }
    }

    for (const phrase of phrases) {
      if (lowerText.includes(phrase.lower)) {
        throw leaked(file, phrase.prefix, "plaintext mnemonic");
      }
      for (const enc of phrase.encoded) {
        if (latin1.includes(enc.text)) {
          throw leaked(file, phrase.prefix, enc.form);
        }
      }
    }
  }
}
