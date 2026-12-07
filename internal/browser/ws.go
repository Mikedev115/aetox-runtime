// Package browser drives a real browser over the DevTools protocol: it starts
// Edge or Chromium, serves a test bundle over loopback, and reads the result
// back. A DOM assertion is only real in a page, so the page is where the test
// code runs — nothing here proxies a document into the host process.
package browser

import (
	"bufio"
	"crypto/rand"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strings"
	"sync"
	"time"
)

// Conn is a WebSocket client that speaks the part of RFC 6455 the DevTools
// protocol uses: text frames, client masking, fragmentation, ping and close.
// CDP never sends binary, so binary frames are refused rather than guessed at.
type Conn struct {
	nc   net.Conn
	br   *bufio.Reader
	wmu  sync.Mutex
	once sync.Once
}

// Dial opens a WebSocket to ws://host:port/path. The HTTP upgrade is written by
// hand because the standard library has the client side only inside net/http's
// server helpers.
func Dial(raw string) (*Conn, error) {
	u, err := url.Parse(raw)
	if err != nil {
		return nil, fmt.Errorf("browser: %w", err)
	}
	if u.Scheme != "ws" {
		return nil, fmt.Errorf("browser: %q is not a ws:// URL", raw)
	}
	host := u.Host
	if u.Port() == "" {
		host += ":80"
	}
	nc, err := net.DialTimeout("tcp", host, 10*time.Second)
	if err != nil {
		return nil, fmt.Errorf("browser: dial %s: %w", host, err)
	}
	key := make([]byte, 16)
	if _, err := rand.Read(key); err != nil {
		nc.Close()
		return nil, err
	}
	path := u.RequestURI()
	req := "GET " + path + " HTTP/1.1\r\n" +
		"Host: " + u.Host + "\r\n" +
		"Upgrade: websocket\r\n" +
		"Connection: Upgrade\r\n" +
		"Sec-WebSocket-Key: " + base64.StdEncoding.EncodeToString(key) + "\r\n" +
		"Sec-WebSocket-Version: 13\r\n\r\n"
	if _, err := io.WriteString(nc, req); err != nil {
		nc.Close()
		return nil, err
	}
	br := bufio.NewReader(nc)
	resp, err := http.ReadResponse(br, nil)
	if err != nil {
		nc.Close()
		return nil, fmt.Errorf("browser: upgrade: %w", err)
	}
	if resp.StatusCode != http.StatusSwitchingProtocols {
		nc.Close()
		return nil, fmt.Errorf("browser: upgrade answered %s", resp.Status)
	}
	if !strings.EqualFold(resp.Header.Get("Upgrade"), "websocket") {
		nc.Close()
		return nil, errors.New("browser: the server did not switch protocols")
	}
	return &Conn{nc: nc, br: br}, nil
}

// WriteText sends one text frame. The client side must mask every frame
// (RFC 6455 §5.3) or the server drops the connection without a word.
func (c *Conn) WriteText(p []byte) error {
	c.wmu.Lock()
	defer c.wmu.Unlock()
	head := make([]byte, 0, 14)
	head = append(head, 0x81) // FIN + text
	n := len(p)
	switch {
	case n < 126:
		head = append(head, byte(n)|0x80)
	case n <= 0xffff:
		head = append(head, 126|0x80, byte(n>>8), byte(n))
	default:
		head = append(head, 127|0x80)
		var b [8]byte
		binary.BigEndian.PutUint64(b[:], uint64(n))
		head = append(head, b[:]...)
	}
	mask := make([]byte, 4)
	if _, err := rand.Read(mask); err != nil {
		return err
	}
	head = append(head, mask...)
	body := make([]byte, n)
	for i := range p {
		body[i] = p[i] ^ mask[i%4]
	}
	if _, err := c.nc.Write(head); err != nil {
		return err
	}
	_, err := c.nc.Write(body)
	return err
}

// ReadText returns the next whole text message, joining fragments and
// answering pings. Control frames may arrive between fragments, so the loop
// runs until a final text or continuation frame closes the message.
func (c *Conn) ReadText() ([]byte, error) {
	var msg []byte
	for {
		fin, op, payload, err := c.readFrame()
		if err != nil {
			return nil, err
		}
		switch op {
		case 0x0: // continuation
			msg = append(msg, payload...)
		case 0x1: // text
			msg = append(msg, payload...)
		case 0x8: // close
			c.Close()
			return nil, io.EOF
		case 0x9: // ping
			if err := c.writeControl(0xa, payload); err != nil {
				return nil, err
			}
			continue
		case 0xa: // pong
			continue
		default:
			return nil, fmt.Errorf("browser: unexpected websocket opcode %#x", op)
		}
		if fin {
			return msg, nil
		}
	}
}

func (c *Conn) readFrame() (fin bool, op byte, payload []byte, err error) {
	var h [2]byte
	if _, err = io.ReadFull(c.br, h[:]); err != nil {
		return
	}
	fin = h[0]&0x80 != 0
	op = h[0] & 0x0f
	masked := h[1]&0x80 != 0
	n := int64(h[1] & 0x7f)
	switch n {
	case 126:
		var b [2]byte
		if _, err = io.ReadFull(c.br, b[:]); err != nil {
			return
		}
		n = int64(binary.BigEndian.Uint16(b[:]))
	case 127:
		var b [8]byte
		if _, err = io.ReadFull(c.br, b[:]); err != nil {
			return
		}
		n = int64(binary.BigEndian.Uint64(b[:]))
	}
	// A CDP message from the browser is never masked; if one says it is, the
	// mask is read anyway so the stream stays in step.
	var mask [4]byte
	if masked {
		if _, err = io.ReadFull(c.br, mask[:]); err != nil {
			return
		}
	}
	if n < 0 || n > 64<<20 {
		err = fmt.Errorf("browser: frame of %d bytes is out of range", n)
		return
	}
	payload = make([]byte, n)
	if _, err = io.ReadFull(c.br, payload); err != nil {
		return
	}
	if masked {
		for i := range payload {
			payload[i] ^= mask[i%4]
		}
	}
	return
}

func (c *Conn) writeControl(op byte, payload []byte) error {
	c.wmu.Lock()
	defer c.wmu.Unlock()
	head := []byte{0x80 | op}
	if len(payload) < 126 {
		head = append(head, byte(len(payload))|0x80)
	} else {
		head = append(head, 126|0x80, byte(len(payload)>>8), byte(len(payload)))
	}
	mask := make([]byte, 4)
	if _, err := rand.Read(mask); err != nil {
		return err
	}
	head = append(head, mask...)
	body := make([]byte, len(payload))
	for i := range payload {
		body[i] = payload[i] ^ mask[i%4]
	}
	if _, err := c.nc.Write(append(head, body...)); err != nil {
		return err
	}
	return nil
}

// Close sends a close frame once and drops the connection. A second call is a
// no-op: the browser may already have gone.
func (c *Conn) Close() error {
	var err error
	c.once.Do(func() {
		_ = c.writeControl(0x8, nil)
		err = c.nc.Close()
	})
	return err
}

// Path is the URL path a DevTools websocket URL carries; kept here so the
// tooling that debugs a launch can print the same string the client dialled.
func Path(raw string) string {
	u, err := url.Parse(raw)
	if err != nil {
		return ""
	}
	return u.RequestURI()
}
