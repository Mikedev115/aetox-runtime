// The landing page, https://mikedev115.github.io/aetox-runtime/
//
//   node site/build.mjs [OUT]        writes OUT (default: site/dist)
//
// One template and two languages, so a number is written once. Every number is
// from docs/reports/2026-12-25-lanes.md or docs/releases/v0.4.0.md; change it
// there first. The version is that of rust/Cargo.toml.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import en from './en.mjs';
import th from './th.mjs';

const here = path.dirname(fileURLToPath(import.meta.url)), root = path.join(here, '..');
const out = path.resolve(process.argv[2] ?? path.join(here, 'dist'));
const version = fs.readFileSync(path.join(root, 'rust/Cargo.toml'), 'utf8').match(/^version = "(.+)"/m)[1];
const SITE = 'https://mikedev115.github.io/aetox-runtime/', REPO = 'https://github.com/Mikedev115/aetox-runtime';
const RELEASE = `${REPO}/releases/tag/v${version}`, doc = (p) => `${REPO}/blob/main/docs/${p}`;
const REPORT = doc('reports/2026-12-25-lanes.md');
const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

// [key of the text, before, after, unit]
const FASTER = [
  ['python', 283, 5.7, 'ms'], ['pythonLinux', 56.2, 2.7, 'ms'], ['check', 50.5, 5.9, 's'],
  ['rust', 8.9, 2.8, 's'], ['tests', 30.9, 25.1, 's'], ['go', 7.9, 6.5, 's'],
];
const SLOWER = [['goSmall', 0.75, 0.87, 's'], ['checkFirst', 3.1, 6.3, 's']];

const bars = (t, rows) => rows.map(([k, before, after, unit]) => {
  const most = Math.max(before, after), bar = (cls, name, v) =>
    `<div class="bar ${cls}"><span class="who">${name}</span><span class="track"><i style="width:${Math.max(0.6, (v / most) * 100).toFixed(1)}%"></i></span><b>${v} ${unit}</b></div>`;
  return `<li><h3>${t.rows[k][0]}</h3><p>${t.rows[k][1]}</p>${bar('was', t.before, before)}${bar('now', 'aetox-rt', after)}</li>`;
}).join('\n');

const command = (t, text, id) => `<div class="cmd"><code id="${id}">${esc(text)}</code><button type="button" data-copy="${id}" aria-label="${t.copy}: ${esc(text)}">${t.copy}</button></div>`;

// The arrows of the first screen are the paths of the mark itself, without its tile.
const mark = fs.readFileSync(path.join(root, 'docs/assets/mark.svg'), 'utf8');
const arrows = [...mark.matchAll(/<path d="([^"]+)"[^>]*stroke-width="(\d+)"/g)].map(([, d, w], i) => `<path class="c${i + 1}" d="${d}" stroke-width="${w}"/>`);
if (arrows.length !== 3) throw new Error('docs/assets/mark.svg no longer has three arrows');
const chevrons = `<svg class="mark" viewBox="109 125 286 262" aria-hidden="true" focusable="false"><g fill="none" stroke-linecap="round" stroke-linejoin="round">${arrows.join('')}</g></svg>`;

const page = (t, other) => `<!doctype html>
<html lang="${t.lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${t.title}</title>
<meta name="description" content="${t.description}">
<meta name="theme-color" content="#8bd8fa">
<link rel="canonical" href="${SITE}${t.path}">
<link rel="alternate" hreflang="${t.lang}" href="${SITE}${t.path}">
<link rel="alternate" hreflang="${other.lang}" href="${SITE}${other.path}">
<link rel="alternate" hreflang="x-default" href="${SITE}">
<meta property="og:type" content="website">
<meta property="og:title" content="${t.title}">
<meta property="og:description" content="${t.description}">
<meta property="og:url" content="${SITE}${t.path}">
<meta property="og:image" content="${SITE}social-preview.png">
<meta name="twitter:card" content="summary_large_image">
<link rel="icon" href="${t.up}mark.svg" type="image/svg+xml">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Anuphan:wght@400;600;700&display=swap">
<link rel="stylesheet" href="${t.up}style.css">
</head>
<body>
<a class="skip" href="#main">${t.skip}</a>
<header class="hero">
<nav aria-label="${t.navLabel}">
<a class="brand" href="${t.up || './'}${t.path}"><img src="${t.up}mark.svg" width="36" height="36" alt="">Aetox Runtime</a>
<ul><li><a href="#numbers">${t.nav.numbers}</a></li><li><a href="#languages">${t.nav.languages}</a></li><li><a href="#agents">${t.nav.agents}</a></li><li><a href="#limits">${t.nav.limits}</a></li><li><a href="${REPO}">GitHub</a></li><li><a href="${t.up || './'}${other.path}" lang="${other.lang}" hreflang="${other.lang}">${other.name}</a></li></ul>
</nav>
<div class="lead">
<h1>${t.h1}</h1>
<p class="sub">${t.sub}</p>
${command(t, 'npm install -g aetox-runtime', 'i1')}
<p class="alt"><a href="${RELEASE}">${t.download} v${version}</a> ${t.platforms}</p>
</div>
${chevrons}
</header>
<main id="main">
<section class="numbers" id="numbers">
<div class="head"><h2>${t.numbers.title}</h2><p>${t.numbers.text}</p></div>
<ul class="rows">${bars(t, FASTER)}</ul>
<div class="slower"><h3>${t.slower.title}</h3><p>${t.slower.text}</p><ul class="rows">${bars(t, SLOWER)}</ul></div>
<p class="note">${t.numbers.note} <a href="${REPORT}">${t.numbers.link}</a></p>
</section>
<section class="languages" id="languages">
<div class="head"><h2>${t.languages.title}</h2><p>${t.languages.text}</p></div>
<div class="langs">${t.languages.items.map(([name, text, cmd]) => `<article><h3>${name}</h3><p>${text}</p><pre tabindex="0"><code>${esc(cmd)}</code></pre></article>`).join('\n')}</div>
</section>
<section class="agents" id="agents">
<div><h2>${t.agents.title}</h2><p>${t.agents.text}</p>
<h3>Claude Code</h3>${command(t, 'claude mcp add --scope user aetox-rt -- aetox-rt mcp --allow-fs=.', 'i2')}
<p class="small">${t.agents.windows}</p>${command(t, 'claude mcp add --scope user aetox-rt -- cmd /c aetox-rt mcp --allow-fs=.', 'i3')}</div>
<div class="call"><h3>${t.agents.example}</h3><pre tabindex="0"><code>run_python
{ "code": "print(6*7)" }

{ "ok": true, "ms": 8,
  "runtime": "aetox-rt ${version}",
  "stdout": "42\\n", "stderr": "",
  "failure": null }</code></pre>
<dl>${t.agents.tools.map(([n, d]) => `<div><dt><code>${n}</code></dt><dd>${d}</dd></div>`).join('')}</dl></div>
</section>
<section class="limits" id="limits">
<div class="head"><h2>${t.limits.title}</h2><p>${t.limits.text}</p></div>
<table><thead><tr>${t.limits.head.map((h) => `<th scope="col">${h}</th>`).join('')}</tr></thead><tbody>
${t.limits.rows.map((r) => `<tr><th scope="row"><code>${r[0]}</code></th>${r.slice(1).map((c, i) => `<td data-l="${t.limits.head[i + 1]}">${c}</td>`).join('')}</tr>`).join('\n')}
</tbody></table>
<ul class="plain">${t.limits.list.map((l) => `<li>${l}</li>`).join('')}</ul>
</section>
<section class="start" id="install">
<h2>${t.start.title}</h2><p>${t.start.text}</p>
${command(t, 'npm install -g aetox-runtime', 'i4')}
<ul class="links"><li><a href="${RELEASE}">${t.start.archives}</a></li><li><a href="${doc(`releases/v${version}.md`)}">${t.start.notes}</a></li><li><a href="${doc('README.md')}">${t.start.docs}</a></li><li><a href="https://www.npmjs.com/package/aetox-runtime">npm</a></li></ul>
</section>
</main>
<footer><p>Aetox Runtime v${version} · <a href="${REPO}/blob/main/LICENSE">MIT</a> · <a href="${REPO}/issues">${t.issues}</a></p></footer>
<p id="said" class="vh" role="status"></p>
<script>
for (const b of document.querySelectorAll('[data-copy]')) b.addEventListener('click', async () => {
  const code = document.getElementById(b.dataset.copy), said = document.getElementById('said');
  try { await navigator.clipboard.writeText(code.textContent); b.textContent = said.textContent = ${JSON.stringify(t.copied)}; }
  catch { getSelection().selectAllChildren(code); said.textContent = ${JSON.stringify(t.selected)}; }
  setTimeout(() => { b.textContent = ${JSON.stringify(t.copy)}; said.textContent = ''; }, 2000);
});
</script>
</body>
</html>
`;

fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(path.join(out, 'th'), { recursive: true });
fs.writeFileSync(path.join(out, 'index.html'), page(en, th));
fs.writeFileSync(path.join(out, 'th/index.html'), page(th, en));
fs.copyFileSync(path.join(here, 'style.css'), path.join(out, 'style.css'));
for (const f of ['mark.svg', 'social-preview.png']) fs.copyFileSync(path.join(root, 'docs/assets', f), path.join(out, f));
console.log(`${out}: v${version}, en and th`);
