// load: keep-alive HTTP/1.1 GET loop, C connections for D seconds, prints req/s.
package main

import (
	"fmt"
	"io"
	"net/http"
	"os"
	"strconv"
	"sync"
	"sync/atomic"
	"time"
)

func main() {
	url := os.Args[1]
	c, _ := strconv.Atoi(os.Args[2])
	d, _ := time.ParseDuration(os.Args[3])
	tr := &http.Transport{MaxIdleConnsPerHost: c, MaxConnsPerHost: c, DisableCompression: true}
	cl := &http.Client{Transport: tr}
	var n, errs int64
	stop := time.Now().Add(d)
	var wg sync.WaitGroup
	for i := 0; i < c; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for time.Now().Before(stop) {
				r, err := cl.Get(url)
				if err != nil { atomic.AddInt64(&errs, 1); continue }
				io.Copy(io.Discard, r.Body); r.Body.Close()
				atomic.AddInt64(&n, 1)
			}
		}()
	}
	wg.Wait()
	fmt.Printf("%.0f req/s errors=%d\n", float64(n)/d.Seconds(), errs)
}
