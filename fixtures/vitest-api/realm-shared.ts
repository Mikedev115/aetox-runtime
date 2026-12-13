// State that must belong to one test file only.
//
// A suite host keeps one realm across files (rust/src/host.rs, `stateful`), so
// this module is the file's — it has to be evaluated again for the next file,
// and a counter that carried over would say the realm handed it the previous
// file's copy.
let evaluations = 0

export function bump(): number {
  evaluations += 1
  return evaluations
}

export function evaluated(): number {
  return evaluations
}
