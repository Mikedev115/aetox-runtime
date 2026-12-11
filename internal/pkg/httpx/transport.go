// Package httpx builds the HTTP transport the registry is read over.
//
// Two things matter to an install and neither is Go's default. A download pool
// runs many requests at one host at once, and DefaultTransport keeps only two
// idle connections per host: every other request closes its socket and the next
// one pays a TCP and TLS handshake again. And HTTP/2 multiplexes those requests
// onto one connection, which is worth having against a registry that answers
// with h2 — but Go reads any custom dialer or TLS config as a reason to turn h2
// off, so the transport says ForceAttemptHTTP2 outright and a later dialer
// cannot silently lose it.
package httpx

import (
	"net"
	"net/http"
	"time"
)

// Pool is how many connections to one host the transport keeps. It is the size
// of the largest download pool the installer runs (Bun keeps 64; the fetch pool
// is capped at 64 here), so a worker never waits for a socket it could have.
const Pool = 64

// Transport returns a client transport sized for a download pool.
func Transport() *http.Transport {
	return &http.Transport{
		Proxy: http.ProxyFromEnvironment,
		DialContext: (&net.Dialer{
			Timeout:   30 * time.Second,
			KeepAlive: 30 * time.Second,
		}).DialContext,
		TLSHandshakeTimeout: 10 * time.Second,

		// See the package comment: without this a transport that carries a
		// dialer would negotiate HTTP/1.1 and nobody would notice.
		// https://pkg.go.dev/net/http#Transport — "By default, use of any those
		// fields conservatively disables HTTP/2."
		ForceAttemptHTTP2: true,

		MaxIdleConns:        4 * Pool,
		MaxIdleConnsPerHost: Pool,
		IdleConnTimeout:     90 * time.Second,
	}
}
