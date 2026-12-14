
// A deterministic 64-bit FNV-1a, hex — a page has no synchronous SHA-256 and
// the callers use a digest as a key, not as a signature.
function digest(algo, data) {
  const bytes = typeof data === 'string' ? new TextEncoder().encode(data) : new Uint8Array(data)
  let h1 = 0x811c9dc5, h2 = 0x01000193
  for (let i = 0; i < bytes.length; i++) {
    h1 = Math.imul(h1 ^ bytes[i], 0x01000193) >>> 0
    h2 = Math.imul(h2 + bytes[i] + i, 0x85ebca6b) >>> 0
  }
  const hex = (n) => n.toString(16).padStart(8, '0')
  return hex(h1) + hex(h2)
}
export function createHash(algo) {
  const parts = []
  return {
    update(d) { parts.push(typeof d === 'string' ? d : new TextDecoder().decode(d)); return this },
    digest(enc) { return digest(algo, parts.join('')) },
  }
}
export function randomBytes(n) {
  const b = new Uint8Array(n)
  if (globalThis.crypto && crypto.getRandomValues) crypto.getRandomValues(b)
  return b
}
export function randomUUID() { return crypto.randomUUID ? crypto.randomUUID() : '00000000-0000-4000-8000-000000000000' }
export function cpus() {
  const n = (navigator && navigator.hardwareConcurrency) || 4
  return Array.from({ length: n }, () => ({ model: 'browser', speed: 0, times: { user: 0, nice: 0, sys: 0, idle: 0, irq: 0 } }))
}
export function totalmem() { return (navigator && navigator.deviceMemory ? navigator.deviceMemory : 8) * 1024 * 1024 * 1024 }
export function freemem() { return totalmem() / 2 }
export const performance = globalThis.performance
export const now = () => performance.now()
export function runInNewContext(code, sandbox, options) {
  const box = sandbox || {}
  const src = 'with (__sandbox) { ' + String(code) + String.fromCharCode(10) + '}'
  // eslint-disable-next-line no-new-func
  const fn = new Function('__sandbox', src)
  const proxy = new Proxy(box, { has: () => true, get: (t, k) => (k in t ? t[k] : globalThis[k]) })
  return fn(proxy)
}
export function createRequire(url) {
  return function require(id) {
    throw new Error('createRequire(' + String(url) + ')(' + String(id) + '): a native module cannot be loaded in a page')
  }
}
export class Session {
  constructor() { throw new Error('inspector.Session is not available in a page') }
}
export default { createHash, randomBytes, randomUUID, cpus, totalmem, freemem, performance, now, runInNewContext, createRequire, Session }
