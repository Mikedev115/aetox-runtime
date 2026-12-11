// @name eval-exit-code
// @flag -e
// @event none
// @exit 3
// process.exitCode is node's own exit status: no error line, because an exit
// code is not an error.
process.exitCode=3
