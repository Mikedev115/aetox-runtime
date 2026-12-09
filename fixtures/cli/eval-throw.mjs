// @name eval-throw
// @flag -e
// @event job.error
// @message Error: boom
// @exit 1
throw new Error('boom')
