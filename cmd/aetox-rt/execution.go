package main

// executionMode names what the report actually did: a run with --workers above
// one drives that many host processes, and saying "sequential" there would make
// the line lie about the only thing it is for.
func executionMode(workers int) string {
	if workers > 1 {
		return "parallel"
	}
	return "sequential"
}
