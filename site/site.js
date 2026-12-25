// Copy buttons, the race, the counting figures and the light. Everything is on the page
// without this file; with it, some of it moves. Nothing moves for a person who asked the
// system for less motion or pressed the button in the footer.
{
  const me = document.currentScript.dataset, root = document.documentElement, said = document.getElementById('said');
  const less = matchMedia('(prefers-reduced-motion: reduce)');
  const still = () => less.matches || root.classList.contains('still');
  const seen = (el, fn, threshold = 0.35) => new IntersectionObserver((es) => es.forEach((e) => fn(e.isIntersecting)), { threshold }).observe(el);

  for (const b of document.querySelectorAll('[data-copy]')) {
    const name = b.textContent;
    b.addEventListener('click', async () => {
      const code = document.getElementById(b.dataset.copy);
      try { await navigator.clipboard.writeText(code.textContent); b.textContent = said.textContent = me.copied; }
      catch { getSelection().selectAllChildren(code); said.textContent = me.selected; }
      setTimeout(() => { b.textContent = name; said.textContent = ''; }, 2000);
    });
  }

  // The commands for Windows after npm. Right for the archive too, so it starts on where the system is Windows.
  const win = document.getElementById('winnpm');
  if (win) {
    const codes = [...document.querySelectorAll('[data-win]')].map((el) => [el, el.textContent, el.dataset.win]);
    const set = () => { for (const [el, base, w] of codes) el.replaceChildren(...(win.checked ? w : base).split(/( )/).map((x) => { if (x === ' ') return x; const s = document.createElement('span'); s.className = 'w'; s.textContent = x; return s; })); };
    win.checked = /Windows/.test(navigator.userAgent); win.addEventListener('change', set); set();
  }

  const motion = document.getElementById('motion'), changed = [];
  const label = () => { motion.textContent = still() ? motion.dataset.play : motion.dataset.pause; motion.hidden = less.matches; };
  motion.addEventListener('click', () => {
    root.classList.toggle('still') ? localStorage.setItem('still', 1) : localStorage.removeItem('still');
    label(); changed.forEach((f) => f());
  });
  less.addEventListener('change', () => { label(); changed.forEach((f) => f()); });
  label();

  const mark = document.querySelector('.hero .mark');
  if (mark) seen(mark, (on) => mark.classList.toggle('away', !on), 0);

  const glow = document.querySelector('.glow');
  if (glow && matchMedia('(hover: hover) and (pointer: fine)').matches) glow.parentElement.addEventListener('pointermove', (e) => {
    if (!still()) glow.style.translate = `${((e.clientX / innerWidth - 0.5) * 34).toFixed(1)}% 0`;
  });

  for (const b of document.querySelectorAll('[data-count]')) {
    const text = b.textContent, to = parseFloat(text), digits = (text.split('.')[1] ?? '').replace(/\D/g, '').length; let ran = false;
    seen(b, (on) => {
      if (!on || ran || still()) return;
      ran = true; const t0 = performance.now();
      const tick = (now) => { const p = Math.min(1, (now - t0) / 1100); b.textContent = p < 1 ? `${(to * (1 - (1 - p) ** 4)).toFixed(digits)}×` : text; if (p < 1) requestAnimationFrame(tick); };
      requestAnimationFrame(tick);
    });
  }

  // A bar grows once, by the clock: tied to the scroll it would stand at a wrong length.
  for (const li of document.querySelectorAll('.rows li')) seen(li, (on) => { if (on) li.classList.add('go'); }, 0);

  const race = document.getElementById('race');
  if (race) {
    const jobs = JSON.parse(race.dataset.jobs), chips = [...race.querySelectorAll('.chips button')], speed = race.querySelector('.speed');
    const lanes = ['was', 'now'].map((k) => { const el = race.querySelector(`.lane.${k}`); return { k, el, what: el.querySelector('.what'), tools: el.querySelectorAll('[data-tool]'), state: el.querySelector('.state'), fill: el.querySelector('i'), time: el.querySelector('b') }; });
    let at = 0, frame = 0, next = 0, visible = false, picked = false;
    const stop = () => { cancelAnimationFrame(frame); clearTimeout(next); };
    const put = (l, j, spent) => {
      const all = l.k === 'was' ? j.a : j.b, v = Math.min(all, spent), over = spent >= all;
      l.fill.style.scale = `${v / j.a} 1`; l.time.textContent = `${over ? all : v.toFixed(j.unit === 'ms' ? 0 : 1)} ${j.unit}`;
      l.el.classList.toggle('busy', !over); l.state.textContent = over ? race.dataset.done : race.dataset.loading;
      return over;
    };
    const run = (i) => {
      stop(); at = i; const j = jobs[i];
      chips.forEach((c, n) => c.setAttribute('aria-pressed', n === i)); speed.textContent = j.say; lanes.forEach((l) => { l.what.textContent = j[l.k]; l.tools.forEach((i) => { i.src = j.tool; i.dataset.ic = j.id; }); });
      if (still()) { lanes.forEach((l) => put(l, j, Infinity)); return; }
      const per = (j.unit === 'ms' ? 1 : 1000) * j.slow, t0 = performance.now();
      const tick = (now) => {
        const spent = Math.max(0, now - t0) / per;
        if (!lanes.map((l) => put(l, j, spent)).every(Boolean)) frame = requestAnimationFrame(tick);
        else if (!picked) next = setTimeout(() => run((i + 1) % jobs.length), 2200);
      };
      frame = requestAnimationFrame(tick);
    };
    chips.forEach((c, i) => c.addEventListener('click', () => { picked = true; run(i); }));
    race.querySelector('.again').addEventListener('click', () => run(at));
    seen(race.querySelector('.stage'), (on) => { if (on === visible) return; visible = on; on ? run(at) : stop(); });
    changed.push(() => { if (visible || still()) run(at); });
  }
}
