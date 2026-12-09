//go:build !windows

package pkg

// Directory links off Windows: a plain relative symlink, which is what npm
// writes there as well.

import (
	"os"
	"path/filepath"
)

// makeDirLink points dest at target with a relative symbolic link, so the
// project still resolves after it is moved.
func makeDirLink(target, dest string) error {
	abs, err := filepath.Abs(target)
	if err != nil {
		return err
	}
	rel, err := filepath.Rel(filepath.Dir(dest), abs)
	if err != nil {
		return err
	}
	if err := os.Remove(dest); err != nil && !os.IsNotExist(err) {
		return err
	}
	return os.Symlink(rel, dest)
}

// isDirLink reports whether p is a symbolic link.
func isDirLink(p string) bool {
	info, err := os.Lstat(p)
	if err != nil {
		return false
	}
	return info.Mode()&os.ModeSymlink != 0
}

// readDirLink returns the directory p links to, or "" when it is not a link.
func readDirLink(p string) string {
	info, err := os.Lstat(p)
	if err != nil || info.Mode()&os.ModeSymlink == 0 {
		return ""
	}
	t, err := os.Readlink(p)
	if err != nil {
		return ""
	}
	return t
}
