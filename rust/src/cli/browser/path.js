export const sep = '/'
export const delimiter = ':'
export function normalize(p) {
  const abs = p.startsWith('/')
  const out = []
  for (const part of String(p).split('/')) {
    if (part === '' || part === '.') continue
    if (part === '..') { if (out.length && out[out.length - 1] !== '..') out.pop(); else if (!abs) out.push('..'); continue }
    out.push(part)
  }
  return (abs ? '/' : '') + out.join('/') || (abs ? '/' : '.')
}
export function join(...parts) { return normalize(parts.filter((p) => p !== '').join('/')) }
export function dirname(p) { const s = String(p).replace(/\/+$/, ''); const i = s.lastIndexOf('/'); return i <= 0 ? (s.startsWith('/') ? '/' : '.') : s.slice(0, i) }
export function basename(p, ext) { const s = String(p).replace(/\/+$/, ''); const b = s.slice(s.lastIndexOf('/') + 1); return ext && b.endsWith(ext) ? b.slice(0, -ext.length) : b }
export function extname(p) { const b = basename(p); const i = b.lastIndexOf('.'); return i <= 0 ? '' : b.slice(i) }
export function isAbsolute(p) { return String(p).startsWith('/') || /^[A-Za-z]:[\\/]/.test(String(p)) }
export function resolve(...parts) { let out = ''; for (const p of parts) { out = isAbsolute(p) ? String(p) : out + '/' + String(p) } return normalize(out) }
export function relative(a, b) { return String(b).startsWith(String(a)) ? String(b).slice(String(a).length).replace(/^\//, '') : String(b) }
const path = { sep, delimiter, normalize, join, dirname, basename, extname, isAbsolute, resolve, relative }
export default path
