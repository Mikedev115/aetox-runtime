// Package mcpsupervisor runs other people's MCP servers under one budget: it
// starts each server in aetox-mcp.json, samples its RSS the way internal/runner
// samples a host, kills the process tree when the cap is crossed, restarts it
// within the policy the file gives, and proxies JSON-RPC so an agent sees one
// server with namespaced tools.
//
// A server that keeps crossing its cap is not restarted for ever: when the
// restart budget is spent it is marked failed with code mcp.server.capped, and
// the other servers are untouched. That isolation is the point (SPEC R4: many
// agents, one ceiling).
package mcpsupervisor

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

// Config is aetox-mcp.json.
type Config struct {
	Servers map[string]Server `json:"servers"`
}

// Server is one supervised MCP server.
type Server struct {
	Command string            `json:"command"`
	Args    []string          `json:"args"`
	Env     map[string]string `json:"env"`
	Cwd     string            `json:"cwd"`
	Limits  Limits            `json:"limits"`
	Restart Restart           `json:"restart"`
}

// Limits are the per-server caps.
type Limits struct {
	RSSMB     int `json:"rss_mb"`
	TimeoutMS int `json:"timeout_ms"`
}

// Restart is how often a server may die before it is marked failed.
type Restart struct {
	Max       int `json:"max"`
	BackoffMS int `json:"backoff_ms"`
}

func (s *Server) fill(dir string) {
	if s.Limits.TimeoutMS <= 0 {
		s.Limits.TimeoutMS = 30000
	}
	if s.Restart.BackoffMS <= 0 {
		s.Restart.BackoffMS = 200
	}
	if s.Cwd != "" && !filepath.IsAbs(s.Cwd) {
		s.Cwd = filepath.Join(dir, s.Cwd)
	}
}

// Load reads the config, filling defaults. The directory the file sits in is
// what a relative command/cwd resolves against.
func Load(path string) (*Config, error) {
	b, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var c Config
	if err := json.Unmarshal(b, &c); err != nil {
		return nil, fmt.Errorf("%s: %v", path, err)
	}
	if len(c.Servers) == 0 {
		return nil, fmt.Errorf("%s: no servers", path)
	}
	dir, _ := filepath.Abs(filepath.Dir(path))
	for name, s := range c.Servers {
		if strings.TrimSpace(s.Command) == "" {
			return nil, fmt.Errorf("%s: servers.%s has no command", path, name)
		}
		c.Servers[name] = s
		cc := c.Servers[name]
		cc.fill(dir)
		c.Servers[name] = cc
	}
	return &c, nil
}

// Names is the server names in a fixed order, so tools/list does not shuffle
// between calls.
func (c *Config) Names() []string {
	names := make([]string, 0, len(c.Servers))
	for n := range c.Servers {
		names = append(names, n)
	}
	sort.Strings(names)
	return names
}
