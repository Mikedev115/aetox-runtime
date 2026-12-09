// M2's job: a real package from .aetox-rt/ai-proj/node_modules. 50 calls in one
// session must hold p50 under 25 ms, which is only possible if the module graph
// (zod is a few hundred files) is loaded once and then served from the cache.
// The script parses for real — a bare import that never runs would measure the
// import and nothing else.
import { z } from 'zod';

const Shape = z.object({ a: z.number() });
console.log(Shape.parse({ a: 1 }).a);
