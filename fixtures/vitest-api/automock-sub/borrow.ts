// A second importer of the module automock.test.ts mocks, written with a
// different specifier for the same file. vitest resolves both to one module and
// answers one mock; a bundle has to do the same, or the test holds a spy nobody
// calls.
import { alpha } from '../automock-shape'

export const borrowed = alpha
