//go:build windows

package rtd

// hostBin is the name an older release gave the host; cliBin is the binary a
// current one ships, which is its own host when nothing answers to hostBin.
const hostBin = "aetox-rtd.exe"
const cliBin = "aetox-rt.exe"
