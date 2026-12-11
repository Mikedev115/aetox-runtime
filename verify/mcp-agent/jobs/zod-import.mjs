// M2's control: the same package, imported but not asked to do work. The
// difference between this and zod-call.mjs is zod's own parse, so the pair says
// whether the 25 ms belongs to the module graph or to the library.
import { z } from 'zod';

console.log(typeof z.object);
