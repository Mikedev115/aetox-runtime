import { aName, aSees } from './cycle-a.ts';
import { bName, bSees } from './cycle-b.ts';
console.log('esm cycle: aName=' + aName + ' bName=' + bName + ' aSees=' + aSees() + ' bSees=' + bSees());
