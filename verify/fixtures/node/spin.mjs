// N1 (a): a job that never yields. run_node with timeout_ms 500 must answer
// code "killed", reason "timeout", in under 700 ms of wall clock.
while (true) {}
