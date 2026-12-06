import text from './note.txt?raw'
import logo from './logo.svg?url'
import data from './data.json'
import Job from './job.ts?worker'

const el = document.getElementById('app')
const w = new Job()
w.onmessage = (e: MessageEvent) => {
  if (el) el.textContent = `${text.trim()} | ${logo.startsWith('/assets/')} | ${data.v} | ${e.data}`
}
w.postMessage('ping')
