// The website, https://mikedev115.github.io/aetox-runtime/
//
//   node site/build.mjs [OUT]        writes OUT (default: site/dist)
//
// Two pages, the first one and the numbers, each in English and Thai. The texts are in
// en.mjs and th.mjs, and every number is once, in numbers.mjs, which says what report it is
// from. The version is that of rust/Cargo.toml. Every name of a language, a tool or a system gets
// its logo from icons.mjs, and the build stops at one without.
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import en from './en.mjs';
import th from './th.mjs';
import * as ic from './icons.mjs';
import { others, ours, race, stats } from './numbers.mjs';

const here = path.dirname(fileURLToPath(import.meta.url)), root = path.join(here, '..');
const out = path.resolve(process.argv[2] ?? path.join(here, 'dist'));
const version = fs.readFileSync(path.join(root, 'rust/Cargo.toml'), 'utf8').match(/^version = "(.+)"/m)[1];
const SITE = 'https://mikedev115.github.io/aetox-runtime/', REPO = 'https://github.com/Mikedev115/aetox-runtime';
const RELEASE = `${REPO}/releases/tag/v${version}`, blob = (p) => `${REPO}/blob/main/${p}`;
const REPORT = blob('docs/reports/2026-12-25-lanes.md');
const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
// A changed file gets a new address, so nobody keeps an old one from the browser's cache.
const files = { 'style.css': here, 'site.js': here, 'mark.svg': path.join(root, 'docs/assets'), 'social-preview.png': path.join(root, 'docs/assets'), ...Object.fromEntries(ic.all.map((id) => [`icons/${id}.svg`, here])) };
const at = Object.fromEntries(Object.entries(files).map(([f, dir]) => [f, `${f}?${createHash('sha256').update(fs.readFileSync(path.join(dir, f))).digest('hex').slice(0, 8)}`]));

// `up` is the way from the page that is being written to the root of the site.
let up = '';
const { named, logos } = ic.icons((id) => `${up}${at[`icons/${id}.svg`]}`);
const mine = () => `<img class="ic mine" src="${up}${at['mark.svg']}" width="24" height="24" alt="">`;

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
const wide = (...n) => (n.some((x) => /MCP/.test(x)) ? 146 : 112);
// Every result starts with a logo: the one its title names, or what it is about.
const titled = (text, about) => { const s = named(text); return s === text ? `${logos(...about)}${text}` : s; };
const change = (t, a, b) => { const p = Math.round((b / a - 1) * 100); return p ? `<em>${p > 0 ? '+' : '−'}${Math.abs(p)}%</em>` : ''; };
const oursRows = (t, rows, tools) => rows.map(([work, detail, a, b, unit, ca, cb, tool = tools, about]) => `<li${width(unit, a, b)}><h3>${titled(work[t.i], [].concat(about ?? tool))} ${change(t, a, b)}</h3><p>${named(detail[t.i])}${ca ? ` · ${t.numbers.cpu} ${ca} → ${cb} s` : ''}</p>${bar('was', `${logos(tool)}${t.before}`, a, Math.max(a, b), unit)}${bar('now', `${mine()}${t.now}`, b, Math.max(a, b), unit)}</li>`).join('\n');
const othersRows = (t, rows, group) => rows.map(([work, unit, when, them, us, up, about = group]) => { const most = Math.max(us, ...them.map((x) => x[1])); return `<li${width(unit, us, ...them.map((x) => x[1])).slice(0, -1)};--w:${wide(...them.map((x) => x[0]))}px"><h3>${titled(work[t.i], about)}</h3><p>${when[t.i]}${up ? ` · ${t.numbers.more}` : ''}</p>${bar('now', `${mine()}${t.now}`, us, most, unit)}${them.map(([n, v]) => bar('was', named(n), v, most, unit)).join('')}</li>`; }).join('\n');
// Each agent's own way to add a local MCP server, and the same on Windows after npm, where the
// command npm installs is a .cmd file and needs cmd to start it. Checked on 25 Dec 2026: the first
// four by running them (Claude Code, codex, agy and opencode), Hermes Agent by its documentation.
const RT = 'aetox-rt mcp --allow-fs=.', HARNESS = 'https://github.com/Mikedev115/Aetox-Harness/releases/latest';
const after = (head) => [`${head} -- ${RT}`, `${head} -- cmd /c ${RT}`];
const agents = [
  ['Claude Code', ...after('claude mcp add --scope user aetox-rt')],
  ['Codex', ...after('codex mcp add aetox-rt')],
  ['Antigravity', ...after('agy mcp add aetox-rt')],
  ['OpenCode', ...after('opencode mcp add --global aetox-rt')],
  ['Hermes Agent', `hermes mcp add aetox-rt --command aetox-rt --args mcp --allow-fs=.`, `hermes mcp add aetox-rt --command cmd --args /c ${RT}`],
];
const config = (command, args) => JSON.stringify({ mcpServers: { 'aetox-rt': { command, args } } }).replace(/([:,])(?=["{[])/g, '$1 ');
const JSON_BASE = config('aetox-rt', ['mcp', '--allow-fs=.']), JSON_WIN = config('cmd', ['/c', 'aetox-rt', 'mcp', '--allow-fs=.']);
// A command breaks between its words only: a line that ends in `--` reads as another command.
const words = (text) => text.split(' ').map((w) => `<span class="w">${esc(w)}</span>`).join(' ');
const command = (t, text, id, tool, win) => `<div class="cmd">${tool.length ? logos(...tool) : ''}<code id="${id}"${win ? ` data-win="${esc(win)}"` : ''}>${words(text)}</code><button type="button" data-copy="${id}" aria-label="${t.copy}: ${esc(text)}">${t.copy}</button></div>`;

const rootOf = (t, page) => '../'.repeat((t.path + page).split('/').length - 1);
function layout(t, other, page, content) {
  up = rootOf(t, page);
  const home = `${up || './'}${t.path}`, there = `${up || './'}${other.path}${page}`;
  const { title, description, head, main } = content();
  const nav = [[`${home}${t.numbers.path}`, t.numbers.short], [`${home}#languages`, t.nav.languages], [`${home}#agents`, t.nav.agents], [`${home}#limits`, t.nav.limits], [REPO, named('GitHub')]];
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
<footer><p>Aetox Runtime v${version} · <a href="${blob('LICENSE')}">MIT</a> · <a href="${REPO}/issues">${logos('github')}${t.issues}</a></p><button type="button" id="motion" data-pause="${t.pause}" data-play="${t.play}">${t.pause}</button></footer>
<p id="said" class="vh" role="status"></p>
<script src="${up}${at['site.js']}" data-copied="${t.copied}" data-selected="${t.selected}"></script>
</body>
</html>
`;
}

const file = (name) => `${REPO}/releases/download/v${version}/aetox-rt-${version}-${name}`;
const start = (t) => `<section class="start" id="install">
<div class="head rise"><h2>${t.start.title}</h2></div>
<div class="ways">
<article class="rise"><h3>${named(t.start.npm)}</h3><p>${t.start.npmText}</p>${command(t, 'npm install -g aetox-runtime', 'i4', ['npm'])}</article>
<article class="rise"><h3>${logos('windows', 'linux')}${t.start.own}</h3><p>${named(t.start.ownText)}</p><p class="btns"><a class="btn" href="${file('windows-x64.zip')}">${named('Windows')}</a><a class="btn" href="${file('linux-x64.tar.gz')}">${named('Linux')}</a></p></article>
</div>
<ul class="links rise"><li><a href="${blob(`docs/releases/v${version}.md`)}">${logos('github')}${t.start.notes}</a></li><li><a href="${blob('docs/README.md')}">${logos('github')}${t.start.docs}</a></li><li><a href="https://www.npmjs.com/package/aetox-runtime">${named('npm')}</a></li></ul>
</section>`;

function raceSection(t) {
  const jobs = race.map(([name, was, now, a, b, unit, slow, tool, about]) => ({ id: tool, name: `${logos(...about)}${name[t.i]}`, tool: `${up}${at[`icons/${tool}.svg`]}`, was, now, a, b, unit, slow, say: (slow > 1 ? t.race.slow : t.race.fast).replace('{n}', Math.round(slow > 1 ? slow : 1 / slow)) }));
  // The tool of the job on show; site.js changes it with the job.
  const uses = () => `<img class="ic" data-tool data-ic="${race[0][7]}" src="${jobs[0].tool}" width="24" height="24" alt="">`;
  const lane = (cls, who, cmd, v, most, unit) => `<div class="lane ${cls}"><div class="line">${cls === 'now' ? mine() : ''}${uses()}<code>$ <span class="what">${cmd}</span></code><span class="state">${t.race.done}</span></div><div class="track"><i style="scale:${v / most} 1"></i></div><div class="time"><span>${cls === 'now' ? mine() : uses()}${who}</span><b>${show(v, unit)}</b></div></div>`;
  const f = jobs[0];
  return `<section class="race" id="race" data-jobs="${esc(JSON.stringify(jobs.map(({ name, ...j }) => j)))}" data-loading="${t.race.loading}" data-done="${t.race.done}">
<div class="head rise"><h2>${t.race.title}</h2><p>${t.race.text}</p></div>
<div class="stage rise"><div class="chips" role="group" aria-label="${t.race.jobs}">${jobs.map((j, i) => `<button type="button" aria-pressed="${!i}">${j.name}</button>`).join('')}</div>
${lane('was', t.before, f.was, f.a, f.a, f.unit)}${lane('now', t.now, f.now, f.b, f.a, f.unit)}
<div class="foot"><span class="speed">${f.say}</span><button type="button" class="again">${t.race.again}</button></div></div>
</section>`;
}

const home = (t, other) => layout(t, other, '', () => ({ title: t.title, description: t.description,
  head: `<header class="hero"><div class="glow" aria-hidden="true"></div>
<div class="lead">
<h1>${t.h1}</h1>
<p class="sub">${named(t.sub)}</p>
${command(t, 'npm install -g aetox-runtime', 'i1', ['npm'])}
<p class="alt"><a href="${RELEASE}">${t.download} v${version}</a> ${named(t.platforms)}</p>
</div>
${letter}
</header>`,
  main: `${raceSection(t)}
<section class="stats"><div class="head rise"><h2>${t.stats.title}</h2></div>
<ul>${stats.map(([n, what, line, id, about]) => `<li class="rise"><a href="${t.numbers.path}#${id}">${logos(...about)}<b data-count>${n}</b><span>${what[t.i]}</span><small>${line}</small></a></li>`).join('')}</ul>
<p class="more"><a href="${t.numbers.path}">${t.stats.all}</a> <a class="quiet" href="${t.numbers.path}#slower">${t.stats.slower}</a></p>
</section>
<section class="languages" id="languages">
<div class="head rise"><h2>${named(t.languages.title)}</h2><p>${named(t.languages.text)}</p></div>
<div class="langs">${t.languages.items.map(([name, text, cmd]) => `<article class="rise"><h3>${named(name)}</h3><p>${named(text)}</p><pre tabindex="0"><code>${esc(cmd)}</code></pre></article>`).join('\n')}</div>
</section>
<section class="agents" id="agents">
<div class="head rise"><h2>${named(t.agents.title)}</h2><p>${named(t.agents.text)}</p></div>
<label class="os rise"><input type="checkbox" id="winnpm"><span>${named(t.agents.windows)}</span></label>
<div class="connect">
<article class="rise own"><h3>${named('Aetox Harness')}</h3><p>${t.agents.own}</p><a class="btn" href="${HARNESS}">${logos('github')}${t.agents.get}</a></article>
${agents.map(([name, base, win], i) => `<article class="rise"><h3>${named(name)}</h3>${command(t, base, `a${i}`, [], win)}</article>`).join('\n')}
<article class="rise any"><h3>${named(t.agents.any)}</h3>${command(t, JSON_BASE, 'any', [], JSON_WIN)}</article>
</div>
<p class="hint">${t.agents.folder}</p>
<div class="after"><div class="rise"><h3>${logos('mcp')}${t.agents.gets}</h3>
<dl>${t.agents.tools.map(([n, d, about]) => `<div><dt>${logos(...about)}<code>${n}</code></dt><dd>${named(d)}</dd></div>`).join('')}</dl></div>
<div class="call rise"><h3>${logos('python')}${t.agents.example}</h3><pre tabindex="0"><code>run_python
{ "code": "print(6*7)" }

{ "ok": true, "ms": 8,
  "runtime": "aetox-rt ${version}",
  "stdout": "42\\n", "stderr": "",
  "failure": null }</code></pre></div></div>
</section>
<section class="limits" id="limits">
<div class="head rise"><h2>${named(t.limits.title)}</h2><p>${named(t.limits.text)}</p></div>
<table><thead><tr>${t.limits.head.map((h) => `<th scope="col">${h}</th>`).join('')}</tr></thead><tbody>
${t.limits.rows.map((r) => `<tr><th scope="row">${logos(...r[3])}<code>${r[0]}</code></th>${r.slice(1, 3).map((c, i) => `<td data-l="${t.limits.head[i + 1]}">${named(c)}</td>`).join('')}</tr>`).join('\n')}
</tbody></table>
<ul class="plain">${t.limits.list.map((l) => `<li>${named(l)}</li>`).join('')}</ul>
</section>
${start(t)}` }));

const count = [...ours, ...others].reduce((n, g) => n + g.rows.length, 0);
// A heading that names its subject gets the logo from the name, the others say theirs.
const heading = (t, g) => {
  const s = g.about ? `${logos(...g.about)}${g.name[t.i]}` : named(g.name[t.i]);
  if (s === g.name[t.i]) throw new Error(`numbers.mjs: the group ${g.id} has no logo, give it \`about\``);
  return s;
};
const numbers = (t, other) => layout(t, other, t.numbers.path, () => ({ title: t.numbers.title, description: t.numbers.description,
  head: `<header class="page"><div class="glow" aria-hidden="true"></div><h1>${t.numbers.h1}</h1><p class="sub">${t.numbers.sub.replace('{n}', count)}</p>
<ul class="jump" aria-label="${t.numbers.jump}">${[...ours, ...others].map((g) => `<li><a href="#${g.id}">${heading(t, g)}</a></li>`).join('')}</ul></header>`,
  main: `${ours.map((g) => `<section class="group${g.id === 'slower' ? ' slower' : ''}" id="${g.id}"><div class="title rise"><h2>${heading(t, g)}</h2><p>${named(g.text[t.i])}</p></div><ul class="rows">${oursRows(t, g.rows, g.tool)}</ul></section>`).join('\n')}
<p class="note">${named(t.numbers.note)} <a href="${REPORT}">${t.numbers.link}</a></p>
<section class="others"><div class="head rise"><h2>${t.numbers.others}</h2><p>${logos('node', 'bun', 'deno', 'npm')}${t.numbers.othersText}</p></div>
${others.map((g) => `<div class="set" id="${g.id}"><div class="title"><h3>${heading(t, g)}</h3><p><a href="${blob(g.from)}">${logos('github')}${t.numbers.source}</a></p></div><ul class="rows">${othersRows(t, g.rows, g.about.slice(0, 1))}</ul></div>`).join('\n')}
</section>
${start(t)}` }));

en.i = 0; th.i = 1;
fs.rmSync(out, { recursive: true, force: true });
for (const [t, other] of [[en, th], [th, en]]) {
  const dir = path.join(out, t.path); fs.mkdirSync(path.join(dir, t.numbers.path), { recursive: true });
  for (const [file, html] of [['index.html', home(t, other)], [`${t.numbers.path}index.html`, numbers(t, other)]]) {
    console.log(`${t.path}${file}: ${ic.check(html, t.path + file)} logos`);
    fs.writeFileSync(path.join(dir, file), html);
  }
}
fs.mkdirSync(path.join(out, 'icons'));
for (const [f, dir] of Object.entries(files)) fs.copyFileSync(path.join(dir, f), path.join(out, f));
console.log(`${out}: v${version}, ${count} results, en and th`);
