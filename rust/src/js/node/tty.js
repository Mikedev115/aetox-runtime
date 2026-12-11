  // -------------------------------------------------------------------- tty
  // A job has no terminal. `isatty` saying false is the truth, and it is what
  // makes a colour library print plain text instead of throwing; vite and its
  // plugins ask for this module on the way in.
  var tty = {
    // Node's `isatty(fd)` asks the descriptor, and so does this: a program on a
    // console is told it is on one (that is what colour libraries branch on),
    // and one whose stdout is a pipe is told the truth too
    // (nodejs.org/api/process.html: `echo foo | node -p "…isTTY"` is false).
    isatty: function (fd) {
      if (!N.ttyFd) return false;
      return N.ttyFd(Number(fd) | 0);
    },
    ReadStream: function () {
      throw new Error('tty.ReadStream is not supported');
    },
    WriteStream: function () {
      throw new Error('tty.WriteStream is not supported');
    },
  };

