package main

import (
	"encoding/json"
	"os"
	"reflect"
	"testing"
)

// The list in the repo is the contract every later step codes against. If it
// stops matching the vendored headers, either the headers moved or someone
// edited the JSON by hand; both are worth failing a build over.
func TestSymbolsMatchHeaders(t *testing.T) {
	want, err := collect("../../rust/napi/include")
	if err != nil {
		t.Fatal(err)
	}
	raw, err := os.ReadFile("../../rust/napi/symbols.json")
	if err != nil {
		t.Fatal(err)
	}
	var have symbols
	if err := json.Unmarshal(raw, &have); err != nil {
		t.Fatal(err)
	}
	if have.Count != len(want.Symbols) {
		t.Fatalf("symbols.json says %d symbols, the headers say %d", have.Count, len(want.Symbols))
	}
	if !reflect.DeepEqual(have, want) {
		t.Fatal("symbols.json has drifted from the vendored headers — run `go run ./scripts/napi-symbols`")
	}
}
