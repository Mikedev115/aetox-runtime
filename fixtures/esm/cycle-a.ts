import { bName } from './cycle-b.ts';
export const aName: string = 'a';
export function aSees(): string {
  return aName + '->' + bName;
}
