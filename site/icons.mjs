// A logo beside every language, tool and system the site names.
//
// Nobody places them by hand: `named` finds the names in a text and gives each its logo, and
// `check` reads the finished pages and stops the build when a name stands without one. What a
// text does not name but is about (165 test files, "before") says its logos with `logos`.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), 'icons');

// [logo, its name, how a text says it]. The longer spelling comes first: svelte-check before svelte.
// `go` is a verb too, so what follows it can rule it out.
const list = [
  ['svelte', 'Svelte', 'SvelteKit|svelte-check|Svelte'], ['next', 'Next.js', 'Next\\.js'], ['react', 'React', 'React'],
  ['vitest', 'Vitest', 'vitest'], ['vite', 'Vite', 'vite'], ['ts', 'TypeScript', 'TypeScript|tsc|\\.ts'], ['js', 'JavaScript', 'JavaScript|\\.mjs'],
  ['python', 'Python', 'CPython|[Pp]ython'], ['numpy', 'NumPy', 'numpy'], ['opencv', 'OpenCV', 'OpenCV'], ['rust', 'Rust', 'Rust|cargo'],
  ['mcp', 'MCP', 'MCP'], ['node', 'Node', 'node:http|[Nn]ode'], ['bun', 'Bun', '[Bb]un'], ['deno', 'Deno', '[Dd]eno'], ['npm', 'npm', 'npm'],
  ['aetox', 'Aetox Harness', 'Aetox Harness'], ['codex', 'Codex', 'Codex'], ['antigravity', 'Antigravity', 'Antigravity'], ['opencode', 'OpenCode', 'OpenCode'], ['hermes', 'Hermes Agent', 'Hermes Agent'], ['cursor', 'Cursor', 'Cursor'],
  ['zod', 'Zod', 'zod'], ['claude', 'Claude', 'Claude'], ['openai', 'OpenAI', 'OpenAI'], ['anthropic', 'Anthropic', 'Anthropic'], ['v8', 'V8', 'V8'], ['html', 'HTML', 'DOM'], ['github', 'GitHub', 'GitHub'],
  ['windows', 'Windows', 'Windows'], ['ubuntu', 'Ubuntu', 'Ubuntu'], ['linux', 'Linux', 'Linux'], ['apple', 'macOS', 'macOS'],
  ['msvc', 'MSVC', 'MSVC'], ['gnu', 'GNU', 'GNU'], ['go', 'Go', 'Go|go(?! through)'],
].filter(([id]) => fs.existsSync(path.join(dir, `${id}.svg`)));
const label = Object.fromEntries(list.map(([id, name]) => [id, name]));
const names = new RegExp(`(?<![\\w/@-])(?:${list.map(([, , say]) => `(${say})`).join('|')})(?![\\w-])`, 'g');
const which = (m) => list[m.slice(1).findIndex((x) => x !== undefined)][0];

export const all = list.map(([id]) => id);

// `at` gives a logo's address from the page that is being written.
export function icons(at) {
  const img = (id, alt = '') => { if (!label[id]) throw new Error(`site/icons has no ${id}.svg`); return `<img class="ic" data-ic="${id}" src="${at(id)}" width="24" height="24" alt="${alt}">`; };
  return {
    // Beside its own name a logo says nothing new, so it has no alt text. Once in a text is enough.
    named(text) {
      const had = new Set();
      return text.replace(names, (...a) => { const id = which(a.slice(0, list.length + 1)); if (had.has(id)) return a[0]; had.add(id); return `<span class="nm">${img(id)}${a[0]}</span>`; });
    },
    logos: (...ids) => `<span class="ics">${ids.map((id) => img(id, label[id])).join('')}</span>`,
  };
}

// A name needs its logo in the same block: the heading, the line, the button or the row it is in.
const BLOCK = /^(?:h[1-6]|p|li|a|button|td|th|dt|dd|div|article|section|pre|header|footer|nav|ul|table|tr|dl)$/;
export function check(html, file) {
  const body = html.slice(html.indexOf('<body>')).replace(/<script[\s\S]*?<\/script>|<svg[\s\S]*?<\/svg>/g, '');
  const stack = [{ tag: 'body', has: new Set(), wants: [] }], missing = [];
  const close = () => { const b = stack.pop(), up = stack.at(-1); for (const w of b.wants) if (!b.has.has(w.id)) (b.command ? up.wants : missing).push(w); for (const id of b.has) up.has.add(id); };
  for (const [, end, tag, attrs, text] of body.matchAll(/<(\/?)([a-z][a-z0-9]*)([^>]*)>|([^<]+)/g)) {
    if (tag === 'img') { const id = attrs.match(/data-ic="(\w+)"/)?.[1]; if (id) stack.at(-1).has.add(id); }
    else if (tag === 'code' || (tag && BLOCK.test(tag))) { if (!end) stack.push({ tag, command: tag === 'code' || tag === 'pre', has: new Set(), wants: [] }); else if (stack.at(-1).tag === tag) close(); }
    else if (text) for (const m of text.matchAll(names)) stack.at(-1).wants.push({ id: which(m), text: text.trim().slice(0, 70) });
  }
  while (stack.length > 1) close();
  if (missing.length) throw new Error(`${file}: a name without its logo\n${missing.map((m) => `  ${m.id}: ${m.text}`).join('\n')}`);
  return (body.match(/data-ic=/g) ?? []).length;
}
