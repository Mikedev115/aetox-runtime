const notes = import.meta.glob<string>('./notes/*.md', { query: '?raw', import: 'default' })
const icons = import.meta.glob<string>('./icons/*.svg', { eager: true, query: '?url', import: 'default' })
const raws = import.meta.glob<string>('./icons/*.svg', { eager: true, query: '?raw', import: 'default' })

const el = document.getElementById('app')!
const keys = Object.keys(notes).sort()
const first = keys[0] ?? ''

notes[first]().then((text) => {
  const urls = Object.values(icons)
  el.textContent =
    `${keys.length} | ${first} | ${text.trim()} | ${urls.length} | ` +
    `${urls[0].startsWith('/assets/')} | ${Object.values(raws)[0].startsWith('<svg')}`
})
