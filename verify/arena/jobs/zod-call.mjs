// The T2/T6 job: a real package on the path, one parse — the shape an agent's
// tool call has when it validates an argument, not a synthetic import.
import { z } from 'zod';

const parsed = z.object({ a: z.number() }).parse({ a: 1 });
console.log(String(parsed.a));
