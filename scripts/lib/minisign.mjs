// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Minisign signatures in the form the Tauri CLI writes them and Yoink's updater checks them
// (D-57): Ed25519 over the BLAKE2b-512 hash of the file, plus a second signature over the first
// one and the "trusted comment", which names the file and the version it was signed for.
//
// Used by scripts/changelog.mjs to check, at packaging time, that an installer's signature
// verifies with the public key compiled into yoink.exe, and by scripts/smoke-window.mjs to sign
// a made-up update with a throwaway key. Signing here is for tests only: release installers are
// signed with the Tauri CLI (`tauri signer sign`).
//
// Plain Node, no npm packages.

import crypto from 'node:crypto';

/** DER prefix of an Ed25519 public key (SubjectPublicKeyInfo); the 32 key bytes follow. */
const SPKI_ED25519 = Buffer.from('302a300506032b6570032100', 'hex');

/** A key id as minisign prints it: the eight bytes as one little-endian number, in hex. */
function keyIdText(id) {
  return Buffer.from(id).reverse().toString('hex').toUpperCase();
}

function decodeText(base64, what) {
  const text = Buffer.from(String(base64).trim(), 'base64').toString('utf8');
  if (!text.includes('\n')) throw new Error(`${what} is not the base64 of a minisign file`);
  return text;
}

/**
 * Parses a public key as tauri.conf.json holds it (the base64 of a minisign public key file).
 * Returns the key id and the 32 key bytes.
 */
export function parsePublicKey(base64) {
  const lines = decodeText(base64, 'the public key').split('\n');
  const raw = Buffer.from(lines[1] ?? '', 'base64');
  if (raw.length !== 42 || raw.subarray(0, 2).toString('latin1') !== 'Ed') {
    throw new Error('the public key is not an Ed25519 minisign key');
  }
  return { keyId: keyIdText(raw.subarray(2, 10)), key: raw.subarray(10) };
}

/**
 * Parses a signature as a `.sig` file holds it (the base64 of a minisign signature file).
 * `fields` are the `key:value` pairs of the trusted comment (timestamp, file, version).
 */
export function parseSignature(base64) {
  const lines = decodeText(base64, 'the signature').split('\n');
  const raw = Buffer.from(lines[1] ?? '', 'base64');
  const algorithm = raw.subarray(0, 2).toString('latin1');
  if (raw.length !== 74 || (algorithm !== 'ED' && algorithm !== 'Ed')) {
    throw new Error('the signature is not an Ed25519 minisign signature');
  }
  const prefix = 'trusted comment: ';
  if (!(lines[2] ?? '').startsWith(prefix)) throw new Error('the signature has no trusted comment');
  const trustedComment = lines[2].slice(prefix.length);
  const globalSignature = Buffer.from(lines[3] ?? '', 'base64');
  if (globalSignature.length !== 64) throw new Error('the signature has no global signature');
  const fields = {};
  for (const part of trustedComment.split('\t')) {
    const i = part.indexOf(':');
    if (i > 0) fields[part.slice(0, i)] = part.slice(i + 1);
  }
  return {
    prehashed: algorithm === 'ED',
    keyId: keyIdText(raw.subarray(2, 10)),
    signature: raw.subarray(10),
    trustedComment,
    globalSignature,
    fields,
  };
}

function publicKeyObject(key) {
  return crypto.createPublicKey({ key: Buffer.concat([SPKI_ED25519, key]), format: 'der', type: 'spki' });
}

/**
 * Checks `data` against a signature and a public key, the way the updater does. Returns
 * `{ ok: true, keyId, fields }` or `{ ok: false, reason }`. `fields.version` is only to be
 * trusted when `ok` is true: the global signature covers it.
 */
export function verify(publicKeyBase64, signatureBase64, data) {
  let pub;
  let sig;
  try {
    pub = parsePublicKey(publicKeyBase64);
    sig = parseSignature(signatureBase64);
  } catch (e) {
    return { ok: false, reason: e.message };
  }
  if (pub.keyId !== sig.keyId) {
    return { ok: false, reason: `signed with key ${sig.keyId}, but the public key is ${pub.keyId}` };
  }
  const key = publicKeyObject(pub.key);
  const message = sig.prehashed ? crypto.createHash('blake2b512').update(data).digest() : data;
  if (!crypto.verify(null, message, key, sig.signature)) {
    return { ok: false, reason: 'the signature does not match the file' };
  }
  const covered = Buffer.concat([sig.signature, Buffer.from(sig.trustedComment, 'utf8')]);
  if (!crypto.verify(null, covered, key, sig.globalSignature)) {
    return { ok: false, reason: 'the trusted comment does not match its signature' };
  }
  return { ok: true, keyId: pub.keyId, fields: sig.fields };
}

/**
 * A throwaway key pair for tests: `publicKey` in the form tauri.conf.json holds one, and
 * `sign(data, { file, version })` returning the content of a `.sig` file.
 */
export function generateTestKey() {
  const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
  const key = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
  const id = crypto.randomBytes(8);
  const publicFile = `untrusted comment: minisign public key: ${keyIdText(id)}\n` +
    `${Buffer.concat([Buffer.from('Ed', 'latin1'), id, key]).toString('base64')}\n`;
  return {
    keyId: keyIdText(id),
    publicKey: Buffer.from(publicFile, 'utf8').toString('base64'),
    sign(data, { file, version, timestamp = Math.floor(Date.now() / 1000) }) {
      const signature = crypto.sign(null, crypto.createHash('blake2b512').update(data).digest(), privateKey);
      const trustedComment = [`timestamp:${timestamp}`, `file:${file}`, ...(version ? [`version:${version}`] : [])].join('\t');
      const globalSignature = crypto.sign(null, Buffer.concat([signature, Buffer.from(trustedComment, 'utf8')]), privateKey);
      const signatureFile = 'untrusted comment: signature from a test key\n' +
        `${Buffer.concat([Buffer.from('ED', 'latin1'), id, signature]).toString('base64')}\n` +
        `trusted comment: ${trustedComment}\n` +
        `${globalSignature.toString('base64')}\n`;
      return Buffer.from(signatureFile, 'utf8').toString('base64');
    },
  };
}
