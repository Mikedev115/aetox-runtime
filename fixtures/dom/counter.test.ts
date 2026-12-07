import { describe, it, expect } from 'vitest'
import { mount, unmount } from 'svelte'
import Counter from './counter.svelte'

describe('a component in a real page', () => {
  it('renders into the document and reacts to a click', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)
    const app = mount(Counter, { target: host })
    const first = host.querySelector('button')!
    expect(first.textContent).toContain('count 0')

    first.click()
    await new Promise((r) => setTimeout(r, 0))

    expect(host.querySelector('button')!.textContent).toContain('count 1')
    unmount(app)
    host.remove()
  })
})
