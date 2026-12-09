// M7's job: a loop that never yields. `run_js` with timeout_ms 500 must come
// back killed for timeout, and the failure must say where the job was.
while (true) {}
