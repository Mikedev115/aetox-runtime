import meta from './meta.json'

const el = document.getElementById('app')
if (el) el.textContent = `${meta.name} ${meta.version}`
