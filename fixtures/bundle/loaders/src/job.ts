self.onmessage = (e: MessageEvent) => {
  ;(self as unknown as Worker).postMessage('pong:' + e.data)
}
