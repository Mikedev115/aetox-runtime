  // -------------------------------------------------------------------- tty
  // A job has no terminal. `isatty` saying false is the truth, and it is what
  // makes a colour library print plain text instead of throwing; vite and its
  // plugins ask for this module on the way in.
  var tty = {
    isatty: function () {
      return false;
    },
    ReadStream: function () {
      throw new Error('tty.ReadStream is not supported');
    },
    WriteStream: function () {
      throw new Error('tty.WriteStream is not supported');
    },
  };

