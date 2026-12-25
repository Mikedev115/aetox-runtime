// The website, https://mikedev115.github.io/aetox-runtime/
//
//   node site/build.mjs [OUT]        writes OUT (default: site/dist)
//
// Two pages, the first one and the numbers, each in English and Thai. The texts are in
// en.mjs and th.mjs, and every number is once, in numbers.mjs, which says what report it is
// from. The version is that of rust/Cargo.toml.
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import en from './en.mjs';
import th from './th.mjs';
import { others, ours, race, stats } from './numbers.mjs';

const here = path.dirname(fileURLToPath(import.meta.url)), root = path.join(here, '..');
const out = path.resolve(process.argv[2] ?? path.join(here, 'dist'));
const version = fs.readFileSync(path.join(root, 'rust/Cargo.toml'), 'utf8').match(/^version = "(.+)"/m)[1];
const SITE = 'https://mikedev115.github.io/aetox-runtime/', REPO = 'https://github.com/Mikedev115/aetox-runtime';
const RELEASE = `${REPO}/releases/tag/v${version}`, blob = (p) => `${REPO}/blob/main/${p}`;
const REPORT = blob('docs/reports/2026-12-25-lanes.md');
const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
// A changed file gets a new address, so nobody keeps an old one from the browser's cache.
const files = { 'style.css': here, 'site.js': here, 'mark.svg': path.join(root, 'docs/assets'), 'social-preview.png': path.join(root, 'docs/assets') };
const at = Object.fromEntries(Object.entries(files).map(([f, dir]) => [f, `${f}?${createHash('sha256').update(fs.readFileSync(path.join(dir, f))).digest('hex').slice(0, 8)}`]));

// The large letter is the mark itself, without its tile. Jobs run through its hollow line.
const mask = fs.readFileSync(path.join(root, 'docs/assets/mark.svg'), 'utf8').match(/<mask[\s\S]+<\/mask>/)?.[0];
if (!mask) throw new Error('docs/assets/mark.svg has no mask to draw the letter with');
const bowl = [...mask.matchAll(/ d="([^"]+)"/g)].at(-1)[1];
const letter = `<svg class="mark" viewBox="128 86 276 346" aria-hidden="true" focusable="false">${mask.replace(/<path /g, '<path pathLength="1" ')}<rect width="512" height="512" fill="currentColor" mask="url(#r)"/>
<g class="jobs" fill="none" stroke="currentColor" stroke-width="11" stroke-linecap="round"><path pathLength="100" d="${bowl}"/><path class="leg" pathLength="15" d="M318 342 L346 388"/></g></svg>`;

const show = (v, unit) => `${v >= 1000 ? v.toLocaleString('en-US') : v} ${unit}`;
const bar = (cls, name, v, most, unit) => `<div class="bar ${cls}"><span class="who">${name}</span><span class="track"><i style="width:${Math.max(0.8, (v / most) * 100).toFixed(1)}%"></i></span><b>${show(v, unit)}</b></div>`;
// The bars of one result share a scale, so the column of the figures has one width too.
const width = (unit, ...v) => ` style="--v:${Math.max(76, Math.max(...v.map((x) => show(x, unit).length)) * 11.4).toFixed(0)}px"`;
const change = (t, a, b) => { const p = Math.round((b / a - 1) * 100); return p ? `<em>${p > 0 ? '+' : '−'}${Math.abs(p)}%</em>` : ''; };
const oursRows = (t, rows) => rows.map(([work, detail, a, b, unit, ca, cb]) => `<li${width(unit, a, b)}><h3>${work[t.i]} ${change(t, a, b)}</h3><p>${detail[t.i]}${ca ? ` · ${t.numbers.cpu} ${ca} → ${cb} s` : ''}</p>${bar('was', t.before, a, Math.max(a, b), unit)}${bar('now', t.now, b, Math.max(a, b), unit)}</li>`).join('\n');
const othersRows = (t, rows) => rows.map(([work, unit, when, them, us, up]) => { const most = Math.max(us, ...them.map((x) => x[1])); return `<li${width(unit, us, ...them.map((x) => x[1]))}><h3>${work[t.i]}</h3><p>${when[t.i]}${up ? ` · ${t.numbers.more}` : ''}</p>${bar('now', t.now, us, most, unit)}${them.map(([n, v]) => bar('was', n, v, most, unit)).join('')}</li>`; }).join('\n');
const command = (t, text, id) => `<div class="cmd"><code id="${id}">${esc(text)}</code><button type="button" data-copy="${id}" aria-label="${t.copy}: ${esc(text)}">${t.copy}</button></div>`;

function layout(t, other, page, { title, description, head, main }) {
  const up = '../'.repeat((t.path + page).split('/').length - 1), home = `${up || './'}${t.path}`, there = `${up || './'}${other.path}${page}`;
  const nav = [[`${home}${t.numbers.path}`, t.numbers.short], [`${home}#languages`, t.nav.languages], [`${home}#agents`, t.nav.agents], [`${home}#limits`, t.nav.limits], [REPO, 'GitHub']];
  return `<!doctype html>
<html lang="${t.lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title}</title>
<meta name="description" content="${description}">
<meta name="theme-color" content="#0a0a0a">
<link rel="canonical" href="${SITE}${t.path}${page}">
<link rel="alternate" hreflang="${t.lang}" href="${SITE}${t.path}${page}">
<link rel="alternate" hreflang="${other.lang}" href="${SITE}${other.path}${page}">
<link rel="alternate" hreflang="x-default" href="${SITE}${page}">
<meta property="og:type" content="website">
<meta property="og:title" content="${title}">
<meta property="og:description" content="${description}">
<meta property="og:url" content="${SITE}${t.path}${page}">
<meta property="og:image" content="${SITE}${at['social-preview.png']}">
<meta name="twitter:card" content="summary_large_image">
<link rel="icon" href="${up}${at['mark.svg']}" type="image/svg+xml">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=IBM+Plex+Sans+Thai:wght@400;600;700&family=Inter:wght@400;600;700&display=swap">
<link rel="stylesheet" href="${up}${at['style.css']}">
<script>if (localStorage.getItem('still')) document.documentElement.classList.add('still')</script>
</head>
<body>
<a class="skip" href="#main">${t.skip}</a>
<div class="top"><nav aria-label="${t.navLabel}">
<a class="brand" href="${home}"><img src="${up}${at['mark.svg']}" width="32" height="32" alt="">Aetox Runtime</a>
<ul>${nav.map(([h, n]) => `<li><a href="${h}"${page && h.endsWith(`/${page}`) ? ' aria-current="page"' : ''}>${n}</a></li>`).join('')}<li><a href="${there}" lang="${other.lang}" hreflang="${other.lang}">${other.name}</a></li></ul>
</nav></div>
${head}
<main id="main">
${main}
</main>
<footer><p>Aetox Runtime v${version} · <a href="${blob('LICENSE')}">MIT</a> · <a href="${REPO}/issues">${t.issues}</a></p><button type="button" id="motion" data-pause="${t.pause}" data-play="${t.play}">${t.pause}</button></footer>
<p id="said" class="vh" role="status"></p>
<script src="${up}${at['site.js']}" data-copied="${t.copied}" data-selected="${t.selected}"></script>
</body>
</html>
`;
}

const start = (t) => `<section class="start" id="install">
<div class="rise"><h2>${t.start.title}</h2><p>${t.start.text}</p>
${command(t, 'npm install -g aetox-runtime', 'i4')}
<ul class="links"><li><a href="${RELEASE}">${t.start.archives}</a></li><li><a href="${blob(`docs/releases/v${version}.md`)}">${t.start.notes}</a></li><li><a href="${blob('docs/README.md')}">${t.start.docs}</a></li><li><a href="https://www.npmjs.com/package/aetox-runtime">npm</a></li></ul></div>
</section>`;

function raceSection(t) {
  const jobs = race.map(([name, was, now, a, b, unit, slow]) => ({ name: name[t.i], was, now, a, b, unit, slow, say: (slow > 1 ? t.race.slow : t.race.fast).replace('{n}', Math.round(slow > 1 ? slow : 1 / slow)) }));
  const lane = (cls, who, cmd, v, most, unit) => `<div class="lane ${cls}"><div class="line"><code>$ <span class="what">${cmd}</span></code><span class="state">${t.race.done}</span></div><div class="track"><i style="scale:${v / most} 1"></i></div><div class="time"><span>${who}</span><b>${show(v, unit)}</b></div></div>`;
  const f = jobs[0];
  return `<section class="race" id="race" data-jobs="${esc(JSON.stringify(jobs))}" data-loading="${t.race.loading}" data-done="${t.race.done}">
<div class="head rise"><h2>${t.race.title}</h2><p>${t.race.text}</p></div>
<div class="stage rise"><div class="chips" role="group" aria-label="${t.race.jobs}">${jobs.map((j, i) => `<button type="button" aria-pressed="${!i}">${j.name}</button>`).join('')}</div>
${lane('was', t.before, f.was, f.a, f.a, f.unit)}${lane('now', t.now, f.now, f.b, f.a, f.unit)}
<div class="foot"><span class="speed">${f.say}</span><button type="button" class="again">${t.race.again}</button></div></div>
</section>`;
}

const home = (t, other) => layout(t, other, '', { title: t.title, description: t.description,
  head: `<header class="hero"><div class="glow" aria-hidden="true"></div>
<div class="lead">
<h1>${t.h1}</h1>
<p class="sub">${t.sub}</p>
${command(t, 'npm install -g aetox-runtime', 'i1')}
<p class="alt"><a href="${RELEASE}">${t.download} v${version}</a> ${t.platforms}</p>
</div>
${letter}
</header>`,
  main: `${raceSection(t)}
<section class="stats"><div class="head rise"><h2>${t.stats.title}</h2></div>
<ul>${stats.map(([n, what, line, id]) => `<li class="rise"><a href="${t.numbers.path}#${id}"><b data-count>${n}</b><span>${what[t.i]}</span><small>${line}</small></a></li>`).join('')}</ul>
<p class="more"><a href="${t.numbers.path}">${t.stats.all}</a> <a class="quiet" href="${t.numbers.path}#slower">${t.stats.slower}</a></p>
</section>
<section class="languages" id="languages">
<div class="head rise"><h2>${t.languages.title}</h2><p>${t.languages.text}</p></div>
<div class="langs">${t.languages.items.map(([name, text, cmd]) => `<article class="rise"><h3>${name}</h3><p>${text}</p><pre tabindex="0"><code>${esc(cmd)}</code></pre></article>`).join('\n')}</div>
</section>
<section class="agents" id="agents">
<div class="rise"><h2>${t.agents.title}</h2><p>${t.agents.text}</p>
<h3>Claude Code</h3>${command(t, 'claude mcp add --scope user aetox-rt -- aetox-rt mcp --allow-fs=.', 'i2')}
<p>${t.agents.windows}</p>${command(t, 'claude mcp add --scope user aetox-rt -- cmd /c aetox-rt mcp --allow-fs=.', 'i3')}</div>
<div class="call rise"><h3>${t.agents.example}</h3><pre tabindex="0"><code>run_python
{ "code": "print(6*7)" }

{ "ok": true, "ms": 8,
  "runtime": "aetox-rt ${version}",
  "stdout": "42\\n", "stderr": "",
  "failure": null }</code></pre>
<dl>${t.agents.tools.map(([n, d]) => `<div><dt><code>${n}</code></dt><dd>${d}</dd></div>`).join('')}</dl></div>
</section>
<section class="limits" id="limits">
<div class="head rise"><h2>${t.limits.title}</h2><p>${t.limits.text}</p></div>
<table><thead><tr>${t.limits.head.map((h) => `<th scope="col">${h}</th>`).join('')}</tr></thead><tbody>
${t.limits.rows.map((r) => `<tr><th scope="row"><code>${r[0]}</code></th>${r.slice(1).map((c, i) => `<td data-l="${t.limits.head[i + 1]}">${c}</td>`).join('')}</tr>`).join('\n')}
</tbody></table>
<ul class="plain">${t.limits.list.map((l) => `<li>${l}</li>`).join('')}</ul>
</section>
${start(t)}` });

const count = [...ours, ...others].reduce((n, g) => n + g.rows.length, 0);
const numbers = (t, other) => layout(t, other, t.numbers.path, { title: t.numbers.title, description: t.numbers.description,
  head: `<header class="page"><div class="glow" aria-hidden="true"></div><h1>${t.numbers.h1}</h1><p class="sub">${t.numbers.sub.replace('{n}', count)}</p>
<ul class="jump" aria-label="${t.numbers.jump}">${[...ours, ...others].map((g) => `<li><a href="#${g.id}">${g.name[t.i]}</a></li>`).join('')}</ul></header>`,
  main: `${ours.map((g) => `<section class="group${g.id === 'slower' ? ' slower' : ''}" id="${g.id}"><div class="title rise"><h2>${g.name[t.i]}</h2><p>${g.text[t.i]}</p></div><ul class="rows">${oursRows(t, g.rows)}</ul></section>`).join('\n')}
<p class="note">${t.numbers.note} <a href="${REPORT}">${t.numbers.link}</a></p>
<section class="others"><div class="head rise"><h2>${t.numbers.others}</h2><p>${t.numbers.othersText}</p></div>
${others.map((g) => `<div class="set" id="${g.id}"><div class="title"><h3>${g.name[t.i]}</h3><p><a href="${blob(g.from)}">${t.numbers.source}</a></p></div><ul class="rows">${othersRows(t, g.rows)}</ul></div>`).join('\n')}
</section>
${start(t)}` });

en.i = 0; th.i = 1;
fs.rmSync(out, { recursive: true, force: true });
for (const [t, other] of [[en, th], [th, en]]) {
  const dir = path.join(out, t.path); fs.mkdirSync(path.join(dir, t.numbers.path), { recursive: true });
  fs.writeFileSync(path.join(dir, 'index.html'), home(t, other));
  fs.writeFileSync(path.join(dir, t.numbers.path, 'index.html'), numbers(t, other));
}
for (const [f, dir] of Object.entries(files)) fs.copyFileSync(path.join(dir, f), path.join(out, f));
console.log(`${out}: v${version}, ${count} results, en and th`);
