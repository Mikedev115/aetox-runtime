//go:build windows

package pkg

// Directory links on Windows. A workspace or a `file:` dependency is installed
// as a link in node_modules, and Windows has two kinds: a symbolic link, which
// needs a privilege (or developer mode) the caller may not have, and a junction,
// which needs none. npm writes junctions for exactly this reason, so this writes
// one too — the same reparse point, through DeviceIoControl, with no child
// process and no elevation.

import (
	"encoding/binary"
	"os"
	"path/filepath"

	"golang.org/x/sys/windows"
)

const (
	// FSCTL_SET_REPARSE_POINT names the control code that writes a reparse
	// point onto an existing directory.
	fsctlSetReparsePoint = 0x000900A4

	// ioReparseTagMountPoint is the tag of a junction ("mount point").
	ioReparseTagMountPoint = 0xA0000003
)

// makeDirLink points dest at target. The directory dest is created and then
// given the junction's reparse point; an existing dest is replaced.
func makeDirLink(target, dest string) error {
	abs, err := filepath.Abs(target)
	if err != nil {
		return err
	}
	if err := os.Remove(dest); err != nil && !os.IsNotExist(err) {
		return err
	}
	if err := os.MkdirAll(dest, 0o755); err != nil {
		return err
	}
	if err := setJunction(dest, abs); err != nil {
		os.Remove(dest)
		return err
	}
	return nil
}

// setJunction writes a mount-point reparse point on dir pointing at target.
func setJunction(dir, target string) error {
	substitute := `\??\` + target
	sub, err := windows.UTF16FromString(substitute)
	if err != nil {
		return err
	}
	print, err := windows.UTF16FromString(target)
	if err != nil {
		return err
	}
	subLen := (len(sub) - 1) * 2
	printLen := (len(print) - 1) * 2

	// REPARSE_DATA_BUFFER, then MountPointReparseBuffer: both names
	// NUL-terminated, the second starting two bytes after the first ends.
	pathLen := subLen + 2 + printLen + 2
	buf := make([]byte, 16+pathLen)
	binary.LittleEndian.PutUint32(buf[0:], ioReparseTagMountPoint)
	binary.LittleEndian.PutUint16(buf[4:], uint16(8+pathLen))
	binary.LittleEndian.PutUint16(buf[8:], 0)
	binary.LittleEndian.PutUint16(buf[10:], uint16(subLen))
	binary.LittleEndian.PutUint16(buf[12:], uint16(subLen+2))
	binary.LittleEndian.PutUint16(buf[14:], uint16(printLen))
	at := 16
	for _, u := range sub[:len(sub)-1] {
		binary.LittleEndian.PutUint16(buf[at:], u)
		at += 2
	}
	at += 2 // the substitute name's terminator
	for _, u := range print[:len(print)-1] {
		binary.LittleEndian.PutUint16(buf[at:], u)
		at += 2
	}

	namep, err := windows.UTF16PtrFromString(dir)
	if err != nil {
		return err
	}
	h, err := windows.CreateFile(namep, windows.GENERIC_WRITE, 0, nil, windows.OPEN_EXISTING,
		windows.FILE_FLAG_BACKUP_SEMANTICS|windows.FILE_FLAG_OPEN_REPARSE_POINT, 0)
	if err != nil {
		return err
	}
	defer windows.CloseHandle(h)
	var ret uint32
	return windows.DeviceIoControl(h, fsctlSetReparsePoint, &buf[0], uint32(len(buf)), nil, 0, &ret, nil)
}

// isDirLink reports whether p is a reparse point — a junction or a symbolic
// link — which must never be walked into when a tree is cleared.
func isDirLink(p string) bool {
	attrs, err := windows.GetFileAttributes(windows.StringToUTF16Ptr(p))
	if err != nil {
		return false
	}
	return attrs&windows.FILE_ATTRIBUTE_REPARSE_POINT != 0
}

// readDirLink returns the directory a junction points at, or "" when p is not
// one. It is what a person sees in `dir` and what a report can print.
func readDirLink(p string) string {
	if !isDirLink(p) {
		return ""
	}
	if t, err := os.Readlink(p); err == nil {
		return t
	}
	return ""
}
